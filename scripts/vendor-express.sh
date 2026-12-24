#!/bin/sh
# Express di Kelbo 2 in un solo file per node-host (node-host/vendor/express.js), così
# l'eseguibile non porta node_modules. Uso: scripts/vendor-express.sh <cartella di Kelbo 2>
# (con npm install fatto: prende la versione di Express installata lì).
set -eu
src=$(cd "${1:?cartella di un checkout di Kelbo 2}" && pwd)
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "module.exports = require('express');" > "$tmp/entry.js"
(cd "$tmp" && npm install --silent --no-save esbuild@0.25 >/dev/null)
"$tmp/node_modules/.bin/esbuild" "$tmp/entry.js" --bundle --platform=node --format=cjs --minify \
  --legal-comments=eof --log-level=warning --alias:express="$src/node_modules/express" \
  --outfile="$here/node-host/vendor/express.js"
echo "express $(node -p "require('$src/node_modules/express/package.json').version") → node-host/vendor/express.js"
