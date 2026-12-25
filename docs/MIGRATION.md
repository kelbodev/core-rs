# From Kelbo 2 to Kelbo 3

Kelbo 3 reads and writes the same data as Kelbo 2: `config.json` (projects, tunnels, database connections, layout, the vault with the master password), `~/.kelbo` (installed extensions, their lock file and backups) and the MCP token. Nothing is converted. What changes is how Kelbo is installed, started and updated.

## 1. Install

```sh
curl -fsSL https://raw.githubusercontent.com/kelbodev/core-rs/main/install.sh | sh        # Linux, macOS (Apple Silicon)
```

```powershell
irm https://raw.githubusercontent.com/kelbodev/core-rs/main/install.ps1 | iex            # Windows
```

Kelbo goes in `~/.kelbo/app`, the command in `~/.local/bin` (add it to the `PATH` if the script says so: `fish_add_path ~/.local/bin` in fish). Node.js is needed only for installed extensions with a JavaScript backend (the official ones from kelbo-extensions, such as the editor and the PostgreSQL engine): the built-in extensions are compiled into the executable. Intel Macs have no release build: build Kelbo from source there (`cargo build --release`).

## 2. Configuration

Kelbo 2 keeps `config.json` in its own folder (`~/kelbo` with the install script); Kelbo 3 keeps it in `~/.kelbo/config.json`. At the first start, when `~/.kelbo/config.json` does not exist and `KELBO_CONFIG` is not set, Kelbo 3 **copies** `~/kelbo/config.json` (or `~/devdock/config.json`) there: same projects, tunnels, connections and master password. Kelbo 2's file is not touched, and from then on the two copies are separate.

To use another file, start Kelbo 3 with `KELBO_CONFIG=<path>`. Kelbo 3 can also use Kelbo 2's file directly (`KELBO_CONFIG=~/kelbo/config.json`), but then never run the two together: they would start the same tunnels and processes twice and write the same file.

## 3. Extensions

The installed extensions (from the catalog or a URL) are in `~/.kelbo/extensions`, shared by the two versions: they are there already, with their npm dependencies, and installing, updating or removing one from either version changes it for both. Extensions written for Kelbo 2 run unchanged: Kelbo 3 implements the contract of Kelbo 2.59.0.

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

The stdio bridge is now the executable itself: `kelbo mcp` instead of `node bin/kelbo-mcp.js`. Copy the new entry from the *MCP server* button in the header of Kelbo 3 into the agent's configuration. The token file stays next to `config.json` (`.kelbo-mcp-token`); since Kelbo 3's `config.json` is in `~/.kelbo`, it has its own token, and the bridge reads it by itself.

## 6. Updates

Kelbo 3 updates from its GitHub releases, not from a git checkout: the Extensions panel shows a newer release with its notes, downloads the archive for the system, checks it against `SHA256SUMS`, keeps the previous version for *Previous version* and restarts (through the service, or by starting itself again). There is no `npm install` and no `git pull` any more.

## Going back

Kelbo 2 is untouched: stop Kelbo 3 (`kelbo service uninstall`) and start Kelbo 2 again (`pm2 start` in its folder, or its install script). Changes made in Kelbo 3 are in `~/.kelbo/config.json` unless `KELBO_CONFIG` pointed Kelbo 3 at Kelbo 2's file.
