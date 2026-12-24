// Quello che in Kelbo 3 è diverso per scelta da Kelbo 2: il ponte MCP (`kelbo mcp`) e la riga di
// comando delle estensioni (`kelbo ext`) sono l'eseguibile stesso. Con il testkit e l'SDK MCP del
// checkout di Kelbo 2 (KELBO2), contro l'eseguibile di KELBO_SERVER: scripts/kelbo2-tests.sh
const { test, before, after } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const { execFile, execFileSync } = require('child_process');
const K2 = process.env.KELBO2;
const EXE = process.env.KELBO_SERVER;
const k2 = m => require(require.resolve(m, { paths: [K2] }));
const { startServer, tmpDir, git, writeExtension, manifest, freePort } = require(path.join(K2, 'lib/testkit'));
const { sampleExtensions } = require(path.join(K2, 'tests/fixtures'));
const { Client } = k2('@modelcontextprotocol/sdk/client/index.js');
const { StdioClientTransport } = k2('@modelcontextprotocol/sdk/client/stdio.js');

// ---- ponte MCP: kelbo mcp ----
let mcpSrv;
before(async () => { mcpSrv = await startServer({ projects: [], items: [{ id: 'i1' }] }, { extensions: sampleExtensions() }); });
after(() => mcpSrv?.stop());

async function connect(env) {
  const client = new Client({ name: 'bridge-test', version: '1.0.0' });
  const stderr = [];
  const transport = new StdioClientTransport({ command: EXE, args: ['mcp'], env: { PATH: process.env.PATH, ...env }, stderr: 'pipe' });
  transport.stderr?.on('data', d => stderr.push(String(d)));
  await client.connect(transport);
  return { client, stderr };
}

test('il client stdio vede gli strumenti e li chiama; il token rigenerato è riletto', async () => {
  const { client } = await connect({ KELBO_PORT: String(mcpSrv.port), KELBO_CONFIG: mcpSrv.configPath });
  try {
    assert.equal(client.getServerVersion().name, 'kelbo');
    const names = (await client.listTools()).tools.map(t => t.name);
    assert.ok(names.includes('sample_items'));
    let r = await client.callTool({ name: 'sample_items', arguments: {} });
    assert.deepEqual(r.structuredContent.items, [{ id: 'i1' }]);
    // token rigenerato mentre il ponte è attivo: riletto alla richiesta successiva
    await mcpSrv.request('POST', '/api/core/mcp/token');
    r = await client.callTool({ name: 'sample_items', arguments: {} });
    assert.deepEqual(r.structuredContent.items, [{ id: 'i1' }]);
  } finally { await client.close(); }
});

test('la configurazione proposta per Claude Desktop usa il ponte, senza token', async () => {
  const r = (await mcpSrv.request('GET', '/api/core/mcp')).json;
  assert.equal(r.bridge.command, EXE);
  assert.deepEqual(r.bridge.args, ['mcp']);
  assert.deepEqual(r.bridge.env, { KELBO_PORT: String(mcpSrv.port), KELBO_CONFIG: mcpSrv.configPath });
  assert.doesNotMatch(JSON.stringify(r.bridge), new RegExp(r.token));
});

test('Kelbo spento o token di un\'altra istanza: errore chiaro al client', async () => {
  const port = await freePort();
  // l'inizializzazione stessa fallisce con il messaggio del ponte
  await assert.rejects(async () => {
    const c = new Client({ name: 'bridge-test', version: '1.0.0' });
    await c.connect(new StdioClientTransport({ command: EXE, args: ['mcp'], env: { PATH: process.env.PATH, KELBO_PORT: String(port), KELBO_CONFIG: mcpSrv.configPath } }));
  }, new RegExp(`Kelbo non è in esecuzione su http://127\\.0\\.0\\.1:${port}`));
  await assert.rejects(async () => {
    const c = new Client({ name: 'bridge-test', version: '1.0.0' });
    await c.connect(new StdioClientTransport({ command: EXE, args: ['mcp'], env: { PATH: process.env.PATH, DEVDOCK_PORT: String(mcpSrv.port), DEVDOCK_CONFIG: path.join(tmpDir(), 'config.json') } }));
  }, /ha rifiutato il token/);
});

// ---- riga di comando: kelbo ext ----

function repo() {
  const dir = path.join(tmpDir('rs-cli-repo-'), 'tools'); fs.mkdirSync(dir, { recursive: true });
  git(dir, 'init', '-q', '-b', 'main');
  for (const v of ['1.0.0', '1.2.0']) {
    writeExtension(path.join(dir, 'tools'), 'greet', { 'setting.json': manifest('greet', { version: v, devdock: '^2.0', backend: { module: 'server.js', routes: [{ method: 'GET', path: '/hi', handler: 'hi' }] } }), 'server.js': `module.exports = () => ({ handlers: { hi: (q, r) => r.json({ v: '${v}' }) } });` });
    git(dir, 'add', '-A'); git(dir, 'commit', '-qm', v); git(dir, 'tag', `greet@${v}`);
  }
  return dir;
}
test('kelbo ext senza Kelbo in esecuzione', () => {
  const r = repo();
  const home = tmpDir('rs-cli-home-');
  const env = { ...process.env, KELBO_HOME: home, KELBO_PORT: '1', KELBO_CONFIG: path.join(home, 'config.json') };
  fs.writeFileSync(env.KELBO_CONFIG, '{"projects":[]}');
  const cli = (...a) => execFileSync(EXE, ['ext', ...a], { env, encoding: 'utf8' });
  assert.match(cli('install', r, '--path', 'tools/greet', '--yes'), /greet 1\.2\.0 installata: vale dal prossimo avvio di Kelbo/);
  assert.ok(fs.existsSync(path.join(home, 'extensions', 'greet', 'setting.json')));
  assert.match(cli('list'), /greet\s+1\.2\.0\s+installed/);
  assert.match(cli('check'), /greet\s+1\.2\.0 aggiornata/);
  assert.match(cli('remove', 'greet', '--yes'), /greet rimossa/);
  assert.equal(fs.existsSync(path.join(home, 'extensions', 'greet')), false);
});
test('kelbo ext con Kelbo in esecuzione: caricata subito', async () => {
  const r = repo();
  const srv = await startServer({ projects: [] }, { extensions: null });
  try {
    const env = { ...process.env, KELBO_HOME: srv.home, KELBO_PORT: String(srv.port), KELBO_CONFIG: srv.configPath };
    const cli = (...a) => new Promise((ok, ko) => execFile(EXE, ['ext', ...a], { env, encoding: 'utf8' }, (e, out, err) => e ? ko(new Error(err || e.message)) : ok(out)));
    assert.match(await cli('install', r, '--path', 'tools/greet', '--tag', 'greet@1.0.0', '--yes'), /greet 1\.0\.0 installata e caricata/);
    assert.deepEqual((await srv.request('GET', '/api/ext/greet/hi')).json, { v: '1.0.0' });
    assert.match(await cli('check'), /greet\s+1\.0\.0 → 1\.2\.0/);
    assert.match(await cli('update', 'greet', '--yes'), /greet 1\.2\.0 installata e caricata/);
    assert.deepEqual((await srv.request('GET', '/api/ext/greet/hi')).json, { v: '1.2.0' });
    assert.match(await cli('list'), /greet\s+1\.2\.0\s+installed\s+ok/);
    assert.match(await cli('remove', 'greet', '--yes'), /greet rimossa\n/);
    assert.equal((await srv.request('GET', '/api/ext/greet/hi')).status, 404);
  } finally { await srv.stop(); }
});
