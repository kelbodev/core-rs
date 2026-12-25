// Fa girare i test di Kelbo 2 contro Kelbo 3: con `node --require` sostituisce l'avvio di
// server.js (lib/testkit.js) con l'eseguibile indicato da KELBO_SERVER, in modalità --headless.
// Il resto dei test resta com'è: parlano con il server solo via HTTP.
const cp = require('child_process');
const path = require('path');

const server = process.env.KELBO_SERVER;
if (!server) throw new Error('KELBO_SERVER: percorso dell\'eseguibile kelbo');
const spawn = cp.spawn;
cp.spawn = function (command, args, options) {
  if (command === process.execPath && Array.isArray(args) && args.length === 1 && path.basename(args[0]) === 'server.js') {
    return spawn.call(this, server, ['--headless'], options);
  }
  return spawn.apply(this, arguments);
};

// Test di Kelbo 2 di ciò che in Kelbo 3 è diverso per scelta: saltati con il motivo (la versione di
// Kelbo 3 è in tests/kelbo2/kelbo3.test.js)
const DIFFERENT = {
  'catalogo ufficiale di prima del passaggio a Kelbo: nella lista salvata diventa quello nuovo':
    'Kelbo 3 ha il suo catalogo ufficiale (extensions-rs): i cataloghi ufficiali di Kelbo 2 diventano quello',
};
const Module = require('module');
const load = Module._load;
let wrapped = null;
Module._load = function (request, ...rest) {
  const m = load.call(this, request, ...rest);
  if (request !== 'node:test' && request !== 'test') return m;
  if (!wrapped) {
    wrapped = function (name, ...args) {
      if (typeof name === 'string' && DIFFERENT[name]) return m(name, { skip: DIFFERENT[name] }, () => {});
      return m.call(this, name, ...args);
    };
    Object.assign(wrapped, m);
    wrapped.test = wrapped;
  }
  return wrapped;
};
