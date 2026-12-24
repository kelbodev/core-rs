// Server-Sent Events: apre la risposta in streaming e restituisce send(type, data, id)
// Ogni HEARTBEAT_MS un commento ": ping" tiene viva la connessione quando non c'è output
// (antivirus, proxy e sistemi che chiudono le connessioni inattive) e scopre i client spariti.
// id (facoltativo) diventa l'"id:" dell'evento: riconnettendosi, EventSource lo rimanda
// nell'header Last-Event-ID e lo stream può riprendere da lì.
const HEARTBEAT_MS = 15000;

function openSse(res, { heartbeat = HEARTBEAT_MS } = {}) {
  res.setHeader('Content-Type', 'text/event-stream');
  res.setHeader('Cache-Control', 'no-cache');
  res.setHeader('Connection', 'keep-alive');
  res.flushHeaders();
  const timer = heartbeat > 0 ? setInterval(() => { if (!res.writableEnded) res.write(': ping\n\n'); }, heartbeat) : null;
  timer?.unref?.();
  res.on('close', () => clearInterval(timer));
  const send = (type, data, id) => {
    if (res.writableEnded) return;
    const idLine = id != null && /^[\w.-]{1,64}$/.test(String(id)) ? `id: ${id}\n` : '';
    res.write(`${idLine}data: ${JSON.stringify({ type, data })}\n\n`);
  };
  send.end = () => { clearInterval(timer); if (!res.writableEnded) res.end(); };
  return send;
}

module.exports = { openSse, HEARTBEAT_MS };
