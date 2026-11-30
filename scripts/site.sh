#!/usr/bin/env bash
# Builds the guides in docs/ into a website in target/site, with mdBook.
#
#   scripts/site.sh            build it
#   scripts/site.sh --open     build it and open it in a browser
#
# Needs mdbook (https://rust-lang.github.io/mdBook/): `cargo install mdbook`.
set -euo pipefail
cd "$(dirname "$0")/.."

command -v mdbook >/dev/null || { echo "mdbook is not installed: cargo install mdbook" >&2; exit 1; }

# mdBook wants its table of contents beside the pages. The guides stay
# where they are; a copy is put together with the table of contents.
book=target/site-src
rm -rf "$book" target/site
mkdir -p "$book/src"
cp site/book.toml "$book/book.toml"
cp docs/*.md "$book/src/"
# The schema theme files name, published beside the guides.
cp docs/theme.schema.json "$book/src/"
# The guides' own index (docs/README.md) is one page among the others;
# the site opens on its own front page instead.
mv "$book/src/README.md" "$book/src/guides.md"
cp site/home.md "$book/src/home.md"
cp site/SUMMARY.md "$book/src/SUMMARY.md"
# The look: a stylesheet, an icon, and the two typefaces it uses.
cp -R site/theme "$book/theme"
mkdir -p "$book/src/assets"
cp site/fonts/* "$book/src/assets/"

# Every guide must be in the table of contents, or it would be built
# but unreachable.
for guide in docs/*.md; do
  name=$(basename "$guide")
  [[ "$name" == README.md ]] && name=guides.md
  grep -q "($name)" site/SUMMARY.md || { echo "$name is not in site/SUMMARY.md" >&2; exit 1; }
done

mdbook build "$book" --dest-dir "$PWD/target/site"
echo "Built target/site"
if [[ "${1:-}" == "--open" ]]; then
  open target/site/index.html 2>/dev/null || xdg-open target/site/index.html
fi
