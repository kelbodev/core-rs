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
- [x] **M1b.3** Window size and position remembered: `~/.kelbo3/window-state` (position, size, maximized), written when the window closes and read when it opens; a position no longer on a connected screen is left to the system (closing the window stops Kelbo, no tray icon: decided for 3.0)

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
- [x] **M3.5** The whole Kelbo 2 suite passes against the Rust core, and the suite of Kelbo 3's installable extensions does too. Kelbo 2's suite, extensions included, runs in CI (`scripts/kelbo2-tests.sh`): what Kelbo 3 does differently on purpose is skipped there with the reason (`tests/kelbo2/preload.js`: updating Kelbo itself, Kelbo 2 its git checkout and Kelbo 3 its release; the bridge command, `kelbo mcp`; the official catalog, Kelbo 3's own since 3.0.0-alpha.6) and tested in `tests/kelbo2/kelbo3.test.js`. The installable extensions are tested in `installable/` of extensions-rs against a core built from that checkout (316 tests, 8 skipped need Docker or downloads); kelbo-extensions is Kelbo 2's and is tested against Kelbo 2. `tests/events.test.js` sometimes misses NPM's second `npm:processes` against Kelbo 2 too

## M4 — MCP, extensions admin, updates

- [x] **M4.1** MCP server (`/mcp`, token, tools of all extensions), the stdio bridge: `/mcp` answers as Kelbo 2's (the SDK's Streamable HTTP transport without sessions, JSON answers), same token file; the bridge is `kelbo mcp`, so `GET /api/core/mcp` proposes the executable instead of `node bin/kelbo-mcp.js` (the one expected difference in Kelbo 2's `mcp-bridge` test)
- [x] **M4.2** Catalog, install, update, restore and remove of extensions: the same files as Kelbo 2 (`~/.kelbo/extensions.lock.json`, `extensions/`, `backups/`), git without prompts and with `ext::` off, catalogs over HTTPS with the system's certificates, a check at start and once a day; `kelbo ext list|install|update|remove|check` through the API when Kelbo runs, on the files otherwise. Versions are checked against the extension contract (Kelbo 2's version in `KELBO2_SOURCE`), which is also the `coreVersion` the panel shows
- [x] **M4.3** Self-update from GitHub releases, `kelbo service install` (no PM2), restart from the interface: the `/api/core/update*` routes of Kelbo 2 (check, release notes, what stops, update and rollback in streaming, restart) over the releases of `kelbodev/core-rs` instead of a git checkout: the archive for the running target, checked against `SHA256SUMS`, replaces the files of the release with the previous ones kept in `.previous`; `GET /api/core/update` describes the installation (`install`) instead of the checkout, and the panel's row of Kelbo was adapted. Restart: under `kelbo service` (systemd user unit, LaunchAgent) Kelbo exits and the service starts it again, otherwise it starts itself again and the new process waits for the port. Also `~/.devdock` moved to `~/.kelbo` at start as Kelbo 2 does. Kelbo 2's `self-update` tests stay an expected difference

## M5 — Release 3.0.0

- [x] **M5.1** Executables for Linux, macOS, Windows in the release, install scripts updated: `.github/workflows/release.yml` (four targets: Linux x86_64 and aarch64, macOS on Apple Silicon, Windows x86_64; built-in extensions bundled, `SHA256SUMS`, notes from `CHANGELOG.md`), `install.sh` (POSIX `sh`) and `install.ps1`. First published with `v3.0.0-alpha.1` (installed on macOS with `install.sh`); the build for Intel Macs was dropped afterwards
- [ ] **M5.2** README, CHANGELOG, migration notes (none needed for data: what changes is how Kelbo is installed and started). Done: [docs/MIGRATION.md](docs/MIGRATION.md), `CHANGELOG.md`, README status; Kelbo 2's folder `~/.kelbo` copied to `~/.kelbo3` at the first start, without the installed extensions, and Kelbo 2's `~/kelbo/config.json` when there is none (3.0.0-alpha.6). Open: closed when 3.0.0 is released
- [x] **M5.3** Built-in extensions moved to [extensions-rs](https://github.com/kelbodev/extensions-rs): the nine of Kelbo 2.59.0 as they are, with their tests running against Kelbo 3 (`testkit.js`) and in CI against the latest release; the release workflow bundles the commit in `EXTENSIONS_SOURCE` instead of Kelbo 2's `extensions/`
- [x] **M5.4** Linux without WebKitGTK: the window is the separate executable `kelbo-window`, so `kelbo` starts as the server where WebKitGTK is missing (WSL without WSLg, servers, CI); `kelbo open` opens only the window on a Kelbo already running (Windows on Kelbo in WSL); WSL in [docs/MIGRATION.md](docs/MIGRATION.md)

## M6 — Built-in extensions in Rust

Each built-in extension rewritten in Rust in `extensions-rs` and compiled into the core, with the same HTTP API, `config.json` sections, translations and MCP tools (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#rust-extensions)).

- [x] **M6.1** The contract for extensions in Rust (`kelbo-ext` in `extensions-rs/api`, `src/native.rs`: start, routes in-process, errors from the extension's catalog, MCP tools) and the first one, `env`: same answers as the JavaScript version (compared byte for byte with Kelbo 2), its tests unchanged
- [x] **M6.2** `tunnels` (processes `ssh`/`autossh`, config sections, `running()`, services for JavaScript extensions, transports of JavaScript extensions): the contract grows with what it needs, answers compared byte for byte with Kelbo 2
- [x] **M6.3** `npm`, `git`, `mock-server`, `http-client`, `dashboard`
- [x] **M6.4** `db-client` and `db-mysql` (the last ones that need npm packages); then Node.js is needed only for installed extensions

## M7 — Installed extensions in Rust

The extensions of kelbo-extensions rewritten in Rust stay installable and removable: each one is a small executable of its own, built for every target by the CI of extensions-rs (`installable/`, Kelbo 3's own catalog, separate from kelbo-extensions, which stays Kelbo 2's) and downloaded with the extension. The same crate code as a built-in extension (`kelbo-ext`), run in its own process instead of compiled in (see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#installed-extensions-in-rust)). Node.js keeps running the JavaScript ones.

- [x] **M7.1** The process contract: `kelbo-ext-process` in extensions-rs (`run(create)`: the `Ctx` of the extension over JSON-RPC to the core, the core's calls to `Extension` served), `src/process.rs` in the core (the executable started, stopped and restarted after a crash; routes, streams, downloads, MCP tools, sections, services, providers, events, vault hooks through the same code as the compiled-in ones). Manifest: `"backend": { "executable": "<name>", "routes": [...] }`, the executable in `bin/` of the extension folder. Tested with an example extension built in CI
- [x] **M7.2** Install and update: the executable for the running target downloaded from the release of the extension's tag (`<code>@<version>`, asset `<name>-<target>[.exe]`, checked against the release's `SHA256SUMS`), kept on update and restore as the rest of the folder; versions for Kelbo 3 only say `"kelbo": ">=3"` and `"kelbo3": "<range>"` (checked against the version of Kelbo 3: done with M7.1), so Kelbo 2 keeps the last JavaScript version; `kelbo ext` installs through the same code
- [x] **M7.3** Installable extensions of Kelbo 3 in `installable/` of extensions-rs (moved from kelbo-extensions, 3.0.0-alpha.6, with the ones still in JavaScript): Cargo workspace, CI building the executables for the four targets, releases with the assets, tests against Kelbo 3. The first tags (`<code>@2.0.0`, `editor@3.0.0`) built their releases: the sixteen extensions in Rust have the executables for the four targets and `SHA256SUMS`
- [x] **M7.4** By the user's priority, one at a time: `toolbox`, `notes`, `terminal` (`portable-pty` in place of `node-pty`), `color-picker`, `editor` (with its language-server manager; the `lsp-*` providers stay JavaScript, called through `node-host`, since the language servers are Node.js programs anyway)
- [x] **M7.5** Providers served by an executable (calls over RPC, as for the JavaScript ones), needed by the tunnel transports and the database engines: `served_*` in `Extension`, listed with `native: false`, `provider_*` routed to the executable. Tested with the example extension
- [x] **M7.6** The rest: `ports`, `pm2`, `monitor`, `script`, `db-diagram`, `angular-cli`, `kubectl`, `mongo-client`, then the database engines (`db-sqlite` with `rusqlite`, `db-postgres`, `db-mssql`; `db-oracle` stays JavaScript: the Rust driver needs the Oracle Instant Client). `docker` stays JavaScript too: its compose editor relies on the npm `yaml` library (edits that keep comments and layout, error messages with line and column), which no Rust crate reproduces. All done: `mongo-client` on the official MongoDB driver, `db-postgres` and `db-mssql` with their own clients of the PostgreSQL and TDS protocols, each compared request by request with the JavaScript version. Not ported: `calculator`, `swagger`, the themes (no backend) and the `lsp-*` providers

## M8 — File browser in the core, backup of the configuration

Decided with the user (3.0.0-beta.10).

- [ ] **M8.1** File browser in the core, moved from the `documents` extension (its `fsys.rs` navigator and page dialog):
  - API `GET /api/core/fs/browse?path=&files=&ext=`: folders, files when asked (filtered by extension), the system's roots (`/`, the drives on Windows, the Windows drives under WSL, as `documents` does today).
  - No ready-made shortcuts (OneDrive, NAS, Desktop…): the user browses to the folder. The last folder opened is remembered.
  - Frontend `ctx.ui.pickPath({ mode: 'folder' | 'file' | 'files', start, ext, title })` → the chosen path or paths, for the core and every extension; contract in Kelbo's `docs/EXTENSIONS.md`.
  - Used by: the folder of a project (instead of the text field only), `documents` (a minor version without its own navigator, requiring the Kelbo version that has it), the backup destinations.
- [ ] **M8.2** Backup:
  - Destinations: one or more folders chosen with the file browser (a OneDrive folder, a NAS share…). Each backup goes in `<folder>/Kelbo/<computer name>/`, so several computers can share a destination.
  - Content: a zip with `config.json` and the data folders of the extensions (each extension can be left out).
  - Always encrypted with the master password (the vault's key), never in clear. With the vault locked when a backup is due, an icon in the header asks to unlock it; the backup is made as soon as it is unlocked.
  - When: a minute after the last change of the configuration (one backup for a burst of saves), once a day anyway, and by hand from the settings.
  - Written to a temporary file and renamed, so a synced folder never uploads half a file. A destination that cannot be reached (NAS off, disk unplugged) gives a notification and is tried again at the next backup; the others get it anyway.
  - Kept: the last 20 and one a day for 30 days (settings). The cleanup touches only Kelbo's backups in its own subfolder.
  - Restore from the settings: the backups of every destination, those of other computers too (a new computer). It asks for the master password of that backup, shows the differences section by section and restores the sections ticked, as the import does. A backup of the current state is made first. Projects whose folder is not found on this computer must be located again with the file browser before the restore completes.

## M9 — Debugger, tests, CI in the projects

Decided with the user (3.0.0-beta.10); installable extensions in extensions-rs.

- [ ] **M9.1** Debugger (`debug`), following the language servers' pattern: the extension runs debug adapters (Debug Adapter Protocol) and bridges their messages to the page over the WebSocket; adapters as providers, like `lsp-*`:
  - `debug-node` (VS Code's js-debug): Node and TypeScript with source maps; later Chrome, so Angular in the browser.
  - `debug-php` (the Xdebug adapter of vscode-php-debug): listens on 9003, with path mappings (`/var/www` → the project's folder) for Docker and remote servers; for a remote server, `tunnels` can open the reverse tunnel of 9003 with the connection.
  - Add-on of the editor: breakpoints in the gutter (kept per project), the current line, values on hover; a Debug pane with variables, watch, call stack, breakpoints and console; continue, step over/into/out, restart, stop.
  - Start: "Debug" next to an npm script (the script with the inspector, then attach), attach to a running process, "Listen for Xdebug"; `.vscode/launch.json` read when the project has one.
  - "Ask the agent" with the stack and the variables in the context.
  - Steps: protocol, Node and breakpoints; PHP with Xdebug; Chrome/Angular; watch, conditional breakpoints and logpoints. The adapters' versions and options are checked when this is built.
- [ ] **M9.2** Tests of a project: a section (or editor add-on) that finds jest/vitest/karma and phpunit, runs them, lists the failures with ▶ on the line in the editor, and "fix with the agent".
- [ ] **M9.3** CI and pull requests in the Git section: the pipelines of the current branch and the open pull requests, with the log of a failed job that can be passed to the agent. GitHub (Actions API) and GitLab (REST API `projects/:id/pipelines`, `…/jobs`, `jobs/:id/trace`, with a token with `read_api`).

## After 3.0.0: native interface

Decided after 3.0.0-alpha.6: the whole interface becomes native, the extensions' sections included, and the web stays only where it is needed. See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#native-interface-direction).

- The shell as native widgets one at a time (header, project sidebar, settings and vault dialogs, extensions panel).
- A described interface for the extensions: an extension declares its section as a tree of native components (lists, tables, forms, buttons, tabs, splits, toolbars, status texts) bound to its routes and events, and Kelbo draws it with native widgets. Only the parts that need a web engine are declared as web blocks inside that tree (the terminal's xterm, the editor's CodeMirror, diagrams), each a webview of its own in the native layout. So the terminal has native tabs, toolbar and settings around a web terminal.
- A new contract next to the current one, not in its place: an extension that keeps a web section works as today (Kelbo 2's contract stays the same), the built-in and installable extensions move one at a time.
- Open points before starting: the toolkit (native widgets and several webviews in one window on the three systems), the set of components and how they bind to data and actions, themes and the `it`/`en` catalogs shared by native and web parts, keyboard and focus across native and web parts.

## Proposed core changes (not planned)

### One WebSocket for the page

First step done in 3.0.0-beta.5 (`/api/core/ws`, docs/ARCHITECTURE.md "The page's connections"): requests and streams of the extensions that declare `"transport": { "ws": true }` (editor, terminal, script, color picker; NPM since 3.0.0-beta.6; Git, HTTP client, Mock server, DB client, Tunnels and Dashboard since 3.0.0-beta.7), and the server's events since 3.0.0-beta.7; HTTP and the mux for the others and as a fallback. Not planned: Docker, Kubectl, PM2 and the extensions used rarely, until needed.

## Proposed extensions (not planned)

### jira — Jira Cloud for the projects

Done in `jira` 1.0.0 (extensions-rs); the issue key as prefix of commit messages in `jira` 1.1.0, an add-on of the built-in Git (point `commit-message`, `git` 1.3.0, 3.0.0-beta.9).

Only Atlassian's cloud (`*.atlassian.net`, email + API token in the vault). Kelbo 3 only: whether Kelbo 2 is still developed is decided after Kelbo 3 has been tried.

- Issues assigned to me in the project's Jira project (`assignee = currentUser() AND statusCategory != Done`), and the unassigned ones (`assignee is EMPTY`) with "assign to me".
- Start work on an issue: proposes the branch `features/<KEY>-<short-title>` (pattern per project), creates it with git, assigns the issue and applies the "start" transition.
- When the branch is merged into `main` (seen after a fetch: branch in `--merged main` or deleted on the remote), proposes the "done" transition chosen in the project (Jira moves an issue only through its workflow's transitions).
- The issue of the current branch (key, title, status) in the project, its description and comments without opening the browser.
- The issue key as prefix of commit messages; a comment on the issue with the branch or pull request link.
- Work time logged by hand as a worklog (no timer).
- MCP tool `jira_issue(key)`, so an agent in the terminal reads the issue's description and acceptance criteria.
- Project settings: site, Jira project key or a custom JQL, branch pattern, "start" and "done" transitions.

### documents — the documents of a project

Done in `documents` 1.0.0 (extensions-rs). The periodic scan runs every 30 minutes; on Windows files are opened with `explorer`.

Decided with the user; Kelbo 3 only, an installable extension in Rust (`documents`, "Documenti").

- A tree of virtual folders per project, plus a "General" space as in Notes. Folders are created, renamed, moved and removed by dragging; removing one removes only the links, never the files. The same file can be in several folders: one index entry, several links.
- Documents are links to the original files, never copies: the path relative to the project for files inside it (moving the project keeps the links), absolute otherwise. Size, modification time and content hash are kept; a changed file is seen when it is opened and by a periodic scan of the linked files only, run when the machine is idle (no file watchers: unreliable and costly on `/mnt/c` from WSL). A file that is gone shows as "not found" with "Relink…"; a file with the same hash moved inside the project is proposed.
- Files are chosen in Kelbo's own file browser, never the system's dialog (which would be the Windows one with the server in WSL): from `/` on Unix systems (WSL included, Windows drives under `/mnt/c`), from the drive letters on Windows, with the current project's folder and the home as shortcuts. Hidden entries only on request, only supported types listed, several files at once or a whole folder (recursive, with a confirmation of the count). Only canonical paths; reads only supported types, writes only linked `md` and `txt`.
- Types: `md`, `txt` (UTF-8, UTF-16 with BOM, fallback to Windows-1252), `pdf`, `docx`, `xlsx`/`xls`/`ods`, `pptx`, and images (PNG, JPEG, GIF, WebP, SVG shown only as an image). Not `.doc` and `.ppt`, no OCR (a scanned PDF shows as "no text").
- A description written by hand for each link (the same file in two folders can have two), indexed with the text, so images and scanned documents can be found.
- Preview: Markdown rendered (sanitized HTML), text, PDF with a bundled pdf.js (WebKitGTK has no PDF viewer), docx with a bundled docx-preview, spreadsheets as tables per sheet, presentations as the text of each slide, images as they are; relative images in Markdown are shown too.
- Editing: `md` and `txt` only, saved over the original with a check that it did not change in the meantime, keeping line endings and encoding. Office files and PDFs: "Open with the system app" (`open` on macOS, `start` on Windows; from WSL through `explorer.exe` with the `\\wsl.localhost\…` path, to be checked under `kelbo service`, whose systemd unit may lack WSL interop).
- Text extracted in the backend (docx and pptx from their XML, spreadsheets with `calamine`, PDF with `pdf-extract`) into an SQLite database with FTS5 (`unicode61 remove_diacritics 2`, prefix search, bm25 ranking, highlighted snippets) in the extension's data folder on that computer; limits per file (size and extracted text). Search in the current space or in all, by folder and type, with the page, sheet or slide when known; also in titles and paths.
- Not exportable: nothing goes in `config.json`, so the export never carries it; losing the database loses links and index, never files. The index is not encrypted (full-text search needs the text, and the originals are plain on disk anyway).
- No MCP tools for now.

### agents — the agents in an extension of their own

Done: core 3.0.0-beta.10 (`ctx.mcp_bridge`), terminal 4.0.0, agents 1.0.0 (contract in `CONTRACT.md` of the extension). Next: the database section of db-client opening the agent with its instructions.

The agents move out of the terminal extension into a separate installable extension, `agents`, which depends on `terminal` (it runs the agents' CLIs in the terminal's pty). The terminal stays a plain terminal. `agents` adds itself to the editor as an add-on, as today, and other extensions can open it in their own sections.

- An extension opens an agent with a pre-prompt and the current context (project, selected connection or table, open file). Example: the database section tells the agent to work on the database through Kelbo's MCP tools.
- The agent starts with the pre-prompt as additional instructions (Claude Code `--append-system-prompt`) and Kelbo's MCP server already configured (`--mcp-config`).
- Each section has a default pre-prompt, editable in the project settings.
- The database MCP tools only read, for now (decided with the user): db-client keeps its read-only tools; writes confirmed in Kelbo are not part of this.
- Contract: how an extension opens the agent is defined and documented by the `agents` extension itself (its own `ADDONS.md`-like file), not by the core; it is available only when `agents` is installed.
- Decided with the user: the agents configured today in the terminal are not migrated (the terminal's `terminalAgents` section goes away with its agents). What changes: a new installable `agents` (config of the agents, quick commands, file references, profiles, pre-prompts, MCP config file); `terminal` 4.0.0 without agents, with sessions started from an argument list and environment (no shell quoting of the pre-prompt) that another extension can open and show; the editor's `dock` point serving two add-ons (shells from `terminal`, agents from `agents`: it does, no change needed); the core giving extensions the MCP address (`ctx.mcp_bridge()`, the stdio bridge `kelbo mcp`, no token needed).
- A profile per agent says how its CLI takes the pre-prompt and the MCP server (to check against each CLI's `--help` when this is built, the options change often):
  - Claude Code: `--append-system-prompt` (adds to its instructions; `--system-prompt` would replace them), `--mcp-config` (without `--strict-mcp-config`, so the user's own MCP servers stay).
  - Gemini CLI: `-i`/`--prompt-interactive` as first message (`GEMINI_SYSTEM_MD` replaces the whole system prompt, not used), MCP in a system-defaults file of Kelbo (`GEMINI_CLI_SYSTEM_DEFAULTS_PATH`), below the user's and the project's settings.
  - Codex CLI: `-c developer_instructions=…` (instructions, not a first message); MCP through `-c mcp_servers.kelbo…`.
  - Any other agent: the pre-prompt pasted as first message, without sending it.
- The MCP configuration is passed on the command line or in a temporary file of Kelbo, never written into the user's global agent settings; nothing is written into the project's `CLAUDE.md`, `AGENTS.md` or `GEMINI.md`, which belong to the user.

### rss — a reader for technology feeds

Proposed by the user; not tied to the projects: a place for technology news inside Kelbo. Kelbo 3 only, an installable extension in Rust (`rss`, "Feed"). Its button is in the right bar (`position: "sidebar"`), which the user can move elsewhere from the Extensions panel.

- Feeds added by URL (RSS 2.0, Atom, JSON Feed), or found from a site's `<link rel="alternate">`; import and export of OPML.
- Items fetched in the backend every 10 minutes when the machine is not busy (as the idle check of `documents`); if it is busy the next try comes after 9 minutes, then 8, and so on down to 1 minute, when the feeds are fetched anyway; after each fetch the wait goes back to 10 minutes. Also fetched on request (conditional requests with `ETag`/`Last-Modified`), kept in an SQLite database in the extension's data folder with read and starred state; old read items removed after a time.
- Folders created by the user to divide the feeds into sections (Frontend, Rust, Security…); a feed can be in more than one. Besides the folders, the complete view with the items of all the feeds stays.
- A list of unread items in the complete view, per folder or per feed, with the item's summary shown as sanitized HTML (no scripts, remote images only on request); "Open in the browser" for the full article.
- A badge with the number of unread items.
- Only `http`/`https` URLs, with limits on size and time of each request; the feed list goes in `config.json` (exportable), the items do not.
