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
