# From Kelbo 2 to Kelbo 3

Kelbo 3 reads and writes the same data as Kelbo 2, in the same formats: `config.json` (projects, tunnels, database connections, layout, the vault with the master password), the installed extensions with their lock file and backups, the extensions' data and the MCP token. It keeps them in a folder of its own, `~/.kelbo3`, separate from Kelbo 2's `~/.kelbo`, and installs extensions from a catalog of its own: the two versions can run side by side without changing each other's files. What changes is how Kelbo is installed, started and updated.

## 1. Install

```sh
curl -fsSL https://raw.githubusercontent.com/kelbodev/core-rs/main/install.sh | sh        # Linux, macOS (Apple Silicon)
```

```powershell
irm https://raw.githubusercontent.com/kelbodev/core-rs/main/install.ps1 | iex            # Windows
```

Kelbo goes in `~/.kelbo3/app`, the command in `~/.local/bin` (add it to the `PATH` if the script says so: `fish_add_path ~/.local/bin` in fish). Node.js is needed only for installed extensions with a JavaScript backend still written in JavaScript (such as `docker` and the language servers): the built-in extensions are compiled into the executable. Intel Macs have no release build: build Kelbo from source there (`cargo build --release`).

## 2. Kelbo 3's folder and configuration

Kelbo 3's folder is `~/.kelbo3` (`KELBO_HOME` for another one), with `config.json` in it. At the first start (no `config.json` in `~/.kelbo3` yet), Kelbo 3 **copies**:

- `~/.kelbo` (or `~/.devdock`): the extensions' data (`data/<code>`), the MCP token and, for those who used Kelbo 3 up to 3.0.0-alpha.5, its `config.json`. The installed extensions, their lock file (`extensions.lock.json`) and backups are not copied: they come from Kelbo 2's catalog, and Kelbo 3 installs its own (section 3). `app`, `logs` and `node-host` are not copied either;
- then, if there is still no `config.json` and `KELBO_CONFIG` is not set, Kelbo 2's `~/kelbo/config.json` (or `~/devdock/config.json`): same projects, tunnels, connections and master password.

Nothing of Kelbo 2 is moved or changed, and from then on the two are separate. `~/.kelbo3/.from-kelbo2` records the folder the copy came from.

To use another file, start Kelbo 3 with `KELBO_CONFIG=<path>`. Kelbo 3 can also use Kelbo 2's file directly (`KELBO_CONFIG=~/kelbo/config.json`), but then never run the two together: they would start the same tunnels and processes twice and write the same file.

## 3. Extensions

Kelbo 3's catalog is `index.json` of [extensions-rs](https://github.com/kelbodev/extensions-rs) (`installable/`): the extensions rewritten in Rust (`editor`, `terminal`, `notes`, the database engines and the others), each with its own executable downloaded at install, and those still in JavaScript (`docker`, `db-oracle`, the language servers, `calculator`, `swagger`, the themes), run by Kelbo 3 with Node.js. kelbo-extensions is Kelbo 2's catalog and Kelbo 3 no longer reads it: a list of catalogs copied from Kelbo 2 gets Kelbo 3's official one in place of Kelbo 2's.

The installed extensions are in `~/.kelbo3/extensions`: after the first start that folder is empty, so install again from the Extensions panel the ones you use (Kelbo 2's stay in `~/.kelbo/extensions`, untouched). Their settings and data are in `config.json` and `data/`, already copied. Extensions written for Kelbo 2 and installed from a URL run unchanged: Kelbo 3 implements the contract of Kelbo 2.59.0.

## 4. Starting at login: from PM2 to `kelbo service`

Kelbo 2 under PM2 and Kelbo 3 use the same port (3500) by default: a second Kelbo on a busy port opens its window on the one already running instead of starting. Stop Kelbo 2 first:

```sh
pm2 delete kelbo && pm2 save
kelbo service install
```

`kelbo service install` sets up a user service, without administrator rights: a systemd user unit on Linux, a LaunchAgent on macOS, an entry in the user's `Run` key on Windows. It keeps the `KELBO_*` variables set in the terminal and, on Linux and macOS, the terminal's `PATH`, `SHELL` and `LANG` (so Node.js from Homebrew or nvm and your shell are found). Run it again after changing them. `kelbo` then opens the window on the running service. `kelbo service status`, `kelbo service uninstall`.

To try Kelbo 3 while Kelbo 2 keeps running, use another port: `KELBO_PORT=3600 kelbo`.

## Windows with WSL

Kelbo 2 ran inside WSL, with the projects, shells, `ssh` and `~/.ssh/config` of Linux, and was opened from a Windows browser. Kelbo 3 works the same way, and adds its own window:

- **Server in WSL, window from Windows** (recommended). In WSL: `install.sh`, then `kelbo service install` (systemd must be on in WSL: `[boot]` `systemd=true` in `/etc/wsl.conf`). On Windows: `install.ps1`, then `kelbo open`, which opens the Windows window (WebView2) on `http://127.0.0.1:3500/`, served from WSL, and never starts a Kelbo of its own. Closing that window does not stop Kelbo in WSL.
- **Everything in WSL.** With WSLg (Windows 11) `kelbo` in WSL opens its window like any Linux app, once WebKitGTK is installed (`sudo apt install libwebkit2gtk-4.1-0`). Without WSLg or WebKitGTK it runs as the server, and the interface is in the Windows browser on `http://localhost:3500`.

A Kelbo for Windows does not run the commands of projects inside WSL (`\\wsl$\…`): npm, git and ssh would be the Windows ones. Projects in WSL go with a Kelbo in WSL.

## 5. MCP (Claude Desktop and other agents)

The stdio bridge is now the executable itself: `kelbo mcp` instead of `node bin/kelbo-mcp.js`. Copy the new entry from the *MCP server* button in the header of Kelbo 3 into the agent's configuration. The token file stays next to `config.json` (`.kelbo-mcp-token`); since Kelbo 3's `config.json` is in `~/.kelbo3`, it has its own token (copied from `~/.kelbo` at the first start), and the bridge reads it by itself.

## 6. Updates

Kelbo 3 updates from its GitHub releases, not from a git checkout: the Extensions panel shows a newer release with its notes, downloads the archive for the system, checks it against `SHA256SUMS`, keeps the previous version for *Previous version* and restarts (through the service, or by starting itself again). There is no `npm install` and no `git pull` any more.

## Going back

Kelbo 2 is untouched: stop Kelbo 3 (`kelbo service uninstall`) and start Kelbo 2 again (`pm2 start` in its folder, or its install script). Changes made in Kelbo 3 are in `~/.kelbo3` unless `KELBO_CONFIG` pointed Kelbo 3 at Kelbo 2's file.
