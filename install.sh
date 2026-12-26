#!/bin/sh
# Installa (o aggiorna) Kelbo 3 dalle release di GitHub, per Linux e macOS:
#   curl -fsSL https://raw.githubusercontent.com/kelbodev/core-rs/main/install.sh | sh
#   curl -fsSL …/install.sh | sh -s -- --service
# Scarica l'archivio per questo sistema, lo verifica con SHA256SUMS, lo estrae in ~/.kelbo3/app
# (config.json e il resto di ~/.kelbo3 non si toccano, ~/.kelbo di Kelbo 2 nemmeno) e mette il
# comando kelbo in ~/.local/bin.
# Opzioni: --dir <cartella>, --version vX.Y.Z, --service (avvio all'accesso), --help
# (anche come variabili KELBO_DIR, KELBO_VERSION, KELBO_SERVICE=1).
set -eu

REPO="kelbodev/core-rs"
dir="${KELBO_DIR:-$HOME/.kelbo3/app}"
version="${KELBO_VERSION:-}"
service="${KELBO_SERVICE:-}"
bin="$HOME/.local/bin"

say() { printf '%s\n' "$*"; }
fail() { printf 'kelbo: %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case "$1" in
    --dir) [ $# -ge 2 ] || fail "--dir senza cartella"; dir="$2"; shift 2 ;;
    --version) [ $# -ge 2 ] || fail "--version senza versione"; version="$2"; shift 2 ;;
    --service) service=1; shift ;;
    -h|--help) sed -n '2,8p' "$0" 2>/dev/null || true; exit 0 ;;
    *) fail "opzione sconosciuta: $1" ;;
  esac
done

case "$version" in
  "") ;;
  v[0-9]*.[0-9]*.[0-9]*) ;;
  *) fail "versione non valida: $version (es. v3.0.0)" ;;
esac
case "$dir" in
  /*) ;;
  *) fail "--dir deve essere un percorso assoluto" ;;
esac

case "$(uname -s)" in
  Linux) os=unknown-linux-gnu ;;
  Darwin) os=apple-darwin ;;
  *) fail "sistema non supportato: $(uname -s) (su Windows: install.ps1)" ;;
esac
case "$(uname -m)" in
  x86_64|amd64) arch=x86_64 ;;
  arm64|aarch64) arch=aarch64 ;;
  *) fail "processore non supportato: $(uname -m)" ;;
esac
target="$arch-$os"
# niente build per i Mac Intel: Kelbo si compila da sorgente (cargo build --release)
[ "$target" != x86_64-apple-darwin ] || fail "nessuna release per i Mac Intel: compila Kelbo da sorgente (https://github.com/$REPO)"

if command -v curl >/dev/null 2>&1; then
  get() { curl -fsSL "$1" -o "$2"; }
  get_text() { curl -fsSL -H 'Accept: application/vnd.github+json' "$1"; }
elif command -v wget >/dev/null 2>&1; then
  get() { wget -q "$1" -O "$2"; }
  get_text() { wget -q --header='Accept: application/vnd.github+json' "$1" -O -; }
else
  fail "serve curl o wget"
fi
if command -v sha256sum >/dev/null 2>&1; then
  sha() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum >/dev/null 2>&1; then
  sha() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
  fail "serve sha256sum o shasum"
fi

if [ -z "$version" ]; then
  version=$(get_text "https://api.github.com/repos/$REPO/releases/latest" | sed -n 's/^ *"tag_name": *"\(v[^"]*\)".*/\1/p' | head -n 1)
  [ -n "$version" ] || fail "nessuna release di Kelbo trovata"
fi

name="kelbo-$version-$target"
url="${KELBO_DOWNLOAD_URL:-https://github.com/$REPO/releases/download}/$version"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

say "Kelbo $version per $target"
get "$url/$name.tar.gz" "$tmp/$name.tar.gz" || fail "download di $name.tar.gz non riuscito"
get "$url/SHA256SUMS" "$tmp/SHA256SUMS" || fail "download di SHA256SUMS non riuscito"
expected=$(grep " $name.tar.gz\$" "$tmp/SHA256SUMS" | cut -d ' ' -f 1)
[ -n "$expected" ] || fail "$name.tar.gz non è in SHA256SUMS"
[ "$(sha "$tmp/$name.tar.gz")" = "$expected" ] || fail "checksum di $name.tar.gz sbagliato: installazione annullata"
tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
[ -x "$tmp/$name/kelbo" ] || fail "archivio senza eseguibile"

# solo i file della release: il resto della cartella resta com'è
mkdir -p "$dir"
for f in kelbo kelbo-window kelbo-shell extensions RELEASE README.md LICENSE; do
  if [ -e "$tmp/$name/$f" ]; then
    rm -rf "${dir:?}/$f.new"
    mv "$tmp/$name/$f" "$dir/$f.new"
    rm -rf "${dir:?}/$f"
    mv "$dir/$f.new" "$dir/$f"
  fi
done

mkdir -p "$bin"
ln -sf "$dir/kelbo" "$bin/kelbo"
say "Installato in $dir (comando: $bin/kelbo)"
case ":$PATH:" in
  *":$bin:"*) ;;
  *)
    case "${SHELL:-}" in
      */fish) say "Aggiungi $bin al PATH per usare il comando kelbo: fish_add_path $bin" ;;
      */zsh) say "Aggiungi $bin al PATH per usare il comando kelbo: echo 'export PATH=\"$bin:\$PATH\"' >> ~/.zprofile" ;;
      *) say "Aggiungi $bin al PATH per usare il comando kelbo" ;;
    esac ;;
esac

if [ "$os" = unknown-linux-gnu ] && ! (ldconfig -p 2>/dev/null | grep -q libwebkit2gtk-4.1); then
  say "Per la finestra di Kelbo serve WebKitGTK (Debian/Ubuntu: sudo apt install libwebkit2gtk-4.1-0; Fedora: sudo dnf install webkit2gtk4.1); senza, Kelbo gira come server e l'interfaccia è nel browser"
fi
if [ -n "${WSL_DISTRO_NAME:-}" ]; then
  say "WSL: con Kelbo anche su Windows, \"kelbo open\" da Windows apre la finestra su questo Kelbo (http://localhost:3500)"
fi
if ! command -v node >/dev/null 2>&1; then
  say "Node.js non trovato: serve per le estensioni in JavaScript (quelle incluse comprese)"
fi

if [ "$service" = 1 ]; then
  "$dir/kelbo" service install
else
  say "Avvio: kelbo   (all'accesso: kelbo service install)"
fi
