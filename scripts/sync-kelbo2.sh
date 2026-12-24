#!/bin/sh
# Copia public/ da un commit di Kelbo 2 (checkout locale) e annota da dove in KELBO2_SOURCE.
# Uso: scripts/sync-kelbo2.sh <cartella di Kelbo 2> [ref, predefinito HEAD]
set -eu
src=${1:?cartella di un checkout di Kelbo 2}
ref=${2:-HEAD}
here=$(cd "$(dirname "$0")/.." && pwd)
commit=$(git -C "$src" rev-parse --verify "$ref^{commit}")
version=$(git -C "$src" show "$commit:package.json" | sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' | head -n 1)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
git -C "$src" archive "$commit" public | tar -x -C "$tmp"
rm -rf "$here/public"
mv "$tmp/public" "$here/public"
printf 'repository: kelbodev/kelbo\nversion: %s\ncommit: %s\npaths: public\n' "$version" "$commit" > "$here/KELBO2_SOURCE"
echo "public/ di Kelbo $version ($commit)"
