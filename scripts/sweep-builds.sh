#!/usr/bin/env bash
# Deletes Rust build output that no build has used for a while.
#
# cargo never removes old builds. Every change of a dependency's version, a
# feature set, the compiler or the project's name leaves a new copy beside the
# old one, so a target folder grows without limit: 100 GB and more is common
# after a few weeks. This finds every target folder under the folders given,
# and in each removes the compiled crates, build-script output and incremental
# caches that no build has read in DAYS days (7 by default). What is still in
# use is kept, so the next build rebuilds only what was removed and is needed.
#
# A build reads the fingerprint of every crate it depends on, even when
# nothing needs compiling, so "used" means "part of a build in the last DAYS
# days", not "compiled in the last DAYS days". The system notes a read only
# when the file's access time is older than its last change (macOS, and Linux
# with relatime), so after looking, this sets the access times of what it keeps
# back to 2000: the next build that reads them moves them forward again, and
# the next sweep sees it. It keeps the date it last saw a crate in use in a
# file of its own, .sweep-used, beside the crate's fingerprint. The first sweep
# of a folder can only see builds made or first read in the last DAYS days.
#
#   scripts/sweep-builds.sh                       # target folders under this folder
#   scripts/sweep-builds.sh ~/dev                 # every Rust project under ~/dev
#   scripts/sweep-builds.sh --days 3 --dry-run ~/dev
set -euo pipefail

days=7
dry=0
roots=()
while (($#)); do
  case "$1" in
    --days) days="$2"; shift 2 ;;
    -n | --dry-run) dry=1; shift ;;
    -h | --help) sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    -*) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
    *) roots+=("$1"); shift ;;
  esac
done
((${#roots[@]})) || roots=(.)
[[ "$days" =~ ^[0-9]+$ ]] || { echo "--days takes a whole number of days" >&2; exit 2; }

# Removing files from under a running build breaks it.
if pgrep -x cargo >/dev/null || pgrep -x rustc >/dev/null; then
  echo "A build is running. Run this when cargo has finished." >&2
  exit 1
fi

total=0
mark=.sweep-used

# True when any file under the path was read or written in the last $days days.
used() {
  [[ -n "$(find "$1" -type f \( -atime "-$days" -o -mtime "-$days" \) -print -quit 2>/dev/null)" ]]
}

# Keeps the build whose fingerprint folder is $1 if it was used in the last
# $days days, and otherwise removes the paths after it. Returns 0 when kept.
keep_or_drop() {
  local fp="$1"; shift
  if used "$fp"; then
    if ((!dry)); then
      # Read by a build since the last sweep: note today as a day it was used.
      if [[ -n "$(find "$fp" -type f ! -name "$mark" -atime "-$days" -print -quit 2>/dev/null)" ]]; then
        touch "$fp/$mark"
      fi
      # So the next read by a build moves the access time forward again.
      find "$fp" -type f ! -name "$mark" -exec touch -a -t 200001010000 {} + 2>/dev/null || true
    fi
    return 0
  fi
  drop "$@"
  return 1
}

# A size in kilobytes, as MB or GB.
size() {
  awk -v kb="$1" 'BEGIN { if (kb >= 1048576) printf "%.1f GB", kb / 1048576; else printf "%.0f MB", kb / 1024 }'
}

# Removes the paths given (or, with --dry-run, only counts them).
drop() {
  local kb
  kb=$(du -sk "$@" 2>/dev/null | awk '{s += $1} END {print s + 0}')
  freed=$((freed + kb))
  ((dry)) || rm -rf "$@"
}

sweep_profile() {
  local profile="$1" unit fp name hash
  if [[ -d "$profile/.fingerprint" ]]; then
    # The layout before cargo 1.9x: .fingerprint/<crate>-<hash>, with the
    # compiled files in deps/ and build-script output in build/.
    for fp in "$profile"/.fingerprint/*-*/; do
      [[ -d "$fp" ]] || continue
      fp="${fp%/}"
      name="${fp##*/}"
      hash="${name##*-}"
      shopt -s nullglob
      keep_or_drop "$fp" "$fp" "$profile"/deps/*-"$hash".* "$profile"/deps/*-"$hash" "$profile/build/$name" || true
      shopt -u nullglob
    done
  else
    # The current layout: build/<crate>/<hash>/{fingerprint,out}.
    for unit in "$profile"/build/*/*/; do
      [[ -d "$unit" ]] || continue
      unit="${unit%/}"
      if [[ -d "$unit/fingerprint" ]]; then keep_or_drop "$unit/fingerprint" "$unit" || true
      else used "$unit" || drop "$unit"; fi
    done
    ((dry)) || find "$profile/build" -mindepth 1 -maxdepth 1 -type d -empty -delete 2>/dev/null || true
  fi
  for unit in "$profile"/incremental/*/; do
    [[ -d "$unit" ]] || continue
    used "$unit" || drop "${unit%/}"
  done
}

for root in "${roots[@]}"; do
  while IFS= read -r target; do
    freed=0
    # A profile folder (debug, release, a custom one, or <triple>/debug when
    # cross-compiling) is any folder in the target with a build/ inside.
    while IFS= read -r build; do
      sweep_profile "$(dirname "$build")"
    done < <(find "$target" -mindepth 2 -maxdepth 3 -type d -name build -prune 2>/dev/null)
    if ((freed > 0)); then
      printf '%10s  %s\n' "$(size "$freed")" "$target"
      total=$((total + freed))
    fi
  done < <(find "$root" \( -name node_modules -o -name .git \) -prune -o \
             -type d -name target -prune -exec test -f '{}/CACHEDIR.TAG' \; -print 2>/dev/null)
done

verb=$([[ $dry == 1 ]] && echo "Would free" || echo "Freed")
printf '%s %s of builds unused for %s days.\n' "$verb" "$(size "$total")" "$days"
