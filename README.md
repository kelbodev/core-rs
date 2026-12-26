# Kelbo 3 (core in Rust)

The core of [Kelbo](https://github.com/kelbodev/kelbo) — the local developer dashboard — rewritten in Rust: same HTTP API, same frontend, same `config.json` and vault, same extensions. JavaScript extensions keep running through `node-host` until they are rewritten.

**Status: pre-release (`3.0.0-alpha`).** It runs Kelbo 2's frontend and extensions and passes Kelbo 2's test suite; Kelbo 2 (Node.js) is still the version to rely on until 3.0.0. Coming from Kelbo 2: [docs/MIGRATION.md](docs/MIGRATION.md). See also [ROADMAP.md](ROADMAP.md), [CHANGELOG.md](CHANGELOG.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

One executable: `kelbo` opens its own window (the system's web engine, no browser), or with `--headless` runs only the server for a browser tab on `http://localhost:3500`. `kelbo open` opens only the window, on a Kelbo already running (for example from Windows on Kelbo inside WSL). On Linux the window is the separate executable `kelbo-window`, next to `kelbo`, so `kelbo` starts without WebKitGTK too (as the server). The window is the native shell `kelbo-shell` (next to `kelbo` in the release, see [docs/NATIVE-UI.md](docs/NATIVE-UI.md)): native sections drawn by Kelbo, web blocks and web sections inside it. Without it, when it does not open, or with `KELBO_WINDOW=web`, Kelbo opens the web window instead, where the native sections cannot be shown.

## Install

From the GitHub releases (Linux, macOS, Windows; checked against `SHA256SUMS`), into `~/.kelbo3/app` (`config.json` and the rest of `~/.kelbo3` are not touched, nor is Kelbo 2's `~/.kelbo`):

```sh
curl -fsSL https://raw.githubusercontent.com/kelbodev/core-rs/main/install.sh | sh                 # Linux, macOS
curl -fsSL https://raw.githubusercontent.com/kelbodev/core-rs/main/install.sh | sh -s -- --service  # and start it at login
```

```powershell
irm https://raw.githubusercontent.com/kelbodev/core-rs/main/install.ps1 | iex                     # Windows
```

Kelbo 3 has its own folder, `~/.kelbo3` (`KELBO_HOME` for another), separate from Kelbo 2's `~/.kelbo`. At the first start it copies `~/.kelbo` there (configuration, vault, extension data, MCP token; not the installed extensions, their lock file and backups), and, with no `config.json` yet and no `KELBO_CONFIG`, Kelbo 2's `config.json` from `~/kelbo` (or `~/devdock`): same projects, tunnels, connections and master password. Kelbo 2's files are left as they are ([docs/MIGRATION.md](docs/MIGRATION.md)).

Options: `--dir`, `--version vX.Y.Z`, `--service` (PowerShell: `-Dir`, `-Version`, `-Service`; also `KELBO_DIR`, `KELBO_VERSION`, `KELBO_SERVICE=1`). The command goes in `~/.local/bin` (Windows: the folder is added to the user's `PATH`). The release bundles the built-in extensions, all compiled into the executable: Node.js is needed only for installed extensions with a JavaScript backend.

- **At login, without PM2**: `kelbo service install` (also `uninstall`, `status`, `print`) installs a user service with no administrator rights: a systemd user unit on Linux, a LaunchAgent on macOS, an entry in the user's `Run` key on Windows. The service runs `kelbo --service` (server only) with the `KELBO_PORT`, `KELBO_CONFIG`, `KELBO_HOME`, `KELBO_NODE`, `KELBO_EXTENSIONS_DIR` set when it was installed and, on Linux and macOS, the terminal's `PATH`, `SHELL` and `LANG` (systemd and launchd start with a minimal `PATH`, without Homebrew or nvm; install the service again after changing it); `kelbo` then opens a window on it.
- **Updates**: the Extensions panel shows a newer release (checked 15 s after start and once a day), its release notes, what a restart stops; *Update* downloads the archive for this system, checks it against `SHA256SUMS`, replaces the files of the release (the executable, `extensions/`, `RELEASE`) keeping the previous ones in `.previous` for *Previous version*, then restarts Kelbo: systemd and launchd start the service again, otherwise Kelbo starts itself again with the same arguments. A copy built locally (no `RELEASE` file next to the executable) is not updated.

## Build

The repository is a Cargo workspace: `kelbo` and `window/` (`kelbo-window`, the window through wry/tao). On Linux the window needs WebKitGTK to build and to open (Debian/Ubuntu: `sudo apt install libwebkit2gtk-4.1-dev libgtk-3-dev`); `cargo build --release --workspace` builds both executables, `kelbo` itself is not linked to WebKitGTK. `cargo build --no-default-features` builds the server only. The native shell is a workspace of its own: `cargo build --release --manifest-path shell/Cargo.toml` (copy `shell/target/release/kelbo-shell` next to `kelbo`).

```sh
cargo build --release
./target/release/kelbo --version
KELBO_PORT=3600 ./target/release/kelbo              # window
KELBO_PORT=3600 ./target/release/kelbo --headless   # server only
KELBO_PORT=3600 ./target/release/kelbo mcp          # stdio bridge to the MCP server (Claude Desktop and similar clients)
./target/release/kelbo ext list                     # extensions; also install <url|code>, update, remove, check
./target/release/kelbo service print                # the user service kelbo service install would write
```

`public/` (embedded in the executable) is the frontend of Kelbo 2, copied from the commit recorded in `KELBO2_SOURCE` with `scripts/sync-kelbo2.sh <checkout of Kelbo 2> <ref>`, with Kelbo 3's own changes on top (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#keeping-up-with-kelbo-2)).

A tag `v3.x.y` (the version in `Cargo.toml`) starts `.github/workflows/release.yml`: executables for `x86_64`/`aarch64` Linux, Apple Silicon macOS (`aarch64`; Intel Macs are not built) and `x86_64` Windows, each archive with the built-in extensions (those of [extensions-rs](https://github.com/kelbodev/extensions-rs) at the commit in `EXTENSIONS_SOURCE`, with their npm dependencies) and a `RELEASE` file, and `SHA256SUMS`; the notes come from the version's section of `CHANGELOG.md`. A tag with `-` (`v3.0.0-beta.1`) is a pre-release, offered as an update only to pre-release versions.

Extensions are read from `KELBO_EXTENSIONS_DIR` (built-in; default: `extensions` next to the executable) and `~/.kelbo3/extensions` (installed, from Kelbo 3's own catalog: `installable/` of [extensions-rs](https://github.com/kelbodev/extensions-rs), `index.json`; Kelbo 2's catalog, kelbo-extensions, is separate). The built-in ones are written in Rust and compiled in ([extensions-rs](https://github.com/kelbodev/extensions-rs)); those with a JavaScript backend need Node.js (`node` on the `PATH`, or `KELBO_NODE`): `node-host`, embedded in the executable too, runs them ([docs/NODE-HOST.md](docs/NODE-HOST.md)). `node-host/lib` comes from the same Kelbo 2 commit; `node-host/vendor/express.js` is Kelbo 2's Express in one file (`scripts/vendor-express.sh <checkout of Kelbo 2>`).

## Tests

```sh
cargo test
cargo build --release --no-default-features
scripts/kelbo2-tests.sh <checkout of Kelbo 2>             # Kelbo 2's own tests against this core, the Kelbo 3 differences, the comparisons
scripts/kelbo2-tests.sh <checkout of Kelbo 2> tests/x.test.js
```

`scripts/kelbo2-tests.sh` runs Kelbo 2's test files unchanged against the Rust executable (`tests/kelbo2/preload.js` replaces the start of `server.js` in its testkit), runs `tests/kelbo2/kelbo3.test.js` for what Kelbo 3 does differently on purpose (`kelbo mcp`, `kelbo ext`: the executable itself instead of Kelbo 2's Node.js scripts; updating from releases against a local fake of the GitHub API, `kelbo service print`), then sends the same requests to both versions (`tests/kelbo2/compare.js`) and opens the vault across them (`tests/kelbo2/vault.js`). The checkout needs `npm install`.

## License

[Apache License 2.0](LICENSE), as Kelbo 2.
