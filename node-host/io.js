// Worker di node-host: tiene la connessione con il core (TCP su 127.0.0.1, un messaggio
// JSON-RPC per riga). Ogni riga arrivata va al thread principale sulla porta e sveglia un
// eventuale Atomics.wait (le chiamate sincrone di ctx); le righe del thread principale vanno al core.
const net = require('net');
const { workerData } = require('worker_threads');

const { port, flag, rpcPort, secret } = workerData;
const signal = new Int32Array(flag);

const wake = () => { Atomics.store(signal, 0, 1); Atomics.notify(signal, 0); };

const socket = net.connect(rpcPort, '127.0.0.1');
socket.setNoDelay(true);
socket.write(JSON.stringify({ jsonrpc: '2.0', method: 'host.hello', params: { secret, pid: process.pid } }) + '\n');

let buffer = '';
socket.on('data', chunk => {
  buffer += chunk.toString('utf8');
  let i;
  while ((i = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, i);
    buffer = buffer.slice(i + 1);
    if (line.trim()) { port.postMessage(line); wake(); }
  }
});
// il core se ne è andato: node-host non ha più ragione di esistere
const gone = () => { port.postMessage(JSON.stringify({ jsonrpc: '2.0', method: 'host.lost' })); wake(); };
socket.on('close', gone);
socket.on('error', () => {});

port.on('message', line => socket.write(line + '\n'));
