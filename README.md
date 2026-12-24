# Kelbo 3 (core in Rust)

The core of [Kelbo](https://github.com/kelbodev/kelbo) — the local developer dashboard — rewritten in Rust: same HTTP API, same frontend, same `config.json` and vault, same extensions. JavaScript extensions keep running through `node-host` until they are rewritten.

**Status: early work, not usable yet.** Kelbo 2 (Node.js) is the version to use. See [ROADMAP.md](ROADMAP.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

One executable: `kelbo` opens its own window (the system's web engine, no browser), or with `--headless` runs only the server for a browser tab on `http://localhost:3500`.

## Build

On Linux the window needs WebKitGTK (Debian/Ubuntu: `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev`); `cargo build --no-default-features` builds the server only.

```sh
cargo build --release
./target/release/kelbo --version
KELBO_PORT=3600 ./target/release/kelbo              # window
KELBO_PORT=3600 ./target/release/kelbo --headless   # server only
KELBO_PORT=3600 ./target/release/kelbo mcp          # stdio bridge to the MCP server (Claude Desktop and similar clients)
./target/release/kelbo ext list                     # extensions; also install <url|code>, update, remove, check
```

`public/` (embedded in the executable) is the frontend of Kelbo 2, copied from the commit recorded in `KELBO2_SOURCE` with `scripts/sync-kelbo2.sh <checkout of Kelbo 2> <ref>`.

Extensions are read from `KELBO_EXTENSIONS_DIR` (built-in; default: `extensions` next to the executable) and `~/.kelbo/extensions` (installed), as in Kelbo 2. Those with a JavaScript backend need Node.js (`node` on the `PATH`, or `KELBO_NODE`): `node-host`, embedded in the executable too, runs them ([docs/NODE-HOST.md](docs/NODE-HOST.md)). `node-host/lib` comes from the same Kelbo 2 commit; `node-host/vendor/express.js` is Kelbo 2's Express in one file (`scripts/vendor-express.sh <checkout of Kelbo 2>`).

## Tests

```sh
cargo test
cargo build --release --no-default-features
scripts/kelbo2-tests.sh <checkout of Kelbo 2>             # Kelbo 2's own tests against this core, the Kelbo 3 differences, the comparisons
scripts/kelbo2-tests.sh <checkout of Kelbo 2> tests/x.test.js
```

`scripts/kelbo2-tests.sh` runs Kelbo 2's test files unchanged against the Rust executable (`tests/kelbo2/preload.js` replaces the start of `server.js` in its testkit), runs `tests/kelbo2/kelbo3.test.js` for what Kelbo 3 does differently on purpose (`kelbo mcp`, `kelbo ext`: the executable itself instead of Kelbo 2's Node.js scripts), then sends the same requests to both versions (`tests/kelbo2/compare.js`) and opens the vault across them (`tests/kelbo2/vault.js`). The checkout needs `npm install`.

## License

MIT, as Kelbo.
