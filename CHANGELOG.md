# Changelog

All notable changes to Kelbo 3 (the core in Rust). Kelbo 2's history is in [kelbodev/kelbo](https://github.com/kelbodev/kelbo/blob/main/CHANGELOG.md).

## [Unreleased]

## [3.0.0-beta.11] - 2027-01-01

### Added
- **Database 1.5.0** (built-in, `builtins-web` branch of extensions-rs): add-on point `connection-actions`, buttons in the header of the connection shown, for the connection and the database of the tab. Agents 1.4.0 puts "Ask the agent" there.

## [3.0.0-beta.10] - 2027-01-01

### Added
- Extensions get `Ctx::mcp_bridge()` (process call `mcp.bridge`): the URL of Kelbo's MCP server and the stdio bridge `kelbo mcp` (command, arguments, environment of the instance), the same data the MCP panel shows, without the token. The `agents` extension uses it to start an agent with Kelbo's MCP server configured.
- New installable extension **Agents 1.0.0** (`agents`): the coding agents moved out of the terminal, with the instructions of the section that opens them and Kelbo's MCP server configured for Claude Code, Codex, Gemini CLI or any other CLI. **Terminal 4.0.0** has no agents any more (they are not carried over) and offers other extensions sessions started from an argument list (`openSession`) and shown in their pages (`attachSession`).

## [3.0.0-beta.9] - 2026-12-31

### Added
- **Git 1.3.0** (built-in, `builtins-web` branch of extensions-rs) is a host for add-ons, with the point `commit-message`: an add-on proposes the start of the commit message for the current branch. Jira 1.1.0 puts the key of the branch's issue there.

### Fixed
- **Extensions running as a process** (installed ones in Rust): the last line of a stream (for example the exit code of `ng update` in Angular CLI, or of a script) was sometimes lost on a busy machine, because the end of the stream could overtake it on the channel with the extension. A request on the channel now waits for the notifications received before it (`kelbo-ext`).

## [3.0.0-beta.8] - 2026-12-31

### Fixed
- The eye of the master password field (show what was typed) is a button next to the field instead of inside it: the icon a password manager extension (1Password, Bitwarden, LastPass…) puts at the right end of password fields covered it and took the click.

## [3.0.0-beta.7] - 2026-12-31

### Changed
- **More extensions on the WebSocket**: the built-in Git 1.2.0, HTTP client 1.7.0, Mock server 1.2.0, DB client 1.4.0, Tunnels 1.1.0 and Dashboard 1.1.0 (`builtins-web` branch of extensions-rs). Dashboard widgets already used the transport of the extension that provides them.
- **The server's events on the WebSocket**: the page no longer opens `GET /api/core/events` (still there for the fallback and for Kelbo 2's clients), so it holds one connection to Kelbo. After a reconnection, or when a page falls behind, the listeners re-read (`resync`) in both cases; before, a page that fell behind on the EventSource missed the events without re-reading.
- **Update check done by the server, when the machine is not busy**: a minute after start and then every 30 minutes (instead of 15 s and once a day), only with the CPU under 50% (load average per core on macOS and Linux, busy time over 2 s on Windows); while it stays busy it tries again every 5 minutes, and after 2 hours it checks anyway. The `core:updates` event carries the state (installed extensions and Kelbo itself): the badge of the Extensions button updates without requests.

## [3.0.0-beta.6] - 2026-12-31

### Changed
- **NPM on the WebSocket** (built-in NPM 1.4.0): its requests and the output of the scripts travel on the page's WebSocket, also when another extension uses NPM (`ctx.apiFor('npm')`: Monitor, the database add-ons). The built-in extensions come from the `builtins-web` branch of extensions-rs (`EXTENSIONS_SOURCE`), which starts from the commit used until now.
- `ctx.apiFor(code)` uses the WebSocket when the extension `code` declares it.

### Fixed
- **NPM**: a script that ended before its start was recorded (a very short one, on a busy machine) stayed "running" for ever, with no exit code, and the pages got one `processes` event instead of two: its exit was overwritten by the start.

## [3.0.0-beta.5] - 2026-12-31

### Added
- **One WebSocket for the page** (`GET /api/core/ws`): the extensions that declare `"transport": { "ws": true }` in the manifest send their requests (`ctx.api.get/post/put/del`) and open their streams (`ctx.api.events`) on it, as messages that name the extension; the core routes them to the same routes as HTTP. About three times faster than a request each (0.6 ms instead of 1.9 ms in a row, 18 ms instead of 69 ms for 100 at once), and no limit of the browser's connections. HTTP and the mux stay, for the other extensions and as a fallback when the WebSocket cannot be opened. First to use it: Editor, Terminal and Script (their next versions).

## [3.0.0-beta.4] - 2026-12-29

### Fixed

- The streams of the extensions (`ctx.api.events`: terminal sessions, npm output, editor watch and LSP…) share one connection of the page (`GET /api/core/mux`; the core opens each stream inside and forwards its events). Each `EventSource` held a browser connection while open, and every terminal session open in the editor and in the Terminal section held two: with a few of them the other requests of the page (input, file commands, icons) waited in the queue, even after a reload.

## [3.0.0-beta.3] - 2026-12-29

### Fixed

- Installed extensions: the SSE lines can arrive as notifications, without waiting for an answer (`sseNotify` in the greeting, used by the extensions built with the new runtime). Before, every line was a call that waited for the core: the terminal, which sends every piece of output to every connected page while it holds the session, kept the session busy with an agent that redraws the screen, and the input and the opening of the streams waited seconds.

## [3.0.0-beta.2] - 2026-12-28

### Fixed

- Icons: the symbols used are copied once into the page and the icons point to them, so WebKit (the macOS window) no longer loses the icons of the parts redrawn often, such as the buttons of the editor's status bar, until the page is reloaded.

## [3.0.0-beta.1] - 2026-12-28

### Fixed

- Updates: pre-release versions are compared as SemVer, number by number, so 3.0.0-alpha.10 is no longer older than 3.0.0-alpha.9 and the update is offered. This version is called beta.1 so that the versions already installed, which still compare the text, see it as newer.

## [3.0.0-alpha.10] - 2026-12-27

Back to the web window of 3.0.0-alpha.7: the native shell of alpha.8 and alpha.9 is withdrawn, because it did not keep all the features of the extensions. The code is the one of alpha.7, with the built-in extensions in their web version; the installable extensions are back to their web interface in new versions.

## [3.0.0-alpha.9] - 2026-12-27

The eyedropper over the whole screen (used by Color Picker 3.0.1), and small fixes to the native sections.

- Native sections: the `{ "eyedropper": "<state key>" }` action, an eyedropper over the whole screen. The window is minimized, the screen is photographed (`xcap` on macOS, which asks for the Screen Recording permission, and on Windows; X11 on Linux), and a full-screen window shows it with an 8× magnifier and the color under the pointer; a click puts `#rrggbb` in the state key, Esc or a right click cancels and the window comes back. When the screen cannot be read a message says why (on macOS, with the permission to give).

### Fixed
- Native sections: a `select` of `fields` not touched yet shows its `default` (or the empty choice) instead of nothing, as in the Angular CLI's generate form.
- Native sections: the table columns of buttons (a button, or a row of buttons only) are aligned to the right, header included; a column's `align` (`start`, `center`, `end`) sets it by hand.
- Native sections: an `icon` is centered vertically next to the text of its row or table cell, and an `item`'s subtitle wraps instead of being cut (a long path in a sidebar).
- Native shell: the "copied" message of the `copy` action showed its key, `core.copied`, which was missing from the core's catalogs.

## [3.0.0-alpha.8] - 2026-12-26

Every section of the built-in and installable extensions is native, except the database diagram and Swagger, which stay web; the database, editor and terminal workspaces are web blocks inside native sections.

- The window is the native shell: `kelbo-shell` is in the release next to `kelbo` (built on every system, also in CI), installed and updated with it, and `kelbo` (and `kelbo open`) start it in place of the web window, tied to Kelbo through its standard input (it closes when Kelbo stops). When it is missing, does not open or exits with an error, or with `KELBO_WINDOW=web`, the web window opens as before; the native shell does not remember the window's position and size yet.
- Native sections: `web` blocks work. Each is a child webview of the window, placed over the rectangle the native layout gives it (the section reports it every 100 ms while the block is shown; a block hidden by `visible`, another tab or another section stops reporting and its webview is hidden, then shown again as it was). The page is the extension's file named by `src` (`/ext/<code>/<src>?lang=…&<params>`), with `params` worked out from the section's state. Before its own scripts the page finds the theme's variables (`--bg`, `--surface`, `--text`, `--terminal-bg`, `--ansi-*`…) and `window.kelbo`: `params`, `reply(ui)` (handled as the `ui` of a route's answer: message, state, dialogs, sources to reload, question) and `openSection(code)`; changed `params` arrive as a `kelbo-params` event without reloading the page, and the section's `{ "web": { "id", "message" } }` action as a `kelbo-message` event. While a dialog or a question of the section is open, its web blocks are hidden (a native overlay cannot be drawn over a child window); a toast can still end up under a block.
- Native sections: an `item` draws its `trailing` components (buttons, a text) at the end of the row, over the row's click; a section root with `"padding": "none"` reaches the edges of the section.
- Native sections: a `web` block whose `src` is a `.js` module is mounted by Kelbo's web shell alone, full size, with the extensions' frontend `ctx` (`/?embed=1&block=<code>/<src>`); its `.html` and `.css` with the same name are used when `frontend.web` lists them. The module's `focus(params, ctx)` receives the block's params and `message(detail, ctx)` the section's `web` actions. Actions sent before the module is mounted are delivered right after it; `ctx.open(code, params)` in a module opens that section of the window.
- Native sections: a described section opened by another with parameters (`ctx.open(code, params)` from a web section or a block, `kelbo.openSection(code, params)`) receives them in its state as `open`, which a block can pass on in its `params` (the editor opens the file at the line asked).
- `frontend.web` takes folders too, with `/` at the end (`"vendor/xterm/"`): every file under one is served to the page of a web block (`/ext/<code>/vendor/xterm/xterm.js`), the rest of the extension's folder still is not.
- Native sections: the `{ "core": "vault" }` action asks for the master password (to create or unlock it) and, once unlocked, reloads every native section; a table without any column `header` has no header row, and `fit: true` makes it as tall as its rows (several tables one under another, like Scripts' folders).
- Native sections: `swatch` (a color sample from the data, with a text inside, selectable and clickable) and `slider` (a number of the state, with a plain, hue or two-color track), for the color picker.
- Native sections: a `card` can take its `color` from the data (`#rrggbb` or a tone: tinted border and background, Notes' sticky notes); `each` with `direction: "wrap"` really wraps (Slint's `FlexboxLayout`), aligned to the left, the items of a line as tall as the tallest, instead of a single row that overflowed; a `progress` in a row takes the free width and is centered vertically with the text beside it.
- Native sections: `fields` has a `checkbox` type (`true`/`false` once touched, the field's `default` shown until then), for forms decided by data with yes/no options (Angular CLI's generators).
- Built-in extensions from extensions-rs at `c814d2c`: every section native (dashboard, env, tunnels, npm, git, mock-server, http-client), db-client with a native sidebar and its workspace in a web block.

### Fixed
- Native shell: a `{` in a text of the catalog (a placeholder like `{"a": 1}`) no longer breaks the generated interface: it was written as `\{`, which in Slint opens an expression.

## [3.0.0-alpha.7] - 2026-12-26

The window remembers its geometry, and two fixes from the first test on a real Mac.

- The window remembers its position and size, and whether it was maximized: saved in `~/.kelbo3/window-state` when it closes (also when Kelbo stops), used when it opens; a position that is no longer on a connected screen (a monitor unplugged) is left to the system, and a missing or broken file means the default size. On Linux `kelbo` passes the file to `kelbo-window` as its second argument.
- An extension installed from Kelbo 2's official repository (kelbo-extensions, copied from `~/.kelbo` or installed before 3.0.0-alpha.6) looks for updates in Kelbo 3's, in `installable/<code>` of extensions-rs, which has every extension of Kelbo 2: the editor at 2.17.0 is offered 3.0.0 (before, it kept looking at Kelbo 2's tags, found nothing newer and the catalog offered neither install nor update). Also for `kelbo ext update` and the check from the command line.
- macOS window: `alert`, `confirm` and `prompt` of the page show a dialog again. WKWebView shows them only when the program handles them, and wry does not: `confirm()` answered "no" at once, so Remove, Restore and every confirmation of the extensions did nothing. The buttons use the page's language (`core.action.confirm`, `core.action.cancel`, `core.action.close`), sent by the page to the window when the language is set.
- Built-in extensions from extensions-rs at `0a1dbe7` (no change to them since 3.0.0-alpha.5).

## [3.0.0-alpha.6] - 2026-12-25

Kelbo 3 gets a folder and an extension catalog of its own, separate from Kelbo 2's.

- Kelbo 3's folder is `~/.kelbo3` (`KELBO_HOME` for another), no longer Kelbo 2's `~/.kelbo`: `config.json`, the installed extensions with their lock file and backups, the extensions' data, the MCP token, `node-host`, logs. At the first start, when `~/.kelbo3` has no `config.json` yet, Kelbo 3 copies `~/.kelbo` (or `~/.devdock`) there without the installed extensions, their lock file, backups, `app`, `logs` and `node-host` (the copy goes through a temporary folder and is checked; `~/.kelbo3/.from-kelbo2` records where it came from), then Kelbo 2's `~/kelbo/config.json` as before if there is still no `config.json`. `~/.kelbo` is never changed, and Kelbo 3 no longer moves `~/.devdock` to `~/.kelbo` (that is Kelbo 2's own migration). Kelbo 2 and Kelbo 3 no longer share installed extensions: an extension for Kelbo 3 only no longer replaces the version Kelbo 2 uses. The installed extensions have to be installed again in Kelbo 3, from its catalog (docs/MIGRATION.md).
- The official catalog is Kelbo 3's own: `index.json` of [extensions-rs](https://github.com/kelbodev/extensions-rs) (`installable/`), with every extension for Kelbo 3, the ones rewritten in Rust and those still in JavaScript. kelbo-extensions stays Kelbo 2's catalog and is no longer read: in a saved list of catalogs (a `config.json` copied from Kelbo 2) its address, and that of the catalog before the move to Kelbo, become Kelbo 3's, once.
- The install scripts put Kelbo in `~/.kelbo3/app` (an existing install in `~/.kelbo/app` keeps updating itself where it is).
- Built-in extensions from extensions-rs at `0a1dbe7` (no change to them since 3.0.0-alpha.5).

## [3.0.0-alpha.5] - 2026-12-25

Third pre-release published after 3.0.0-alpha.2 (3.0.0-alpha.3 and 3.0.0-alpha.4 were tagged but never released, so their changes are here): the window on Linux, the built-in extensions compiled into the executable, and installed extensions written in Rust, so Node.js is needed only for the installed extensions still written in JavaScript.

### Installed extensions in Rust

- Installed extensions written in Rust: an extension whose manifest says `"backend": { "executable": "<name>" }` brings its own executable in `bin/` (built with `kelbo-ext-process` of extensions-rs) and Kelbo runs it as a process of its own, one per extension (`src/process.rs`): routes, errors from its catalog, streams, downloads, MCP tools, `config.json` sections, services, providers, events and vault hooks go over a JSON-RPC connection on `127.0.0.1`, with a secret per start. Stopped when the extension is disabled or Kelbo stops, restarted after a crash (its routes answer `502` meanwhile). See docs/ARCHITECTURE.md. An SSE stream of such an extension stays open after its handler returns, as `ctx.sse(res)` in Kelbo 2, until the extension ends it, the client leaves or the process exits.
- Installing an extension written in Rust downloads its executable for this system from the release of the extension's tag (`<name>-<target>[.exe]`) and checks it against the release's `SHA256SUMS` (new install step "Executable for this system", errors `ext_binary_unavailable` and `ext_binary_failed`); a folder that already has it keeps its own.
- `"kelbo3"` in a manifest: the range of Kelbo 3 versions an extension needs, checked instead of `kelbo` (which stays the range of the Kelbo 2 contract), so a version for Kelbo 3 only (`"kelbo": ">=3"`) is never picked by Kelbo 2.
- Providers served by an installed extension written in Rust (M7.5): its executable answers `ext.providerCall|Invoke|Handle|Start|Stop` (the `served_*` methods of `kelbo-ext`), the core lists those providers with `native: false` and routes `provider_call`, `provider_invoke`, `provider_handle`, `provider_start` and `provider_stop` to it instead of `node-host`, so `tunnels` and `db-client` use them as they use the JavaScript ones (tunnel transports, database engines). Each start gets a handle of its own in the core; the events come back with `provided.event`, and an exit is reported for each process still running when the executable stops or crashes.
- Project traits with `"detect": true` of an extension written in Rust (compiled in or installed) are confirmed by its `Extension::detect_trait` (`ext.detectTrait` for an executable), as `detectTrait(id, dir)` of a JavaScript backend; before, only `node-host` was asked, so such a trait was never found.
- The executable of an installed extension gets Kelbo's process id in `KELBO_PID` (what `process.pid` is for a JavaScript extension, used by `ports` to recognise Kelbo itself).
- An error of a provider served by an extension written in Rust keeps the message from that extension's catalog for every status from 400 to 599, as node-host does for the JavaScript ones; before, only 4xx did, so a `502` or `503` of `kubectl` (`context_unknown`, `kubectl_missing`) reached `tunnels` with a name looked up in the wrong catalog.
- A provider's `Error` (such as a `ctx.error(...)` given back as a value, e.g. the `unavailable` reason of a language server) reaches an extension written in Rust with its message, in `$error`: the message of an `Error` is not an enumerable property, so it was lost on the way.
- Calls to the providers and services of extensions written in Rust no longer copy the extension's error catalog each time (it is shared): a query of an installed database engine went from about 6.5 ms to 2.3 ms.

### Built-in extensions compiled in (was 3.0.0-alpha.4)

- Built-in extensions written in Rust are compiled into the executable (`src/native.rs`, crates from [extensions-rs](https://github.com/kelbodev/extensions-rs) at the commit in `EXTENSIONS_SOURCE`): their routes and MCP tools are answered in-process, without `node-host`. Their manifest says `"backend": { "native": true }`; only a built-in extension can use the compiled code.
- `env` is the first: rewritten in Rust with the same API, answers and errors as before, so Node.js is no longer needed for it.
- `tunnels` in Rust too: `ssh`/`autossh` processes, reconnection, groups and servers, logs and events as before. `db-client` and `npm`, still in JavaScript, use its services as before (`ctx.require('tunnels')`), and the transports of JavaScript extensions (e.g. Kubernetes port-forward) keep working: `node-host` runs them for the Rust code (`provider.*`, `service.*` in docs/NODE-HOST.md).
- `dashboard` in Rust too, with the same layouts, errors and project links.
- `mock-server` in Rust too: the mock servers are Kelbo's own HTTP listeners (no Node.js), with the same routes, call log, events stream, MCP tools and answers, byte for byte, as the JavaScript ones.
- `npm` in Rust too: scripts as tracked processes in their own process group, logs and their stream, ports, linked tunnels (started through `tunnels`, Rust to Rust), with the same answers as before; `ports` and `pm2` keep using its services.
- `git` in Rust too: status, diffs, commits, branches, merges and conflicts, actions with their output stream, push profiles and the repository watch, with the same answers as before; `db-client` keeps using its `repos` service.
- `http-client` in Rust too: sections, environments, users and their tokens (login, OAuth with the local redirect listener), sending requests, Express route discovery, with the same answers as before; secrets stay in the vault, cleared on lock and removed on reset as before.
- For the extensions in Rust: the extension folder (`ctx.dir`), the vault (state, encrypt, decrypt) and the vault lock and reset hooks (as `vault.register({ lock, reset })`).
- For the extensions in Rust: errors with extra fields in the answer (as `ctx.error(status, name, params, extra)`, e.g. the files of `git.dirty`).
- For the extensions in Rust: request headers, SSE event ids and closing the stream, `ctx.dataDir()`, and calls to the services of another Rust extension.
- `db-client` and `db-mysql` in Rust too: connections, queries, data, confirmations, exports, migrations and the MCP tools with the same answers as before; the MySQL engine speaks the MySQL protocol itself, so `mysql2` is no longer bundled (`GET /api/ext/db-client/info` says `"driver": "kelbo-mysql"`). The engines of installed extensions (PostgreSQL, SQL Server, SQLite, Oracle) are still JavaScript and keep working: `db-client` calls them in `node-host` (`provider.invoke`, `provider.next`, `provider.drop` in docs/NODE-HOST.md). With this, Node.js is needed only for installed extensions.
- For the extensions in Rust: providers written in Rust (`Ctx::provider_object`, listed before the JavaScript ones), objects of JavaScript providers used from Rust, routes whose body is written in pieces (`"download": true`, with backpressure), answers chosen by the handler (`Error::reply`, e.g. a 428 with its token), and JavaScript services next to the Rust ones (`backend.jsServices`).
- Routes with `"download": true`: an error after the headers breaks off the response (as `res.destroy()` in Express), so a truncated file is not taken for a complete one.
- `npm` (from extensions-rs): when a script ends within 100 ms of its start, pages get a separate event for the end too (both were merged into one).

### Window on Linux, `kelbo open`, built-in extensions from extensions-rs (was 3.0.0-alpha.3)

- Linux: the window is the separate executable `kelbo-window`, next to `kelbo` in the archive. `kelbo` is no longer linked to WebKitGTK: without it (WSL without WSLg, servers) it starts as the server and says so, instead of not starting at all. Updating from 3.0.0-alpha.2 does not bring `kelbo-window` (that version's updater swaps only the files it knows): run `install.sh` again for the window.
- `kelbo open [--port N]`: only the window, on a Kelbo already running, never a server; from Windows it opens Kelbo running inside WSL. WSL setups in [docs/MIGRATION.md](docs/MIGRATION.md).
- The built-in extensions come from [extensions-rs](https://github.com/kelbodev/extensions-rs) (commit in `EXTENSIONS_SOURCE`), where they were moved from Kelbo 2.59.0 unchanged; the release archives carry the same files as before.
- `db-mysql` (from extensions-rs): MySQL 8 users with `caching_sha2_password` connect without TLS again. 3.0.0-alpha.2 bundled mysql2 3.27, which no longer asks the server for its RSA key by default, so the login failed until the server had the password cached; Kelbo 2, with mysql2 3.24, did not have the problem.

## [3.0.0-alpha.2] - 2026-12-24

Second pre-release, to try the self-update from 3.0.0-alpha.1.

- Licence: Apache-2.0, as Kelbo 2 (`LICENSE`, also in the release archives); `Cargo.toml` said MIT.
- Closing the window stops Kelbo and everything it started, as decided for 3.0 (no tray icon); as a service the server stays up.
- At the first start, with no `~/.kelbo/config.json` and no `KELBO_CONFIG`, Kelbo 3 copies Kelbo 2's `config.json` from `~/kelbo` (or `~/devdock`), so projects, tunnels, database connections and the master password are there; Kelbo 2's file is not touched.
- `install.sh` gives the command that adds `~/.local/bin` to the `PATH` for fish and zsh.
- [docs/MIGRATION.md](docs/MIGRATION.md): from Kelbo 2 to Kelbo 3.
- No release build for Intel Macs any more (`x86_64-apple-darwin`): `install.sh` says so and points to building from source.

## [3.0.0-alpha.1] - 2026-12-24

First pre-release, to try the release workflow, the install scripts and the self-update. Kelbo 2 is still the version to use.

- One executable with its own window (`--headless` for the server only), the frontend and `node-host` embedded.
- Same HTTP API, `config.json`, vault and `~/.kelbo` as Kelbo 2 (the contract of Kelbo 2.59.0); JavaScript extensions run through `node-host` and need Node.js.
- MCP server and `kelbo mcp` stdio bridge; extensions installed, updated and removed from the panel or with `kelbo ext`.
- Self-update from the GitHub releases (checked against `SHA256SUMS`, previous version kept), `kelbo service install` to start at login without PM2, restart from the interface.
- `install.sh` (Linux, macOS) and `install.ps1` (Windows).
- `kelbo service install` also passes the terminal's `PATH`, `SHELL` and `LANG` to the service on Linux and macOS: systemd and launchd start with a minimal `PATH`, so Node.js from Homebrew or nvm and the user's shell (fish, zsh) were not found.
