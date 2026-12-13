#!/usr/bin/env bash
# Releases every Orba crate together, at the version in the root Cargo.toml.
#
#   scripts/release.sh             check everything and do a dry run; publishes nothing
#   scripts/release.sh --publish   the same, then publish to crates.io
#   scripts/release.sh --publish --yes   without asking; for the release workflow
#
# Publishing cannot be undone: a version can be yanked but never removed or
# used again. Run the dry run first and read what it says.
#
# To publish you must be signed in (`cargo login`). If publishing stops
# partway, fix the cause and run it again: crates already published at
# this version are passed over.
set -euo pipefail
cd "$(dirname "$0")/.."

publish=false
confirmed=false
for word in "$@"; do
  case "$word" in
    --publish) publish=true ;;
    --yes) confirmed=true ;;
    *) echo "usage: scripts/release.sh [--publish [--yes]]" >&2; exit 2 ;;
  esac
done

# Each crate after the ones it depends on.
crates=(orba-macros orba-ai orba-data orba-net orba-acp orba-mcp orba-db orba-retrieval orba-sync orba-plugin orba-term orba-server orba orba-cli)

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
echo "Orba $version"

echo "== Checking the list of crates"
for dir in crates/*/; do
  name=$(basename "$dir")
  [[ " ${crates[*]} " == *" $name "* ]] || { echo "crates/$name is not in scripts/release.sh's list" >&2; exit 1; }
done
[[ ${#crates[@]} -eq $(ls -d crates/*/ | wc -l) ]] || { echo "scripts/release.sh lists a crate that is not in crates/" >&2; exit 1; }

echo "== Checking versions agree"
# Crates depend on each other by path and by version; the versions must be this one.
if grep -nE '^orba[a-z-]* = \{ path = ' Cargo.toml | grep -v "version = \"$version\""; then
  echo "The lines above do not say version $version" >&2
  exit 1
fi

echo "== Checking the working tree"
if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
  if $publish; then
    echo "There are uncommitted changes. Commit them before publishing." >&2
    exit 1
  fi
  echo "(uncommitted changes: fine for a dry run, not for publishing)"
fi

echo "== Running the tests"
cargo test --workspace --all-features --quiet

echo "== Dry run: packaging and building every crate as crates.io would receive it"
cargo publish --workspace --dry-run --allow-dirty

if ! $publish; then
  echo
  echo "The dry run passed. Nothing was published."
  echo "To publish $version: scripts/release.sh --publish"
  exit 0
fi

echo
echo "This publishes ${#crates[@]} crates at version $version to crates.io. It cannot be undone."
if ! $confirmed; then
  read -r -p "Type the version to go ahead: " typed
  [[ "$typed" == "$version" ]] || { echo "Not published."; exit 1; }
fi

for name in "${crates[@]}"; do
  # Already there at this version, from an earlier run that stopped partway.
  if curl -fsS -A "orba-release-script" "https://crates.io/api/v1/crates/$name/$version" >/dev/null 2>&1; then
    echo "== $name $version is already published"
    continue
  fi
  echo "== Publishing $name"
  cargo publish -p "$name"
done

echo
echo "Published Orba $version. Tag it:"
echo "  git tag v$version && git push origin v$version"
