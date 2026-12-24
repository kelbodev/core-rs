# Kelbo 3 (core in Rust)

The core of [Kelbo](https://github.com/kelbodev/kelbo) — the local developer dashboard — rewritten in Rust: same HTTP API, same frontend, same `config.json` and vault, same extensions. JavaScript extensions keep running through `node-host` until they are rewritten.

**Status: early work, not usable yet.** Kelbo 2 (Node.js) is the version to use. See [ROADMAP.md](ROADMAP.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Build

```sh
cargo build --release
./target/release/kelbo --version
KELBO_PORT=3600 ./target/release/kelbo
```

## License

MIT, as Kelbo.
