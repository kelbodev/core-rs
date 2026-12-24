# Kelbo 3 — roadmap

Kelbo 3 is the core of Kelbo in Rust; see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Each milestone ends with something that runs: from the first one on, the Rust core serves the real Kelbo frontend.

Status legend: `[ ]` to do · `[~]` in progress · `[x]` done

## M1 — Skeleton: HTTP server and frontend

- [x] **M1.1** Cargo workspace, `kelbo` executable: `KELBO_PORT`, `KELBO_CONFIG`, `KELBO_HOME` like Kelbo 2; `kelbo --version`
- [x] **M1.2** `public/` of Kelbo 2 copied here (`scripts/sync-kelbo2.sh`, source in `KELBO2_SOURCE`) and served as it is: CSP and security headers, allowed `Host`, `Origin` / `Referer` check, JSON bodies only on `/api` writes; the 16 MB limit comes with the first JSON routes (M2)
- [x] **M1.3** Error bodies `{ error, code, params }` with the core's catalogs (`public/core/i18n/*.json`, `{param}` and plurals as in Kelbo 2), `GET /api/core/i18n/languages` (core languages; the extensions' ones with M3)
- [x] **M1.4** CI: build and `cargo test` on Linux, macOS, Windows; the tests of Kelbo 2 run against the Rust executable without changing Kelbo 2 (`tests/kelbo2/preload.js` replaces the start of `server.js` in its testkit, `scripts/kelbo2-tests.sh`)

## M1b — One executable with its own window

- [x] **M1b.1** Frontend embedded in the executable (`rust-embed`), catalogs and languages read from it
- [x] **M1b.2** Own window (`wry`/`tao`, feature `window`, default on): `--headless`, fallback without a display, window on an already running Kelbo, external links in the system browser, downloads in Downloads, stop signal closes the window
- [ ] **M1b.3** Window size and position remembered (closing the window stops Kelbo, no tray icon: decided for 3.0)

## M2 — Configuration, projects, vault, layout

- [x] **M2.1** `config.json` by sections (read on every access, validated, written atomically one write at a time, same format and key order as `JSON.stringify(cfg, null, 2)`), export and import; JSON bodies as `express.json` (16 MB, strict, `{}` without a body)
- [x] **M2.2** Projects and folders (`/api/core/projects`, scan, import, core traits; the extensions' traits and project links with M3)
- [x] **M2.3** Vault byte-compatible with Kelbo 2: a vault created by 2.x opens in 3.0 and the other way round, also after a password change. Changing the password re-encrypts every `{ iv, tag, data }` in `config.json`, whichever section it is in (Kelbo 2 asks each extension; here no secret can stay on the old key, also of an extension that is not running)
- [x] **M2.4** Layout (tabs, rail, positions, theme; the extensions in each position with M3), `GET /api/core/system`, events stream `GET /api/core/events`
- [x] **M2.5** Against the Rust core: the tests of Kelbo 2 that use no extension (`security`, `pwa`), the same 57 requests sent to Kelbo 2 and to Kelbo 3 give the same answers and a byte-identical `config.json` (`tests/kelbo2/compare.js`), the vault opened and changed across the two (`tests/kelbo2/vault.js`); in CI at the commit of `KELBO2_SOURCE`. The other test files of Kelbo 2 need test extensions: they are the acceptance of M3

## M3 — node-host: the JavaScript extensions run

- [x] **M3.1** Manifests read and validated in Rust (built-in and installed folders, dependencies, kinds, `kelbo` version ranges), states and start order, add-ons, `/api/core/extensions`, `/ext/<code>/<file>`, the extensions' languages, positions and tab order. The `kelbo` range of a manifest is checked against the version of Kelbo 2 whose contract Kelbo 3 implements (`KELBO2_SOURCE`), so the extensions written for 2.x load unchanged; a language that only an extension brings, without `_meta`, takes its names from a table of the most common languages (Kelbo 2 asks `Intl`)
- [x] **M3.2** `node-host` (see [docs/NODE-HOST.md](docs/NODE-HOST.md)): embedded in the executable, loading, `ctx` over JSON-RPC on a local TCP connection with the synchronous calls of Kelbo 2 kept synchronous (`Atomics.wait`), the extensions' config sections validated by their own rules, reverse proxy of `/api/ext/*` with streams
- [x] **M3.3** Config sections, services, providers, `running()`, `shutdown()`, project traits (`projectTraits`, `detectTrait`) and project links of JavaScript extensions; enable, disable and reload without restarting Kelbo (`/api/core/extensions-admin/<code>/enabled`, `/reload`). The MCP tools are listed and called with the MCP server (M4)
- [x] **M3.4** Host restarted after a crash (with a growing wait, routes answering `502` meanwhile); extensions reloaded, enabled and disabled without restarting Kelbo (M3.3)
- [ ] **M3.5** The whole Kelbo 2 suite and the kelbo-extensions suite pass against the Rust core. Status: Kelbo 2's suite, extensions included, 232 of 235: two tests of updating Kelbo itself (Kelbo 2 updates its git checkout, Kelbo 3 its release: tested in `tests/kelbo2/kelbo3.test.js`) and the bridge command (`kelbo mcp` on purpose, also the last check of `home.test.js`). The kelbo-extensions suite passes (193; 13 skipped need Docker or downloads). `tests/events.test.js` sometimes misses NPM's second `npm:processes` against Kelbo 2 too

## M4 — MCP, extensions admin, updates

- [x] **M4.1** MCP server (`/mcp`, token, tools of all extensions), the stdio bridge: `/mcp` answers as Kelbo 2's (the SDK's Streamable HTTP transport without sessions, JSON answers), same token file; the bridge is `kelbo mcp`, so `GET /api/core/mcp` proposes the executable instead of `node bin/kelbo-mcp.js` (the one expected difference in Kelbo 2's `mcp-bridge` test)
- [x] **M4.2** Catalog, install, update, restore and remove of extensions: the same files as Kelbo 2 (`~/.kelbo/extensions.lock.json`, `extensions/`, `backups/`), git without prompts and with `ext::` off, catalogs over HTTPS with the system's certificates, a check at start and once a day; `kelbo ext list|install|update|remove|check` through the API when Kelbo runs, on the files otherwise. Versions are checked against the extension contract (Kelbo 2's version in `KELBO2_SOURCE`), which is also the `coreVersion` the panel shows
- [x] **M4.3** Self-update from GitHub releases, `kelbo service install` (no PM2), restart from the interface: the `/api/core/update*` routes of Kelbo 2 (check, release notes, what stops, update and rollback in streaming, restart) over the releases of `kelbodev/core-rs` instead of a git checkout: the archive for the running target, checked against `SHA256SUMS`, replaces the files of the release with the previous ones kept in `.previous`; `GET /api/core/update` describes the installation (`install`) instead of the checkout, and the panel's row of Kelbo was adapted. Restart: under `kelbo service` (systemd user unit, LaunchAgent) Kelbo exits and the service starts it again, otherwise it starts itself again and the new process waits for the port. Also `~/.devdock` moved to `~/.kelbo` at start as Kelbo 2 does. Kelbo 2's `self-update` tests stay an expected difference

## M5 — Release 3.0.0

- [x] **M5.1** Executables for Linux, macOS, Windows in the release, install scripts updated: `.github/workflows/release.yml` (four targets: Linux x86_64 and aarch64, macOS on Apple Silicon, Windows x86_64; built-in extensions bundled, `SHA256SUMS`, notes from `CHANGELOG.md`), `install.sh` (POSIX `sh`) and `install.ps1`. First published with `v3.0.0-alpha.1` (installed on macOS with `install.sh`); the build for Intel Macs was dropped afterwards
- [ ] **M5.2** README, CHANGELOG, migration notes (none needed for data: what changes is how Kelbo is installed and started). Done: [docs/MIGRATION.md](docs/MIGRATION.md), `CHANGELOG.md`, README status; Kelbo 2's `config.json` copied at the first start (it lives in Kelbo 2's folder, Kelbo 3's in `~/.kelbo`). Open: closed when 3.0.0 is released
- [x] **M5.3** Built-in extensions moved to [extensions-rs](https://github.com/kelbodev/extensions-rs): the nine of Kelbo 2.59.0 as they are, with their tests running against Kelbo 3 (`testkit.js`) and in CI against the latest release; the release workflow bundles the commit in `EXTENSIONS_SOURCE` instead of Kelbo 2's `extensions/`
- [x] **M5.4** Linux without WebKitGTK: the window is the separate executable `kelbo-window`, so `kelbo` starts as the server where WebKitGTK is missing (WSL without WSLg, servers, CI); `kelbo open` opens only the window on a Kelbo already running (Windows on Kelbo in WSL); WSL in [docs/MIGRATION.md](docs/MIGRATION.md)

## M6 — Built-in extensions in Rust

Each built-in extension rewritten in Rust in `extensions-rs` and compiled into the core, with the same HTTP API, `config.json` sections, translations and MCP tools (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#rust-extensions)).

- [x] **M6.1** The contract for extensions in Rust (`kelbo-ext` in `extensions-rs/api`, `src/native.rs`: start, routes in-process, errors from the extension's catalog, MCP tools) and the first one, `env`: same answers as the JavaScript version (compared byte for byte with Kelbo 2), its tests unchanged
- [x] **M6.2** `tunnels` (processes `ssh`/`autossh`, config sections, `running()`, services for JavaScript extensions, transports of JavaScript extensions): the contract grows with what it needs, answers compared byte for byte with Kelbo 2
- [ ] **M6.3** `npm`, `git`, `mock-server`, `http-client`, `dashboard` (done: `dashboard`, `mock-server`, `npm`, `git`)
- [ ] **M6.4** `db-client` and `db-mysql` (the last ones that need npm packages); then Node.js is needed only for installed extensions

## After 3.0.0: native interface

The basic functions of the shell rewritten as native widgets one at a time (header, project sidebar, settings and vault dialogs, extensions panel); the sections of the extensions stay web pages in the webview. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#native-interface-direction).

## Then

Rewriting the installable extensions of kelbo-extensions in Rust where Rust gives the most: search and replace in the project and the file watcher of the Editor, the terminal (`portable-pty`), Docker.
