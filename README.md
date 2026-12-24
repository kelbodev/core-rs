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
```

`public/` (embedded in the executable) is the frontend of Kelbo 2, copied from the commit recorded in `KELBO2_SOURCE` with `scripts/sync-kelbo2.sh <checkout of Kelbo 2> <ref>`.

## License

MIT, as Kelbo.
