// JSON-RPC con il core dal thread principale di node-host. Le righe passano dal worker io.js.
// call() è asincrona; callSync() aspetta con Atomics.wait (ctx.config.get/set, ctx.vault… sono
// sincroni in Kelbo 2 e restano tali): intanto risponde alle richieste del core che non possono
// aspettare (le regole delle sezioni e i tratti, che il core chiede mentre scrive o rileva).
const path = require('path');
const { Worker, MessageChannel, receiveMessageOnPort } = require('worker_threads');
const { ApiError, ConfigError } = require('./lib/errors');

const TIMEOUT_MS = 30000;

function connect({ rpcPort, secret }) {
  const flag = new SharedArrayBuffer(4);
  const signal = new Int32Array(flag);
  const { port1, port2 } = new MessageChannel();
  const worker = new Worker(path.join(__dirname, 'io.js'), { workerData: { port: port2, flag, rpcPort, secret }, transferList: [port2] });
  worker.unref();

  let nextId = 1;
  const pending = new Map();   // id → { resolve, reject }
  const handlers = new Map();  // metodo → (params) => risultato (anche Promise)
  const reentrant = new Set(); // metodi serviti anche durante callSync (sincroni)
  const deferred = [];

  const send = msg => port1.postMessage(JSON.stringify(msg));

  // errore del core → l'errore che in Kelbo 2 avrebbe lanciato la stessa chiamata
  function toError(e) {
    const d = e?.data || {};
    const body = d.body || {};
    if (d.config) return Object.assign(new ConfigError(body.error || e.message), { code: body.code, params: body.params || {} });
    if (d.status) {
      const { error, code, params, ...extra } = body;
      return new ApiError(d.status, code, params || {}, extra, error || e.message);
    }
    return new Error(e?.message || 'errore del core');
  }

  // errore di un'estensione → JSON-RPC (stato e corpo come li avrebbe mandati Kelbo 2)
  function fromError(err) {
    const { errorBody } = require('./lib/errors');
    const data = { message: err?.message || String(err) };
    if (err instanceof ConfigError) Object.assign(data, { config: true, status: 400, body: errorBody(err) });
    else if (err instanceof ApiError || (Number.isInteger(err?.status) && err.status >= 400 && err.status < 600)) Object.assign(data, { status: err.status, body: errorBody(err) });
    return { code: -32000, message: data.message, data };
  }

  function respond(msg, fn) {
    if (msg.id === undefined) { try { fn(); } catch (e) { console.error(`[node-host] ${msg.method}:`, e); } return; }
    let out;
    try { out = fn(); } catch (e) { send({ jsonrpc: '2.0', id: msg.id, error: fromError(e) }); return; }
    if (out && typeof out.then === 'function') {
      out.then(result => send({ jsonrpc: '2.0', id: msg.id, result: result ?? null }), e => send({ jsonrpc: '2.0', id: msg.id, error: fromError(e) }));
    } else send({ jsonrpc: '2.0', id: msg.id, result: out ?? null });
  }

  function handle(msg) {
    if (msg.method) {
      const h = handlers.get(msg.method);
      if (!h) { if (msg.id !== undefined) send({ jsonrpc: '2.0', id: msg.id, error: { code: -32601, message: `metodo sconosciuto: ${msg.method}` } }); return; }
      respond(msg, () => h(msg.params || {}));
      return;
    }
    const p = pending.get(msg.id);
    if (!p) return;
    pending.delete(msg.id);
    if (msg.error) p.reject(toError(msg.error)); else p.resolve(msg.result);
  }

  port1.on('message', line => {
    let msg;
    try { msg = JSON.parse(line); } catch { return; }
    handle(msg);
  });

  function call(method, params) {
    const id = nextId++;
    return new Promise((resolve, reject) => {
      pending.set(id, { resolve, reject });
      send({ jsonrpc: '2.0', id, method, params });
    });
  }

  function callSync(method, params) {
    const id = nextId++;
    send({ jsonrpc: '2.0', id, method, params });
    const deadline = Date.now() + TIMEOUT_MS;
    for (;;) {
      Atomics.store(signal, 0, 0);
      let m;
      while ((m = receiveMessageOnPort(port1))) {
        let msg;
        try { msg = JSON.parse(m.message); } catch { continue; }
        if (msg.id === id && !msg.method) {
          if (deferred.length) setImmediate(drain);
          if (msg.error) throw toError(msg.error);
          return msg.result;
        }
        if (msg.method && reentrant.has(msg.method)) handle(msg); else deferred.push(msg);
      }
      const left = deadline - Date.now();
      if (left <= 0) throw new Error(`${method}: il core non ha risposto in ${TIMEOUT_MS / 1000} s`);
      Atomics.wait(signal, 0, 0, left);
    }
  }

  function drain() { while (deferred.length) handle(deferred.shift()); }

  return {
    call, callSync,
    notify: (method, params) => send({ jsonrpc: '2.0', method, params }),
    on(method, fn, { sync = false } = {}) { handlers.set(method, fn); if (sync) reentrant.add(method); },
  };
}

module.exports = { connect };
