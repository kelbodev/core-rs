# node-host — protocol

`node-host` runs the backend modules of the JavaScript extensions for the Rust core. This document is the contract between the two; the extension contract itself is `docs/EXTENSIONS.md` of Kelbo 2 and does not change.

## Files

The files of `node-host/` are embedded in the `kelbo` executable and written to `~/.kelbo3/node-host/<version>-<hash>/` the first time a version starts, with the core's error catalogs next to them (`public/core/i18n`, read by `lib/errors.js`). Nothing has to be installed next to the executable except Node.js itself (`node` on the `PATH`, or `KELBO_NODE`).

| File | |
|---|---|
| `main.js` | loads the backends, builds their `ctx`, serves their routes (Express) |
| `rpc.js` | JSON-RPC with the core, including the synchronous calls |
| `io.js` | worker thread that owns the connection to the core |
| `lib/errors.js`, `i18n.js`, `validate.js`, `system.js`, `ports.js`, `sse.js`, `semver.js` | copied from Kelbo 2 (`scripts/sync-kelbo2.sh`, listed in `KELBO2_SOURCE`): `ctx.lib`, `ctx.error`, `ctx.sse` are the same code |
| `lib/env.js`, `lib/config.js` | the two that differ: `config.json` is only read and written by the core |
| `vendor/express.js` | Kelbo 2's Express in one file (`scripts/vendor-express.sh`) |

## Start

The core starts `node-host` only when an enabled extension has a backend, with:

| Environment | Meaning |
|---|---|
| `KELBO_HOST_RPC` | port on `127.0.0.1` where the core waits for the JSON-RPC connection |
| `KELBO_HOST_PID` | the core's process id: `process.pid` in `node-host` is this one, as in Kelbo 2 where extensions run in Kelbo's process (Ports recognises Kelbo by it, language servers follow it as their parent). `node-host`'s own HTTP port is listed by Ports as a plain Node.js process; stopping it is a crash, and the host starts again |
| `KELBO_HOST_SECRET` | random per start: sent back in the first message, and required in `X-Kelbo-Host` on every proxied request |
| `KELBO_HOME` and the other `KELBO_*` | the same values as the core, so `ctx.dataDir()` and the extensions' own variables see the same folders |

The channel is a TCP connection to the core, one JSON-RPC 2.0 message per line, with ids on both sides (both send requests). It is not stdin/stdout, because extensions start processes that may inherit them; `node-host`'s stdout and stderr carry only logs, which the core passes on as they are (`console.log` of an extension goes to stderr, as in Kelbo 2's server log).

1. `node-host` connects and sends `host.hello { secret, pid }`.
2. It starts its HTTP server on `127.0.0.1:0` and sends the notification `host.ready { port }`.
3. The core reads the manifests, works out states and start order (`src/extensions.rs`, the rules of Kelbo 2's `lib/extensions.js`) and asks `ext.start` for each extension with a backend, in dependency order. The answer says which config sections the backend gave rules for and which optional functions it has.

The core then proxies `/api/ext/<code>/*` to `http://127.0.0.1:<port>/api/ext/<code>/*`, after its own security checks, with `X-Kelbo-Host`, streaming both ways (SSE included). Without `node-host`, these routes answer as an Express app with no such route (404 "Cannot GET …").

## Synchronous calls

`ctx.config.get/set/update`, `ctx.vault.state/encrypt/decrypt/isRecord` and `ctx.projects.*` are synchronous in Kelbo 2, and extensions rely on it (`ctx.config.set(...)` then answer; a `ConfigError` thrown on the spot). In `node-host` they stay synchronous: the worker thread `io.js` owns the socket, and the main thread waits for the answer with `Atomics.wait`, then takes it with `receiveMessageOnPort`.

While it waits, the main thread still answers the core's requests that cannot wait — `section.validate`, `section.normalize`, `section.merge`, `trait.detect` — because the core may need them to finish that very call (a `ctx.config.set` is validated against every section, including the JavaScript ones). Every other message is handled after the call returns.

On the core's side, requests from `node-host` are served on threads of their own, so the core can call `node-host` while one of its requests is waiting.

## Calls from the host to the core (`ctx`)

| `ctx` | Method | Notes |
|---|---|---|
| `ctx.config.get(key)` | `config.get { code, key }` | the section as the core reads it (missing sections filled with their empty value) |
| `ctx.config.set(key, value)`, `ctx.config.update(values)` | `config.update { code, values }` | one atomic write; the core runs the rules of every section, calling back the host for the JavaScript ones. Validation errors come back as `ConfigError` |
| `ctx.vault.state()`, `encrypt(text)`, `decrypt(box)`, `isRecord(value)` | `vault.state`, `vault.encrypt { code, plaintext }`, `vault.decrypt { code, box }`, `vault.isRecord { value }` | the key stays in the core; `423` errors come back as in Kelbo 2. `isBox` is local |
| `ctx.vault.openForeign(record, password)` | `vault.openForeign { record, password }` → handle or null, then `vault.foreignDecrypt { handle, box }` | the key of the imported file's vault stays in the core too; a wrong password counts as a failed attempt |
| `ctx.vault.register({ reset, lock })` | (local) | `rekey` is not used: on a password change the core re-encrypts every `{ iv, tag, data }` of `config.json` itself. `reset` and `lock` are called by the core (below) |
| `ctx.projects.list({ traits })`, `get(id)`, `folders()`, `traitsOf(project)` | `projects.list`, `projects.get`, `projects.folders`, `projects.traitsOf` | |
| `ctx.events.emit(type, data)` | notification `events.emit { code, type, data }` | |
| `ctx.require(code)` of an extension written in Rust | `service.list { code }` → `{ list: [{ name, async }], module }` or null, then `service.call { code, name, args }` | the services of the Rust code as an object of functions: synchronous ones answer at once (`callSync`), asynchronous ones return a Promise. Their errors are `ApiError`s with `status`, `code` and `params`, as `ctx.error()` in Kelbo 2. `module` is the `backend.jsServices` file of the manifest (a `.js` in the extension folder), or null: its exports are added to the services, for what a JavaScript extension calls as a function of its own (e.g. `sqlText` and `schemaDiff` of `db-client`) |
| `ctx.error`, `ctx.t`, `ctx.lib.*`, `ctx.sse`, `ctx.require`, `ctx.providers`, `ctx.dataDir`, `ctx.log` | local to the host | same code as Kelbo 2; services and providers between JavaScript extensions are plain objects inside the host |

Errors cross the channel as JSON-RPC errors with `data: { status, config, body }`, where `body` is the `{ error, code, params, … }` Kelbo 2 would answer.

## Calls from the core to the host

| Method | When |
|---|---|
| `ext.start { code, dir, manifest }` → `{ sections, has }` | an extension with a backend starts (Kelbo start, reload, enable); an error disables it with `backend: <message>` |
| `ext.stop { code }` | its `shutdown()` is called and its modules leave the `require` cache |
| `section.validate { code, key, value, cfg }`, `section.normalize { code, key, value }`, `section.merge { code, key, current, incoming }` | every write of `config.json` (validate) and import (normalize, merge) |
| `trait.detect { code, id, dir }` | a project trait with `"detect": true` |
| `ext.call { code, fn, args }` | `projectLinks(project)`, `running()` → `[{ key, params }]` |
| `mcp.call { code, handler, name, args }` → tool result | an MCP client calls a tool of a JavaScript extension: the answer is already the `tools/call` result (`toolResult` / `toolError` of Kelbo 2's `lib/mcp.js`: structured JSON and the same JSON as text, or `isError` with the API error body); up to 10 minutes |
| `provider.list { capability }` → `[{ id, title, extension }]` | an extension in Rust asks for the providers of a capability (`ctx.providers`) |
| `provider.call { capability, id, method, args }` → `{ has, value }` | an extension in Rust calls a method of a JavaScript provider (`has: false` when the provider has no such method; errors as in the other direction) |
| `provider.start { code, capability, id, handle, args }` → pid | an extension in Rust starts a process through a JavaScript provider (`start(...args, callbacks)`, e.g. a tunnel transport). `handle` is chosen by the Rust side before the call; the callbacks arrive as notifications `provider.event { code, handle, kind, data }` with `kind` `output`, `ready` or `exit` (data: the text, nothing, the exit code), in order, possibly before the reply |
| `provider.stop { handle, force }` | the process of a `provider.start` is stopped (`stop({ force })`); served during a synchronous call too |
| `provider.invoke { capability, id, path, args?, handle? }` → `{ ok }`, `{ error }` or `{ missing }` | an extension in Rust uses a JavaScript provider object (e.g. a `db-engine`): `path` is a dotted member path (`dialect.quoteId`), read from the object or from the one kept as `handle`. With `args` the member is called and awaited; without, its value is returned (a function as `{ $function: true }`). Objects that are not plain data (pools, sessions, iterators) are kept in `node-host` and returned as `{ $handle: n }`; `Buffer`s travel as `{ $buffer: <base64> }` both ways, dates as ISO text, bigints as text. `error` is `{ api }` (a `ctx.error()`), `{ ddl }` (`key`, `params`), `{ keyed }` (an error with a `key`) or `{ db }` (`message`, `code`) |
| `provider.next { handle }` → `{ done, value }` | the next item of an async iterator kept as `handle` (row streams) |
| `provider.drop { handle }` | the object kept as `handle` is released (`return()` is called on an iterator) |
| `vault.reset { cfg }` → `{ section: value }` | the master password is reset: the extensions' `reset(cfg)`, written in the same write |
| notification `vault.lock` | the vault was locked |
| `host.shutdown` | Kelbo stops: every `shutdown()`, then the host exits |

## Failures

- A call that takes too long (30 s) fails with a timeout on the side that made it; long work belongs to streams and processes, not to `ctx` calls.
- If the core goes away, `node-host` stops every extension and exits.
- `node-host` exiting or crashing (its connection closes): the extensions with a backend, and those that depend on them, stop with the error `backend: node-host è terminato, riavvio in corso` (state `disabled`, shown in the Extensions panel); their routes answer `502`; the core starts `node-host` again after 1 s, then waits twice as long after every failed start (up to 30 s), and starts those extensions again. Their sections are unregistered meanwhile, so `config.json` stays writable.
