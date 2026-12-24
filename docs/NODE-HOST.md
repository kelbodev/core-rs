# node-host — protocol

`node-host` runs the backend modules of the JavaScript extensions for the Rust core. This document is the contract between the two; the extension contract itself is `docs/EXTENSIONS.md` of Kelbo 2 and does not change.

## Start

The core starts `node <dir>/node-host/main.js` when at least one enabled extension has a JavaScript backend, with:

| Environment | Meaning |
|---|---|
| `KELBO_HOST_SECRET` | random per start; every proxied request carries it in `X-Kelbo-Host`, the host refuses requests without it |
| `KELBO_HOME`, `KELBO_*` | the same values as the core, so `ctx.dataDir()` and the extensions' own variables see the same folders |

The JSON-RPC channel is the host's **stdin/stdout**, one JSON message per line (JSON-RPC 2.0, ids on both sides: both the core and the host send requests). The host's own logs go to stderr, which the core prefixes with `[node-host]`.

1. The core sends `host.load` with the extensions to load: `[{ code, dir, manifest, source }]` — manifests already validated by the core, in dependency order.
2. The host `require`s each backend module, calls it with its `ctx` and answers with, per extension: `{ code, state, error?, sections, mcp, services, running, providers }` (which config sections it declared, which MCP tools, whether it has `running()`…). An extension that throws while starting is reported with its error and the others keep going, as in Kelbo 2.
3. The host starts an HTTP server on `127.0.0.1:0` and sends the notification `host.ready { port }`.

The core then proxies `/api/ext/<code>/*` of those extensions to `http://127.0.0.1:<port>/api/ext/<code>/*`, after its own security checks and with `X-Kelbo-Host`.

## Calls from the host to the core (`ctx`)

| `ctx` | Method | Notes |
|---|---|---|
| `ctx.config.get(section)` | `config.get { section }` | cached in the host, invalidated by `config.changed` |
| `ctx.config.set(section, value)` | `config.set { code, section, value }` | the core runs the section's rules (`validate`, `merge`) by calling back the host (`section.validate`), then writes `config.json` |
| `ctx.vault.*` | `vault.status`, `vault.encrypt { code, value }`, `vault.decrypt { code, box }` | the key stays in the core; `423` errors come back with the core's code. `ctx.vault.register({ rekey })` is not forwarded: on a password change the core re-encrypts every `{ iv, tag, data }` of `config.json` itself; `reset` and `lock` are (core → host) |
| `ctx.projects.list/get/folders/traitsOf` | `projects.list`, … | cached, invalidated by `projects.changed` |
| `ctx.events.emit(type, data)` | notification `events.emit { code, type, data }` | |
| `ctx.log.*` | stderr | |
| `ctx.error`, `ctx.t`, `ctx.lib.*`, `ctx.sse`, `ctx.require`, `ctx.providers`, `ctx.dataDir` | local to the host | same code as Kelbo 2 (catalogs read from the extension's folder); services and providers between JavaScript extensions are calls inside the host |

`ctx` calls that are synchronous in Kelbo 2 (`ctx.config.get`, `ctx.projects.list`) stay synchronous: the host keeps a copy, loaded at start and updated by the core's notifications.

## Calls from the core to the host

| Method | When |
|---|---|
| `section.validate { code, section, value }` / `section.merge` | `ctx.config.set` and import of a section owned by a JavaScript extension |
| `mcp.call { code, tool, args }` | an MCP client calls a tool of a JavaScript extension |
| `ext.running { code }` | before an update or a restart (what will stop) |
| `ext.reload { code, manifest }` / `ext.unload { code }` | install, update, enable, disable without restarting |
| `host.shutdown` | Kelbo stops: every `shutdown()` is called, then the host exits |
| notifications `config.changed`, `projects.changed`, `vault.changed` | keep the host's copies up to date |

## Failures

- The host exits or stops answering: the core marks its extensions as failed (`state: 'error'`, shown in the Extensions panel), answers their routes with `502` and starts the host again with a backoff; the pages get `resync` on their event listeners.
- A call that takes too long (30 s) fails with a timeout on the side that made it; long work belongs to streams and processes, not to `ctx` calls.
