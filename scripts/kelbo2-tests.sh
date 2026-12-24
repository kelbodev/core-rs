#!/bin/sh
# Test di Kelbo 2 contro questo core: scripts/kelbo2-tests.sh <checkout di Kelbo 2> [file di test…]
# Senza file: i test di Kelbo 2 che non usano estensioni, il confronto delle risposte con Kelbo 2
# (tests/kelbo2/compare.js) e il vault incrociato (tests/kelbo2/vault.js). Prima: cargo build --release
set -eu
src=${1:?cartella di un checkout di Kelbo 2}
shift
here=$(cd "$(dirname "$0")/.." && pwd)
exe="$here/target/release/kelbo"
[ -x "$exe" ] || exe="$exe.exe"
src=$(cd "$src" && pwd)
export KELBO_SERVER="$exe" KELBO2="$src"
if [ $# -gt 0 ]; then
  cd "$src" && exec node --require "$here/tests/kelbo2/preload.js" --test "$@"
fi
(cd "$src" && node --require "$here/tests/kelbo2/preload.js" --test tests/security.test.js tests/pwa.test.js)
node "$here/tests/kelbo2/compare.js"
node "$here/tests/kelbo2/vault.js"
