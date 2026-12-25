// node-host: esegue i backend JavaScript delle estensioni per il core di Kelbo 3 (in Rust).
// Il contratto con il core è docs/NODE-HOST.md; quello delle estensioni è docs/EXTENSIONS.md di
// Kelbo 2, invariato: stesso ctx, stesse rotte Express, stessi errori.
const fs = require('fs');
const path = require('path');
const http = require('http');

// i log delle estensioni non devono mischiarsi con nient'altro: vanno tutti su stderr
console.log = console.error;
// In Kelbo 2 le estensioni girano nel processo di Kelbo: process.pid è quello che ascolta sulla
// porta di Kelbo (Ports lo riconosce così), e i language server lo seguono come processo padre
const KELBO_PID = Number(process.env.KELBO_HOST_PID);
if (Number.isInteger(KELBO_PID) && KELBO_PID > 0) Object.defineProperty(process, 'pid', { value: KELBO_PID, configurable: true, enumerable: true });
console.info = console.error;

const express = require('./vendor/express');
const { connect } = require('./rpc');
const { ApiError, ConfigError, coreError, errorBody, errorFactory } = require('./lib/errors');
const { SOURCE_LANG } = require('./lib/i18n');
const { openSse } = require('./lib/sse');

const SECRET = process.env.KELBO_HOST_SECRET || '';
const rpc = connect({ rpcPort: Number(process.env.KELBO_HOST_RPC), secret: SECRET });
const HOME = process.env.KELBO_HOME;

const lib = {
  validate: require('./lib/validate'),
  config: require('./lib/config'),
  system: require('./lib/system'),
  ports: require('./lib/ports'),
  errors: require('./lib/errors'),
};

const loaded = new Map(); // codice → { code, dir, manifest, ctx, instance, router, services, mcp, consumer }

const usable = code => loaded.get(code)?.instance !== undefined;

// ---- provider e servizi, anche tra le estensioni JavaScript e quelle in Rust del core ----

// [{ id, title, extension, impl }] delle estensioni avviate con quella capacità (ctx.providers)
function providersOf(capability) {
  const out = [], seen = new Set();
  for (const target of loaded.values()) {
    if (!target.instance || !target.ok) continue;
    for (const pr of target.manifest.provides || []) {
      if (pr.capability !== capability || seen.has(pr.id)) continue;
      const impl = target.instance.providers?.[pr.handler];
      if (!impl) continue;
      seen.add(pr.id);
      out.push({ id: pr.id, title: pr.title, extension: target.code, impl });
    }
  }
  return out;
}

// Servizi di un'estensione in Rust (ctx.require): ogni funzione chiama il core; quelle che in
// JavaScript restituivano una Promise restano asincrone. null se l'estensione non è attiva.
// Il manifest può indicare anche un modulo JavaScript (backend.jsServices) con servizi fatti di
// funzioni, che non possono passare dal core (es. sqlText di db-client per i motori JavaScript).
function nativeServices(code) {
  const info = rpc.callSync('service.list', { code });
  const list = Array.isArray(info) ? info : info?.list;
  if (!Array.isArray(list)) return null;
  const out = {};
  if (info.module) Object.assign(out, require(info.module));
  for (const { name, async: isAsync } of list) {
    out[name] = isAsync
      ? (...args) => rpc.call('service.call', { code, name, args })
      : (...args) => rpc.callSync('service.call', { code, name, args });
  }
  return out;
}

// ---- oggetti dei provider usati da Rust (motori db-engine): pool, sessioni, generatori ----
// restano qui con un handle ({ $handle }); i Buffer viaggiano come { $buffer: base64 }

const objects = new Map(); // handle → oggetto
let nextObject = 1;
const keep = obj => { const h = nextObject++; objects.set(h, obj); return { $handle: h }; };
const isPlain = v => v !== null && typeof v === 'object' && (Object.getPrototypeOf(v) === Object.prototype || Object.getPrototypeOf(v) === null);
function fromRust(v) {
  if (Array.isArray(v)) return v.map(fromRust);
  if (isPlain(v)) {
    if (typeof v.$handle === 'number' && Object.keys(v).length === 1) return objects.get(v.$handle);
    if (typeof v.$buffer === 'string' && Object.keys(v).length === 1) return Buffer.from(v.$buffer, 'base64');
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, fromRust(x)]));
  }
  return v;
}
function toRust(v) {
  if (Buffer.isBuffer(v)) return { $buffer: v.toString('base64') };
  if (v instanceof Uint8Array) return { $buffer: Buffer.from(v).toString('base64') };
  if (v instanceof Date) return Number.isNaN(v.getTime()) ? null : v.toISOString();
  if (typeof v === 'bigint') return v.toString();
  if (typeof v === 'function' || v === undefined) return undefined;
  if (Array.isArray(v)) return v.map(x => { const r = toRust(x); return r === undefined ? null : r; });
  if (v !== null && typeof v === 'object') {
    if (typeof v.toJSON === 'function') return toRust(v.toJSON());
    // un Error (es. ctx.error(…) restituito come valore): il messaggio non è enumerabile, va in $error
    const out = v instanceof Error ? { $error: String(v.message) } : {};
    for (const [k, x] of Object.entries(v)) { const r = toRust(x); if (r !== undefined) out[k] = r; }
    return out;
  }
  return v;
}
// Errore di un motore: del database ({ message, code } con errorInfo), del modello di schema
// (DdlError: key e params), di Kelbo (status e corpo) o con chiave (errori del vault)
function engineError(impl, e) {
  if (e instanceof ApiError || (e?.status && e?.code)) return { api: errorBody(e), status: e.status };
  if (impl?.ddl?.DdlError && e instanceof impl.ddl.DdlError) return { ddl: { key: e.key, params: e.params || {} } };
  if (e?.key && !e?.status) return { keyed: { key: e.key, params: e.params || {} } };
  const info = typeof impl?.errorInfo === 'function' ? impl.errorInfo(e) : { message: e?.message || String(e), ...(e?.code ? { code: e.code } : {}) };
  return { db: { message: String(info.message), code: info.code == null ? null : String(info.code) } };
}

// { capability, id, path: 'sql.classify', args?, handle? }: con args chiama il metodo (anche
// asincrono), senza legge la proprietà; handle: il risultato resta qui. → { ok } | { error } | { missing }
rpc.on('provider.invoke', async ({ capability, id, path: dotted, args, handle }) => {
  const p = providersOf(capability).find(x => x.id === id);
  if (!p) return { missing: true };
  let parent = null, target = p.impl;
  for (const k of String(dotted || '').split('.').filter(Boolean)) {
    if (target === null || target === undefined) return { missing: true };
    parent = target; target = target[k];
  }
  try {
    let value = target;
    if (Array.isArray(args)) {
      if (typeof target !== 'function') return { missing: true };
      value = await target.apply(parent, fromRust(args));
    } else if (typeof target === 'function') return { ok: { $function: true } };
    if (handle) return { ok: value === null || value === undefined ? null : keep(value) };
    const out = toRust(value);
    return { ok: out === undefined ? null : out };
  } catch (e) {
    return { error: engineError(p.impl, e) };
  }
});
// Il passo successivo di un generatore (async o no) tenuto con un handle → { done, value } | { error }
rpc.on('provider.next', async ({ capability, id, handle }) => {
  const it = objects.get(handle);
  if (!it) return { done: true, value: null };
  const p = providersOf(capability).find(x => x.id === id);
  try {
    const iter = it[Symbol.asyncIterator] ? it : it[Symbol.iterator] ? it[Symbol.iterator]() : it;
    if (iter !== it) objects.set(handle, iter);
    const r = await iter.next();
    if (r.done) objects.delete(handle);
    const v = toRust(r.value);
    return { done: !!r.done, value: v === undefined ? null : v };
  } catch (e) {
    objects.delete(handle);
    return { error: engineError(p?.impl, e) };
  }
});
// Rust non usa più l'oggetto: un generatore si chiude (return), gli altri si dimenticano
rpc.on('provider.drop', async ({ handle }) => {
  const it = objects.get(handle);
  objects.delete(handle);
  try { if (it && typeof it.return === 'function' && (it[Symbol.asyncIterator] || it[Symbol.iterator])) await it.return(); } catch { /* già chiuso */ }
  return true;
});

// Processi avviati dai provider per un'estensione in Rust: handle → { code, h }
const providerHandles = new Map();

// ---- ctx: come makeContext di Kelbo 2, con config, vault e progetti chiesti al core ----

function makeContext(code, dir, m) {
  const owned = new Set(m.config || []);
  const checkKey = key => {
    if (!owned.has(key)) throw new Error(`[ext:${code}] chiave di config "${key}" non dichiarata in setting.json`);
  };
  const vault = {
    state: () => rpc.callSync('vault.state', {}),
    isBox: box => !!box && typeof box === 'object' && !Array.isArray(box)
      && ['iv', 'tag', 'data'].every(k => typeof box[k] === 'string' && box[k].length > 0),
    isRecord: value => rpc.callSync('vault.isRecord', { value }),
    encrypt: plaintext => rpc.callSync('vault.encrypt', { code, plaintext }),
    decrypt: box => rpc.callSync('vault.decrypt', { code, box }),
    async openForeign(record, password) {
      const handle = await rpc.call('vault.openForeign', { record, password });
      if (handle == null) return null;
      return { decrypt: box => rpc.callSync('vault.foreignDecrypt', { handle, box }) };
    },
    // rekey non serve (il core ri-cifra da sé ogni valore cifrato); reset e lock sì
    register(consumer) { loaded.get(code).consumer = consumer; },
    unregister() { const e = loaded.get(code); if (e) e.consumer = null; },
  };
  return {
    code,
    dir,
    lib,
    config: {
      get(key) { checkKey(key); return rpc.callSync('config.get', { code, key }); },
      set(key, value) { checkKey(key); rpc.callSync('config.update', { code, values: { [key]: value } }); },
      update(values) { Object.keys(values).forEach(checkKey); rpc.callSync('config.update', { code, values }); },
    },
    providers: providersOf,
    require(other) {
      const dep = (m.dependencies || []).find(d => d.code === other);
      if (!dep) throw new Error(`[ext:${code}] "${other}" non è tra le dipendenze in setting.json`);
      const target = loaded.get(other);
      if (target) return target.instance && target.ok ? target.services : null;
      return nativeServices(other);
    },
    dataDir() {
      const d = path.join(HOME, 'data', code);
      fs.mkdirSync(d, { recursive: true });
      return d;
    },
    vault,
    projects: {
      list: opts => rpc.callSync('projects.list', { traits: opts?.traits ?? null }),
      get: id => rpc.callSync('projects.get', { id }),
      folders: () => rpc.callSync('projects.folders', {}),
      traitsOf: project => rpc.callSync('projects.traitsOf', { project }),
    },
    sse: openSse,
    events: { emit: (type, data) => rpc.notify('events.emit', { code, type, data }) },
    error: errorFactory(code, path.join(dir, 'i18n', `${SOURCE_LANG}.json`)),
    log: {
      info: (...a) => console.error(`[ext:${code}]`, ...a),
      warn: (...a) => console.error(`[ext:${code}]`, ...a),
      error: (...a) => console.error(`[ext:${code}]`, ...a),
    },
  };
}

// ---- avvio e arresto (le regole di stato sono nel core: qui solo il backend) ----

function start({ code, dir, manifest: m, ok }) {
  stop({ code });
  const entry = { code, dir, manifest: m, ok: ok !== false, consumer: null };
  loaded.set(code, entry);
  try {
    const ctx = makeContext(code, dir, m);
    entry.ctx = ctx;
    const factory = require(path.join(dir, m.backend.module));
    if (typeof factory !== 'function') throw new Error(`${m.backend.module} deve esportare una funzione (ctx) => { handlers }`);
    const instance = factory(ctx) || {};
    const handlers = instance.handlers || {};
    const routes = m.backend.routes || [];
    const missing = routes.filter(r => typeof handlers[r.handler] !== 'function').map(r => r.handler);
    if (missing.length) throw new Error(`handler non trovati: ${missing.join(', ')}`);
    const used = new Set(routes.map(r => r.handler));
    const unused = Object.keys(handlers).filter(h => !used.has(h));
    if (unused.length) console.error(`[ext:${code}] handler senza route: ${unused.join(', ')}`);
    const mcpHandlers = instance.mcp || {};
    const missingMcp = (m.mcp?.tools || []).filter(t => typeof mcpHandlers[t.handler] !== 'function').map(t => t.handler);
    if (missingMcp.length) throw new Error(`handler MCP non trovati: ${missingMcp.join(', ')}`);
    const providerObjs = instance.providers || {};
    const missingProv = (m.provides || []).filter(pr => !providerObjs[pr.handler] || typeof providerObjs[pr.handler] !== 'object').map(pr => pr.handler);
    if (missingProv.length) throw new Error(`provider non trovati in instance.providers: ${missingProv.join(', ')}`);

    const router = express.Router();
    for (const r of routes) {
      const fn = handlers[r.handler];
      router[r.method.toLowerCase()](r.path, (req, res, next) => {
        try { Promise.resolve(fn(req, res, next)).catch(next); } catch (e) { next(e); }
      });
    }
    entry.router = router;
    entry.instance = instance;
    entry.services = instance.services || {};
    entry.mcp = mcpHandlers;
    // regole delle sezioni: il core le chiama per nome (section.*); qui solo cosa c'è
    const sections = {};
    for (const key of m.config || []) {
      const s = (instance.config || {})[key] || {};
      sections[key] = {
        ...(s.empty !== undefined ? { empty: s.empty } : {}),
        ...(s.idField !== undefined ? { idField: s.idField } : {}),
        ...(s.local !== undefined ? { local: !!s.local } : {}),
        validate: typeof s.validate === 'function',
        normalize: typeof s.normalize === 'function',
        merge: typeof s.merge === 'function',
      };
    }
    const has = ['projectLinks', 'running', 'detectTrait', 'shutdown'].filter(f => typeof instance[f] === 'function');
    return { sections, has };
  } catch (e) {
    stop({ code });
    throw e;
  }
}

// shutdown(), vault, rotte; i moduli escono dalla cache di require (una ricarica legge i file nuovi)
function stop({ code }) {
  const e = loaded.get(code);
  if (!e) return;
  if (e.instance) {
    try { e.instance.shutdown?.(); } catch (err) { console.error(`[ext:${code}] shutdown: ${err.message}`); }
  }
  loaded.delete(code);
  const prefix = path.resolve(e.dir) + path.sep;
  let real = prefix;
  try { real = fs.realpathSync(e.dir) + path.sep; } catch { /* cartella rimossa */ }
  for (const file of Object.keys(require.cache)) {
    if (file.startsWith(prefix) || file.startsWith(real)) delete require.cache[file];
  }
}

const spec = (code, key) => {
  const e = loaded.get(code);
  return e?.instance?.config?.[key] || {};
};

rpc.on('ext.start', start);
rpc.on('ext.stop', stop);
// l'estensione è ancora accesa per il core? (servizi e provider solo di quelle attive)
rpc.on('ext.state', ({ code, ok }) => { const e = loaded.get(code); if (e) e.ok = ok; });
rpc.on('section.validate', ({ code, key, value, cfg }) => { spec(code, key).validate?.(value, cfg); return true; }, { sync: true });
rpc.on('section.normalize', ({ code, key, value }) => spec(code, key).normalize?.(value) ?? value, { sync: true });
rpc.on('section.merge', ({ code, key, current, incoming }) => spec(code, key).merge(current, incoming), { sync: true });
rpc.on('trait.detect', ({ code, id, dir }) => {
  const e = loaded.get(code);
  return typeof e?.instance?.detectTrait === 'function' && e.instance.detectTrait(id, dir) === true;
}, { sync: true });
// projectLinks(progetto), running(): [{ key, params }] come in Kelbo 2
rpc.on('ext.call', async ({ code, fn, args }) => {
  const e = loaded.get(code);
  if (typeof e?.instance?.[fn] !== 'function') return [];
  const out = await e.instance[fn](...(args || []));
  return (Array.isArray(out) ? out : []).filter(l => l && typeof l.key === 'string').map(l => ({ key: l.key, params: l.params || {} }));
});
// Strumento MCP: il risultato già nella forma della risposta (toolResult / toolError di
// lib/mcp.js di Kelbo 2: JSON strutturato e lo stesso JSON come testo, troncato)
const MCP_MAX_TEXT = 20000;
function toolResult(value) {
  const data = value && typeof value === 'object' && !Array.isArray(value) ? value : { result: value };
  let text = JSON.stringify(data, null, 2);
  if (text.length > MCP_MAX_TEXT) text = text.slice(0, MCP_MAX_TEXT) + '\n… (truncated)';
  return { content: [{ type: 'text', text }], structuredContent: data };
}
function toolError(err) {
  const { ApiError, errorBody } = require('./lib/errors');
  const body = err instanceof ApiError || err instanceof ConfigError || err?.code?.includes?.('.')
    ? errorBody(err) : errorBody(coreError(500, 'internal', { error: err?.message || String(err) }));
  return { isError: true, content: [{ type: 'text', text: `${body.code ? `[${body.code}] ` : ''}${body.error}` }], structuredContent: body };
}
rpc.on('mcp.call', async ({ code, handler, name, args }) => {
  const e = loaded.get(code);
  if (typeof e?.mcp?.[handler] !== 'function') return toolError(coreError(404, 'mcp_tool_unknown', { name }));
  try { return toolResult(await e.mcp[handler](args || {})); } catch (err) { return toolError(err); }
});
// provider per le estensioni in Rust: elenco, metodi (Promise aspettate), start con gli eventi
// del processo mandati al core in ordine, stop (anche mentre node-host aspetta il core)
rpc.on('provider.list', ({ capability }) => providersOf(capability).map(({ id, title, extension }) => ({ id, title, extension })));
rpc.on('provider.call', async ({ capability, id, method, args }) => {
  const p = providersOf(capability).find(x => x.id === id);
  if (!p || typeof p.impl[method] !== 'function') return { has: false };
  return { has: true, value: (await p.impl[method](...(args || []))) ?? null };
});
rpc.on('provider.start', ({ code, capability, id, handle, args }) => {
  const p = providersOf(capability).find(x => x.id === id);
  if (!p || typeof p.impl.start !== 'function') throw new Error(`provider ${id} non disponibile`);
  const event = (kind, data) => rpc.notify('provider.event', { code, handle, kind, data });
  let exited = false;
  const h = p.impl.start(...(args || []), {
    onOutput: text => event('output', String(text)),
    onReady: () => event('ready', null),
    onExit: c => { exited = true; providerHandles.delete(handle); event('exit', c ?? null); },
  });
  if (!exited) providerHandles.set(handle, { code, h });
  return { pid: h?.pid ?? null };
});
rpc.on('provider.stop', ({ handle, force }) => {
  const e = providerHandles.get(handle);
  if (e) { try { e.h?.stop(force); } catch (err) { console.error('[node-host] provider.stop:', err.message); } }
  return true;
}, { sync: true });
rpc.on('vault.lock', () => {
  for (const e of loaded.values()) { try { e.consumer?.lock?.(); } catch (err) { console.error(`[vault] ${e.code}:`, err.message); } }
});
// reset(cfg) → { sezione: valore } delle sezioni dell'estensione da scrivere insieme al reset
rpc.on('vault.reset', ({ cfg }) => {
  const out = {};
  for (const e of loaded.values()) {
    for (const [key, value] of Object.entries(e.consumer?.reset?.(cfg) || {})) {
      if (!(e.manifest.config || []).includes(key)) throw new Error(`[vault] ${e.code} non può scrivere la sezione ${key}`);
      out[key] = value;
    }
  }
  return out;
});
rpc.on('host.shutdown', () => {
  for (const code of [...loaded.keys()].reverse()) stop({ code });
  setImmediate(() => process.exit(0));
  return true;
});
rpc.on('host.lost', () => {
  for (const code of [...loaded.keys()].reverse()) stop({ code });
  process.exit(0);
});

// ---- HTTP: /api/ext/<code>/* dal core (che ha già fatto i controlli di sicurezza) ----

const app = express();
app.disable('x-powered-by');
app.use((req, res, next) => (req.get('x-kelbo-host') === SECRET ? next() : res.status(403).end()));
app.use(express.json({ limit: '16mb' }));
app.use('/api/ext/:code', (req, res, next) => {
  const e = loaded.get(req.params.code);
  if (!e?.router || !e.ok) return next();
  e.router(req, res, next);
});
app.use((err, req, res, next) => {
  if (res.headersSent) return next(err);
  if (err instanceof ApiError) return res.status(err.status).json(errorBody(err));
  if (err instanceof ConfigError) return res.status(400).json(errorBody(err));
  if (err.type === 'entity.parse.failed') return res.status(400).json(errorBody(coreError(400, 'json_invalid')));
  if (err.type === 'entity.too.large') return res.status(413).json({ error: 'request entity too large' });
  if (Number.isInteger(err.status) && err.status >= 400 && err.status < 600) return res.status(err.status).json(errorBody(err));
  console.error(err);
  res.status(500).json(errorBody(coreError(500, 'internal', { error: err.message || '' })));
});

const server = http.createServer(app);
server.keepAliveTimeout = 60000;
server.listen(0, '127.0.0.1', () => rpc.notify('host.ready', { port: server.address().port }));

process.on('uncaughtException', e => console.error('[node-host]', e));
process.on('unhandledRejection', e => console.error('[node-host]', e));
