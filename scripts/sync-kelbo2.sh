#!/bin/sh
# Copia public/ e le librerie che node-host dà alle estensioni (ctx.lib, errori, SSE) da un commit
# di Kelbo 2 (checkout locale) e annota da dove in KELBO2_SOURCE. Express in node-host/vendor si
# rifà a parte (scripts/vendor-express.sh), alla versione di Kelbo 2.
# Uso: scripts/sync-kelbo2.sh <cartella di Kelbo 2> [ref, predefinito HEAD]
set -eu
src=${1:?cartella di un checkout di Kelbo 2}
ref=${2:-HEAD}
here=$(cd "$(dirname "$0")/.." && pwd)
commit=$(git -C "$src" rev-parse --verify "$ref^{commit}")
version=$(git -C "$src" show "$commit:package.json" | sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' | head -n 1)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
libs="errors i18n validate system ports sse semver"
files=""
for l in $libs; do files="$files lib/$l.js"; done
# shellcheck disable=SC2086
git -C "$src" archive "$commit" public $files | tar -x -C "$tmp"
rm -rf "$here/public"
mv "$tmp/public" "$here/public"
for l in $libs; do cp "$tmp/lib/$l.js" "$here/node-host/lib/$l.js"; done
printf 'repository: kelbodev/kelbo\nversion: %s\ncommit: %s\npaths: public%s\n' "$version" "$commit" "$files" > "$here/KELBO2_SOURCE"
echo "public/ e node-host/lib di Kelbo $version ($commit)"
