# Kelbo 3 — roadmap

Kelbo 3 is the core of Kelbo in Rust; see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Each milestone ends with something that runs: from the first one on, the Rust core serves the real Kelbo frontend.

Status legend: `[ ]` to do · `[~]` in progress · `[x]` done

## M1 — Skeleton: HTTP server and frontend

- [x] **M1.1** Cargo workspace, `kelbo` executable: `KELBO_PORT`, `KELBO_CONFIG`, `KELBO_HOME` like Kelbo 2; `kelbo --version`
- [x] **M1.2** `public/` of Kelbo 2 copied here (`scripts/sync-kelbo2.sh`, source in `KELBO2_SOURCE`) and served as it is: CSP and security headers, allowed `Host`, `Origin` / `Referer` check, JSON bodies only on `/api` writes; the 16 MB limit comes with the first JSON routes (M2)
- [x] **M1.3** Error bodies `{ error, code, params }` with the core's catalogs (`public/core/i18n/*.json`, `{param}` and plurals as in Kelbo 2), `GET /api/core/i18n/languages` (core languages; the extensions' ones with M3)
- [~] **M1.4** CI: build and `cargo test` on Linux, macOS, Windows; Kelbo 2's `testkit` able to start the Rust executable (`KELBO_SERVER`)

## M1b — One executable with its own window

- [x] **M1b.1** Frontend embedded in the executable (`rust-embed`), catalogs and languages read from it
- [x] **M1b.2** Own window (`wry`/`tao`, feature `window`, default on): `--headless`, fallback without a display, window on an already running Kelbo, external links in the system browser, downloads in Downloads, stop signal closes the window
- [ ] **M1b.3** Window size and position remembered; tray icon and what closing the window does (decided with M5)

## M2 — Configuration, projects, vault, layout

- [ ] **M2.1** `config.json` by sections (read, validate, write atomically), export and import with the boxes
- [ ] **M2.2** Projects and folders (`/api/core/projects`, scan, import, traits)
- [ ] **M2.3** Vault byte-compatible with Kelbo 2 (a vault created by 2.x opens in 3.0 and the other way round)
- [ ] **M2.4** Layout (tabs, rail, positions, theme), `GET /api/core/system`, events stream `GET /api/core/events`
- [ ] **M2.5** The core tests of Kelbo 2 that touch only these pass against the Rust core

## M3 — node-host: the JavaScript extensions run

- [ ] **M3.1** Manifests read and validated in Rust (built-in and installed folders, dependencies, kinds, `kelbo` version ranges)
- [ ] **M3.2** `node-host` (see [docs/NODE-HOST.md](docs/NODE-HOST.md)): loading, `ctx` over JSON-RPC, reverse proxy of `/api/ext/*` with streams
- [ ] **M3.3** Config sections, MCP tools, services, providers, `running()`, `shutdown()` of JavaScript extensions
- [ ] **M3.4** Host restarted after a crash; extensions reloaded, enabled and disabled without restarting Kelbo
- [ ] **M3.5** The whole Kelbo 2 suite and the kelbo-extensions suite pass against the Rust core

## M4 — MCP, extensions admin, updates

- [ ] **M4.1** MCP server (`/mcp`, token, tools of all extensions), the stdio bridge
- [ ] **M4.2** Catalog, install, update, restore and remove of extensions
- [ ] **M4.3** Self-update from GitHub releases, `kelbo service install` (no PM2), restart from the interface

## M5 — Release 3.0.0

- [ ] **M5.1** Executables for Linux, macOS, Windows in the release, install scripts updated
- [ ] **M5.2** README, CHANGELOG, migration notes (none needed for data: what changes is how Kelbo is installed and started)

## After 3.0.0: native interface

The basic functions of the shell rewritten as native widgets one at a time (header, project sidebar, settings and vault dialogs, extensions panel); the sections of the extensions stay web pages in the webview. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#native-interface-direction).

## Then

Rewriting extensions in Rust (in `extensions-rs`), starting where Rust gives the most: search and replace in the project and the file watcher of the Editor, Git, the terminal (`portable-pty`), Docker, tunnels, databases.
