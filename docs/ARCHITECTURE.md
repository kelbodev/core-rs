# Kelbo 3 — architecture

Kelbo 3 is the core of Kelbo rewritten in Rust. The goal is a core that starts in milliseconds, takes a few MB of memory and ships as one executable per platform, while **every extension written for Kelbo 2 keeps working** until it is rewritten — one at a time, when it is worth it.

This document describes the target and the decisions taken; [ROADMAP.md](../ROADMAP.md) has the steps, [NODE-HOST.md](NODE-HOST.md) the protocol between the core and the Node.js process that runs the JavaScript extensions.

## What stays the same

Kelbo 3 is a drop-in replacement for the Kelbo 2 server (`server.js`):

- **Same HTTP API.** `/api/core/*`, `/api/ext/<code>/*`, `/ext/<code>/*`, `/mcp`, the same security rules (allowed `Host`, `Origin` check on writes, JSON bodies only, token for MCP), the same error bodies `{ error, code, params }`.
- **Same frontend.** `public/` (shell, header, configuration, languages, themes) is served unchanged, embedded in the executable (`rust-embed`; in debug builds read from disk); it moves into this repository and evolves here. The frontend modules of the extensions (`view.js`, widgets, add-ons) do not change either.
- **Same data.** `config.json` with the same sections, the vault record (scrypt → HKDF-SHA256 → AES-256-GCM, same parameters and labels), the same files in Kelbo 3's own folder `~/.kelbo3` (installed extensions, `data/<code>`, lock file, MCP token; copied from Kelbo 2's `~/.kelbo` at the first start, without the installed extensions), the `KELBO_*` environment variables (`KELBO_PORT`, `KELBO_CONFIG`, `KELBO_HOME`…). A user switches from 2.x to 3.0 and back without migrating anything. Without `KELBO_CONFIG`, Kelbo 3 uses `config.json` in the Kelbo folder (`~/.kelbo`), since it has no checkout folder as Kelbo 2 has (`<checkout>/config.json`); at the first start Kelbo 3 copies Kelbo 2's `config.json` there (from `~/kelbo` or `~/devdock`; see [MIGRATION.md](MIGRATION.md)), or `KELBO_CONFIG` points at another file.
- **Same extension contract** (`docs/EXTENSIONS.md` of Kelbo 2): manifest `setting.json`, backend `ctx`, frontend `ctx`, config sections, export/import boxes, widgets, add-ons, providers, MCP tools, `ctx.events`.

Because the API is the same, **the Kelbo 2 test suite is the acceptance test of Kelbo 3**: its tests start the server as a process and talk HTTP to it (`lib/testkit.js`), so they can start the Rust executable instead (`KELBO_SERVER=<path>`). The core is compatible when the suite passes, the extensions' suites included.

## Processes

```
window (wry; kelbo-window on Linux) or browser ──HTTP──▶ kelbo (Rust)
                   ├─ /api/core, /mcp, static files, config, vault, projects, events, MCP server
                   ├─ /api/ext/<code> of a Rust extension ──▶ in-process (later)
                   └─ /api/ext/<code> of a JS extension ──HTTP (reverse proxy)──▶ node-host (Node.js)
                                                         ◀──JSON-RPC (ctx calls)──┘
```

- **`kelbo`** owns everything that is shared: the HTTP server, `config.json` (only the core writes it), the vault and its key (the key never leaves the core), the projects, the event stream of the pages, the MCP server, installing and updating extensions, the manifests and their validation.
- **`node-host`** is a small Node.js program shipped with the core. It loads the backend modules of all JavaScript extensions in one process — as Kelbo 2 does today — and gives each one the same `ctx`, implemented as calls to the core. It is started only if at least one enabled extension has a JavaScript backend; without them Kelbo 3 does not need Node.js at all.

### Why a reverse proxy and not messages for the requests

An extension route is an Express handler that reads `req` and writes `res`, often as a stream (SSE for processes, git actions, the LSP bridge, terminals). Forwarding requests as HTTP keeps all of that working unchanged — streaming, `Last-Event-ID`, large bodies, uploads — and costs one local hop. The JSON-RPC channel is used only for what goes the other way: `ctx` calls from the extensions to the core, and the core's calls to the extensions (MCP tools, `running()`, `shutdown()`, config section rules, events).

The core applies the security middleware before proxying, so the host listens only on `127.0.0.1` with a random port and a per-start secret header, and never sees a request the core would refuse.

### Rust extensions

An extension rewritten in Rust is compiled into the core (a crate implementing the same contract: routes, config sections, MCP tools, services).

How it works (`src/native.rs`; done: all of them):

- The crates live in `extensions-rs`: `api/` is `kelbo-ext` (traits `Extension` and `Ctx`, `Error`, `Request`, `Section`, `Service`, `Provider`), and each rewritten extension is a crate in its own folder, next to its manifest, frontend and translations. core-rs depends on them by git at the commit in `EXTENSIONS_SOURCE` (CI checks that `Cargo.toml` and `EXTENSIONS_SOURCE` name the same commit), so the compiled code and the folders in the archive always match. `native::create` maps an extension code to its crate.
- The manifest says `"backend": { "native": true, "routes": [...] }` instead of `"module"`. Starting such an extension creates the instance in-process (no `node-host`, which is not started at all when no JavaScript extension needs it); it fails, and the extension is disabled with the reason, when the extension is not built in (an installed extension cannot take compiled code by using the same code), when this executable has no crate for it, or when a handler named in the manifest (routes and `mcp.tools`) does not exist.
- `/api/ext/<code>/…` of a native extension is answered in-process: routes matched as Express 4 does (`:name` segments, decoded parameters with 400 on a bad escape, case-insensitive, optional trailing slash, HEAD as GET, 404 page otherwise), the body read as `express.json()`, the handler run on a blocking thread. Errors carry the extension's catalog (`errors.<name>`, code `<extension>.<name>`) as `ctx.error()`; an unexpected error is `core.internal`. MCP tools are called in-process and shaped as `node-host`'s `toolResult`/`toolError`.
- What the JavaScript contract offers is in `Ctx` and `Extension` too: `config.json` sections with their rules (validate, normalize, merge on import: a non-`ConfigError` failure is `core.section_invalid` as in Kelbo 2), events to the pages, `running()`, `projectLinks()`, `shutdown()`, streaming routes (`"stream": true` in the manifest: `Extension::stream` gets an `Sse` with the format and heartbeat of `ctx.sse`, event ids and `end()`; `Request` has the headers, for `Last-Event-ID`), `ctx.dataDir()`, `ctx.dir`, the vault (`ctx.vault`: state, encrypt, decrypt; the key stays in the core) with the lock and reset hooks (`Extension::vault_lock`, `vault_reset`, as `vault.register({ lock, reset })`: on reset the core writes the sections the extension returns, which must be its own), errors with extra fields in the answer (`Error::with_extra`, as the fourth argument of `ctx.error`), and the services of another Rust extension (`Ctx::require`, `Ctx::service_call`: in-process, only towards Rust extensions declared among the dependencies; errors keep the message from the catalog of the extension that raised them). Between the two runtimes: a JavaScript extension's `ctx.require('<rust extension>')` gets the services the Rust code declares (`service.*` of `node-host`), and the Rust code uses the providers of JavaScript extensions (`ctx.providers`, `provider_call`, `provider_start` / `provider_stop` for a process with its callbacks; `provider.*` in [NODE-HOST.md](NODE-HOST.md)). Providers can be Rust too (`Ctx::provider_object`: the object a built-in extension's `provider_object` gives for its `provides` entry, listed before the JavaScript ones), and a JavaScript provider object can be used member by member (`Ctx::provider_invoke`, `provider_handle`: what is not plain data stays in `node-host` behind a handle), as `db-client` does with the engines. Routes with `"download": true` get a `Body` (status and headers first, then the body in pieces, with backpressure: `write` waits while the client is slow); `Error::reply` answers with a body chosen by the handler (the 428 of a confirmation); `backend.jsServices` adds the exports of a JavaScript file to the services that JavaScript extensions see. Process events from `node-host` are delivered to `Extension::provider_event` in order, on the thread that reads `node-host`, so the extension must not call back into `node-host` from there.
- A rewrite answers exactly as the JavaScript it replaces: before the JavaScript is removed the same requests are sent to Kelbo 2 and to Kelbo 3 and compared byte for byte, and the extension's JavaScript tests run unchanged against the Rust version.
- To build with a local checkout of `extensions-rs`: `cargo build --config 'patch."https://github.com/kelbodev/extensions-rs".kelbo-ext.path="../extensions-rs/api"' --config '…kelbo-ext-env.path="../extensions-rs/env"'`, one `--config` for each crate (this rewrites `Cargo.lock`: do not commit it).

 The official extensions are few and released together with the core, so in-process is the simplest and fastest choice. Installable third-party extensions keep using the JavaScript contract through `node-host`; installed extensions written in Rust run as processes of their own (below).

### Installed extensions in Rust

An installed extension (`installable/` of extensions-rs, M7) can be written in Rust too, without being compiled into the core: it is the same kind of crate (`kelbo-ext`), built as a small executable of its own with `kelbo-ext-process` (`fn main() { kelbo_ext_process::run(create) }`), and the core runs it as a process, one per extension (`src/process.rs`).

- Manifest: `"backend": { "executable": "<name>", "routes": [...] }` (routes, `stream`, `download`, `mcp.tools`, `provides` as for the compiled-in ones). The executable is `bin/<name>` (`bin/<name>.exe` on Windows) in the extension folder: the installer downloads it for the running target from the release of the extension's tag (`https://github.com/<owner>/<repo>/releases/download/<code>@<version>/<name>-<target>[.exe]`, target as in Kelbo's own releases, e.g. `x86_64-unknown-linux-gnu`), checks it against the `SHA256SUMS` of the same release and makes it executable; a folder that already has `bin/<name>` (a local folder, a repository that commits it) keeps its own. `KELBO_EXT_ASSETS_URL` replaces the release address (`<url>/<tag>/<file>`), for tests and mirrors. Update and restore treat it as the rest of the folder.
- Start: the core listens on `127.0.0.1:0` and starts the executable with `KELBO_EXT_RPC` (the port), `KELBO_EXT_SECRET` (random per start), `KELBO_EXT_CODE` and `KELBO_PID` (the core's process id), plus the core's `KELBO_*` variables; working folder the extension folder. As with `node-host` the channel is a TCP connection with one JSON-RPC 2.0 message per line and requests both ways (stdin and stdout are not used: the extension starts processes that inherit them); stdout and stderr are logs. The process sends `ext.hello { secret, pid, protocol }`, the core answers with the extension's folder, data folder and contract, then asks `ext.start`, whose answer lists the handlers, tools, services, sections and optional functions, as `Extension` declares them.
- Calls: each method of `Extension` is a request from the core (`ext.route`, `ext.tool`, `ext.service`, `ext.running`, `ext.projectLinks`, `section.validate|normalize|merge`, `vault.lock|reset`, `ext.shutdown`), each method of `Ctx` a request from the process (`config.get`, `config.update`, `projects.*`, `events.emit`, `vault.*`, `service.call`, `provider.*`), answered by the same code that serves the compiled-in extensions. Both sides serve requests on threads of their own, so a call can call back (a `config.update` that validates the extension's own section). Streams and downloads: the core opens them with `ext.stream` / `ext.download` and an id; the process sends `body.head`, `body.write` (waiting for the answer: backpressure), `sse.send`, and the core sends the notification `stream.closed` when the client goes away. An SSE stream stays open after `ext.stream` returns, as `ctx.sse(res)` does in Kelbo 2: the process keeps writing to it until it sends `sse.end`, the client goes away or the process exits (then the stream is closed); a download ends when `ext.download` returns (a download that fails after its headers is cut short, so the client never takes it for complete). Errors cross as `kelbo-ext` `Error`s (name, params, status, extra, raw body), messages from the extension's own catalog as for the compiled-in ones.
- Not across processes: `provider_object` (Rust objects). An installed Rust extension serves its providers as the JavaScript ones are served instead: `Extension::serves_providers` and the `served_*` methods (JSON values: `served_call` for `method(...args)`, `served_invoke` / `served_handle` with the `{ path, args?, handle? }` requests, the `{ ok | error | missing }` answers and the `$handle` objects of `provider.invoke`, `served_start` / `served_stop` for a process with its events). The core lists those providers with `native: false`, so whoever uses them calls `provider_call`, `provider_invoke`, `provider_handle`, `provider_start` and `provider_stop` exactly as for a JavaScript provider, and routes the call to the extension (`ext.providerCall|Invoke|Handle|Start|Stop`) instead of `node-host`. The events of a started process come back as the notification `provided.event`; the core gives each start a handle of its own (two extensions may pick the same one), maps it back to the handle of the extension that started it, and reports an exit for every process still running when the provider's executable stops or crashes. Errors with a status from 400 to 499 carry the message from the provider's catalog, as from `node-host`.
- Lifetime: stopped (shutdown, then the process group) when the extension is disabled, reloaded or Kelbo stops; restarted after a crash with a growing wait, its routes answering `502` meanwhile, as `node-host`.
- Kelbo 2 cannot run them. A version of an extension for Kelbo 3 only says `"kelbo": ">=3"` (a range Kelbo 2 never satisfies, so it keeps the last JavaScript version) and `"kelbo3": "<range>"`: when `kelbo3` is there Kelbo 3 checks it against its own version, otherwise it checks `kelbo` against the contract version (`KELBO2_SOURCE`), as before. Kelbo 2 validates a manifest before checking its range, and wants `backend.module`: a version for Kelbo 3 only keeps a stub module (`"module": "kelbo2.js"`, never loaded: Kelbo 3 runs the executable, Kelbo 2 skips the version), so Kelbo 2's preview goes on to the older tags. Kelbo 2 looks at the newest five tags at most: after more versions for Kelbo 3 only, its users pick the JavaScript one by tag. The example extension `runtime/examples/demo.rs` of extensions-rs, with `runtime/tests/process.test.js`, covers the whole contract.

## The page's connections

A page holds one connection to the core, the WebSocket, plus the mux only for the streams of the extensions that do not use it:

- `GET /api/core/events`: the server's events (`ctx.events.emit`). Since 3.0.0-beta.7 the page receives them on the WebSocket (`{ ext: "core", sub, open: "/events" }`, the same `{ type, data }` events); this route is used only when the WebSocket cannot be opened, and by Kelbo 2's clients.
- `GET /api/core/mux` (since 3.0.0-beta.4): the SSE streams of the extensions (`ctx.api.events`) that do not use the WebSocket. The core opens each stream inside (`POST /api/core/mux/{id}/open`) and forwards its events.
- `GET /api/core/ws` (since 3.0.0-beta.5): one WebSocket for the extensions whose manifest declares `"transport": { "ws": true }`. `ctx.api.get/post/put/del` and `ctx.api.events` of those extensions travel on it as messages; every message names its extension (`ext`), and the core routes it to that extension's routes, the same ones HTTP reaches (the HTTP routes stay):
  - request `{ ext, id, method, path, body? }` → `{ ext, id, status, body }` (`path` relative to the extension, `/sessions/t1/input`);
  - stream `{ ext, sub, open: path, lastEventId? }` → `{ ext, sub, ok, status? }`, then `{ ext, sub, d, i? }` per event and `{ ext, sub, e: true }` at the end; `{ ext, sub, close: true }` closes it.

  The core accepts the WebSocket only with Kelbo's own `Origin`, and refuses (`403 ws_not_allowed`) a message for an extension that is not active or did not declare it, and (`400 bad_request`) a path outside its routes. `ctx.api.stream` (POST with an SSE answer) and downloads stay on HTTP. `ext: "core"` is reserved: only the events stream, never a request. When the WebSocket cannot be opened (three failures, retried every 30 s) the shell sends the requests over HTTP and the streams over the mux, so an extension works the same either way.

## Crates

| Crate | What |
|---|---|
| `axum` + `tower-http` | HTTP server, static files, compression |
| `tokio` | async runtime, processes, timers |
| `serde`, `serde_json` | config, manifests, API bodies |
| `scrypt`, `hkdf`, `sha2`, `aes-gcm` | vault, byte-compatible with Kelbo 2 |
| `rmcp` | MCP server (Streamable HTTP) |
| `notify` | file watching (Git, Editor) once those move to Rust |
| `ureq` | catalogs, updates of Kelbo itself (system certificates) |
| `flate2`, `tar`, `zip` | release archives of the self-update |

## Distribution

- One executable per platform (Linux x64/arm64, macOS on Apple Silicon, Windows x64; no build for Intel Macs) built by CI and attached to the GitHub release `v3.x.y`, with `public/` and `node-host/` embedded (or next to it).
- Each archive holds `kelbo` (or `kelbo.exe`), `extensions/` (the built-in ones) and `RELEASE` (`{ "version", "target" }`); the install scripts put it in `~/.kelbo3/app`. The self-update replaces only those files, keeping the previous ones in `.previous` (renames in the same folder, so the running executable can be replaced on Windows too), and remembers the previous version in `~/.kelbo/self-update.json` as Kelbo 2 does.
- **No PM2.** The executable runs as a user service (systemd user unit, launchd agent, Windows scheduled task or Startup entry) installed by `kelbo service install`; *Restart* and the self-update replace the executable and restart through the same service.
- Node.js is needed only while JavaScript extensions are enabled; the Extensions panel says which ones need it.

## Window

`kelbo` opens its own window: the same frontend in the web engine of the system (WebKit on macOS, WebView2 on Windows, WebKitGTK on Linux) through `wry`/`tao`, so no browser is opened and no Chromium is shipped. The window loads `http://127.0.0.1:<port>/` like a browser would: the HTTP server, on `127.0.0.1` only, is still there for the MCP server of the agents and the integration tests.

- `--headless` (or `KELBO_HEADLESS=1`): server only, for tests and for running as a service; without a display (no `DISPLAY` / `WAYLAND_DISPLAY` on Linux) Kelbo falls back to it by itself.
- A second `kelbo` started while one is running on the same port opens a window on the running one (Kelbo 2 or 3) instead of failing. `kelbo open [--port N]` does only that, and never starts a server: from Windows it opens the window on a Kelbo running inside WSL (WSL2 forwards its ports to the Windows `localhost`).
- Links outside Kelbo open in the system browser (only `http`, `https`, `mailto`, passed as an argument, never through a shell); downloads (configuration export…) go to the Downloads folder.
- Closing the window stops Kelbo, and a stop signal closes the window: every extension's `shutdown()` runs, so tunnels, processes and mock servers stop with it (decided for 3.0: no tray icon keeping Kelbo alive). Run as a service (`kelbo service install`), the server stays up and closing the window closes only the window.
- The window is the crate `window/` (`kelbo-window`). On macOS and Windows it runs inside `kelbo`. On Linux it is a separate executable, `kelbo-window <url> [<state file>]`, started by `kelbo`: WebKitGTK (`libwebkit2gtk-4.1`, which cannot be bundled) is needed only by it, so `kelbo` starts without it too (WSL without WSLg, servers, CI) and stays the server when the window cannot open, saying so. `kelbo-window` opens only `http://127.0.0.1:<port>/` or `localhost`, exits with 0 when the user closes it (then `kelbo` stops) and closes itself when `kelbo` exits, even when killed (end of its stdin, which `kelbo` holds). The window remembers its position, size and whether it was maximized in `window-state` in Kelbo's folder (plain `key=value` lines, written through a temporary file when the window closes); a saved position off every connected screen is not used. A build without the `window` feature is server only.

## Native interface (direction)

Decided after 3.0.0-alpha.6 (ROADMAP, "After 3.0.0"): not only the shell, but the extensions' sections too become native through a described interface, a tree of native components declared by the extension, where only the parts that need a web engine (terminal, code editor, diagrams) are declared as web blocks, each a webview inside the native layout. The paragraph below is the first step of that direction.

The window opens the way to native parts of the interface: once 3.0.0 is out, the basic functions of the shell (header, project sidebar, settings and vault dialogs, extensions panel) can be rewritten as native widgets one at a time, while the sections of the extensions stay web pages in the webview (they are what keeps installable extensions possible). Open points before starting: the toolkit (it must live next to the webview in the same window on all three systems), one look for native and web parts (themes, the `it`/`en` catalogs shared with the frontend). Kelbo is local only (it listens on `127.0.0.1`, and remote use is not a goal), so a part made native does not keep a web version for a browser tab.

## Built-in extensions

The extensions built into Kelbo 2 (`npm`, `git`, `tunnels`, `db-client`, `db-mysql`, `http-client`, `mock-server`, `env`, `dashboard`) **are in [`extensions-rs`](https://github.com/kelbodev/extensions-rs)**, moved there as they were in Kelbo 2.59.0, in JavaScript: `node-host` runs them like any installed extension, and each one is rewritten in Rust there when its turn comes (see [Rust extensions](#rust-extensions); done: all of them). The core repository holds only the core (shell, header, configuration, security, languages, vault, projects, events, MCP, extension management). Kelbo 3 still ships them: the release bundles the commit of `extensions-rs` recorded in `EXTENSIONS_SOURCE` (only the folders with a `setting.json`, with their npm dependencies, without tests and without the sources of the Rust ones, which are compiled in), so a fresh install has the same sections as Kelbo 2. A change to a built-in extension is made in `extensions-rs`, tested there against Kelbo 3, and reaches users when `EXTENSIONS_SOURCE` is moved to it before a release.

## Keeping up with Kelbo 2

Kelbo 2 keeps changing while Kelbo 3 is written. What Kelbo 3 takes from it (`public/`; the built-in extensions were taken once, at 2.59.0, and now live in `extensions-rs`) is copied from one commit by `scripts/sync-kelbo2.sh <checkout of Kelbo 2> [ref]`, which records the source in `KELBO2_SOURCE`; a later sync shows what changed since then (`git diff <recorded commit> <new ref> -- public`), so a change to the frontend made in 2.x is brought over on purpose, not lost.

`public/` also has changes of its own, which a sync (it replaces the whole folder) must keep: the row of Kelbo in the Extensions panel (`public/core/self-update.js`) and the `core.update.*` / `core.errors.update_*` keys of the core's catalogs describe an installation from a release and a restart without PM2. After a sync, `git diff -- public` shows them next to what came from Kelbo 2.

## What is not decided yet

- Windows service details and how the update replaces a running executable there.
