// Quello che in Kelbo 3 è diverso per scelta da Kelbo 2: il ponte MCP (`kelbo mcp`) e la riga di
// comando delle estensioni (`kelbo ext`) sono l'eseguibile stesso. Con il testkit e l'SDK MCP del
// checkout di Kelbo 2 (KELBO2), contro l'eseguibile di KELBO_SERVER: scripts/kelbo2-tests.sh
const { test, before, after } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const path = require('path');
const { execFile, execFileSync, spawnSync } = require('child_process');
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

// ---- aggiornamento di Kelbo dalle release (al posto del checkout git di Kelbo 2) ----
const http = require('http');
const crypto = require('crypto');
const { spawn } = require('child_process');

// Kelbo copiato in una cartella "installata da una release" (file RELEASE accanto)
function startApp(dir, env) {
  return new Promise((resolve, reject) => {
    const child = spawn(path.join(dir, 'kelbo'), ['--headless'], { env: { PATH: process.env.PATH, ...env }, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '';
    const timer = setTimeout(() => reject(new Error(`Kelbo non partito: ${out}`)), 20000);
    child.stdout.on('data', d => { out += d; if (/Estensioni:/.test(out)) { clearTimeout(timer); resolve(child); } });
    child.stderr.on('data', d => { out += d; });
    child.on('exit', c => { clearTimeout(timer); reject(new Error(`Kelbo uscito (${c}): ${out}`)); });
  });
}
async function call(port, method, url, body) {
  const r = await fetch(`http://127.0.0.1:${port}${url}`, { method, headers: body === undefined ? {} : { 'Content-Type': 'application/json' }, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await r.text();
  if (/^data: /.test(text)) return { status: r.status, events: text.split('\n\n').filter(Boolean).map(p => JSON.parse(p.replace(/^data: /, ''))) };
  return { status: r.status, json: text ? JSON.parse(text) : null };
}
const pidsIn = dir => fs.readdirSync('/proc').filter(p => /^\d+$/.test(p)).filter(p => {
  try { return fs.readlinkSync(`/proc/${p}/exe`).startsWith(dir); } catch { return false; }
}).map(Number);

test('aggiornamento dalle release: controllo, novità, checksum, sostituzione, ritorno indietro, riavvio', { skip: process.platform !== 'linux' }, async () => {
  const port = await freePort();
  const home = tmpDir('rs-upd-home-');
  const base = { KELBO_PORT: String(port), KELBO_CONFIG: path.join(home, 'config.json'), KELBO_HOME: home, HOME: home };
  // compilato in locale (niente RELEASE): nessun aggiornamento, e il target da usare
  const local = path.join(tmpDir('rs-upd-local-'));
  fs.copyFileSync(EXE, path.join(local, 'kelbo')); fs.chmodSync(path.join(local, 'kelbo'), 0o755);
  let child = await startApp(local, base);
  let info = (await call(port, 'GET', '/api/core/update')).json;
  const { target } = info.install;
  const current = info.current;
  assert.equal(info.install.release, false);
  assert.equal((await call(port, 'POST', '/api/core/update/check', {})).json.error, 'not_release');
  assert.equal((await call(port, 'POST', '/api/core/update', {})).events.at(-1).data.code, 'core.update_not_release');
  child.kill(); await new Promise(r => child.once('exit', r));

  // archivio della 3.9.0 per questo target
  const tag = 'v3.9.0', name = `kelbo-${tag}-${target}`;
  const work = tmpDir('rs-upd-rel-');
  fs.mkdirSync(path.join(work, name, 'extensions'), { recursive: true });
  fs.copyFileSync(EXE, path.join(work, name, 'kelbo'));
  fs.writeFileSync(path.join(work, name, 'RELEASE'), JSON.stringify({ version: '3.9.0', target }));
  fs.writeFileSync(path.join(work, name, 'extensions', 'nuova.txt'), 'x');
  fs.writeFileSync(path.join(work, name, 'kelbo-window'), 'finestra 3.9.0'); // la finestra su Linux
  execFileSync('tar', ['-czf', `${name}.tar.gz`, name], { cwd: work });
  const archive = fs.readFileSync(path.join(work, `${name}.tar.gz`));
  let sums = `${'0'.repeat(64)}  ${name}.tar.gz\n`;
  const gh = http.createServer((req, res) => {
    const at = `http://127.0.0.1:${gh.address().port}`;
    if (req.url.startsWith('/releases?')) {
      res.setHeader('Content-Type', 'application/json');
      return res.end(JSON.stringify([
        { tag_name: 'v9.0.0', draft: true, prerelease: false, body: 'bozza', assets: [] },
        { tag_name: 'v3.9.1x', draft: false, prerelease: false, body: '', assets: [] },
        { tag_name: tag, draft: false, prerelease: false, body: '- novità della 3.9', published_at: '2027-01-02T10:00:00Z',
          assets: [{ name: `${name}.tar.gz`, browser_download_url: `${at}/a/${name}.tar.gz` }, { name: 'SHA256SUMS', browser_download_url: `${at}/a/SHA256SUMS` }] },
      ]));
    }
    if (req.url === `/a/${name}.tar.gz`) return res.end(archive);
    if (req.url === '/a/SHA256SUMS') return res.end(sums);
    res.statusCode = 404; res.end();
  });
  await new Promise(r => gh.listen(0, '127.0.0.1', r));
  const app = tmpDir('rs-upd-app-');
  try {
    fs.copyFileSync(EXE, path.join(app, 'kelbo')); fs.chmodSync(path.join(app, 'kelbo'), 0o755);
    fs.writeFileSync(path.join(app, 'RELEASE'), JSON.stringify({ version: current, target }));
    fs.mkdirSync(path.join(app, 'extensions'));
    fs.writeFileSync(path.join(app, 'extensions', 'vecchia.txt'), 'x');
    fs.writeFileSync(path.join(app, 'altro.txt'), 'resta');
    const env = { ...base, KELBO_UPDATE_URL: `http://127.0.0.1:${gh.address().port}` };
    child = await startApp(app, env);
    info = (await call(port, 'POST', '/api/core/update/check', {})).json;
    assert.equal(info.install.release, true);
    assert.equal(info.available, true);
    assert.equal(info.latest, '3.9.0');
    assert.equal(info.tag, tag);
    assert.equal(info.restart.managed, true);
    const c = (await call(port, 'GET', `/api/core/update/changelog?tag=${tag}`)).json;
    assert.equal(c.changelog, '## [3.9.0] - 2027-01-02\n\n- novità della 3.9');
    assert.equal((await call(port, 'GET', '/api/core/update/changelog?tag=master')).json.code, 'core.update_tag_invalid');

    // checksum sbagliato: rifiutato, niente toccato
    let r = await call(port, 'POST', '/api/core/update', { tag });
    assert.deepEqual(r.events.filter(e => e.type === 'step').map(e => e.data.key), ['check', 'fetch', 'verify']);
    assert.equal(r.events.at(-1).data.code, 'core.update_checksum');
    assert.equal(JSON.parse(fs.readFileSync(path.join(app, 'RELEASE'))).version, current);

    sums = `${crypto.createHash('sha256').update(archive).digest('hex')}  ${name}.tar.gz\n`;
    r = await call(port, 'POST', '/api/core/update', { tag });
    assert.deepEqual(r.events.filter(e => e.type === 'step').map(e => e.data.key), ['check', 'fetch', 'verify', 'extract', 'install']);
    assert.deepEqual(r.events.at(-1), { type: 'done', data: { from: current, to: '3.9.0', tag, restart: info.restart } });
    assert.equal(JSON.parse(fs.readFileSync(path.join(app, 'RELEASE'))).version, '3.9.0');
    assert.ok(fs.existsSync(path.join(app, 'extensions', 'nuova.txt')));
    assert.ok(!fs.existsSync(path.join(app, 'extensions', 'vecchia.txt')));
    assert.equal(fs.readFileSync(path.join(app, 'altro.txt'), 'utf8'), 'resta');
    assert.equal(fs.readFileSync(path.join(app, 'kelbo-window'), 'utf8'), 'finestra 3.9.0');
    assert.ok(!fs.existsSync(path.join(app, '.staging')));
    assert.equal((await call(port, 'GET', '/api/core/update')).json.previous, current);
    assert.equal(JSON.parse(fs.readFileSync(path.join(home, 'self-update.json'))).previous.version, current);

    // ritorno alla versione di prima
    r = await call(port, 'POST', '/api/core/update/rollback', {});
    assert.deepEqual(r.events.at(-1), { type: 'done', data: { from: current, to: current, restart: info.restart } });
    assert.equal(JSON.parse(fs.readFileSync(path.join(app, 'RELEASE'))).version, current);
    assert.ok(fs.existsSync(path.join(app, 'extensions', 'vecchia.txt')));
    assert.ok(!fs.existsSync(path.join(app, 'kelbo-window'))); // la versione di prima non l'aveva
    assert.equal((await call(port, 'GET', '/api/core/update')).json.previous, null);
    assert.equal((await call(port, 'POST', '/api/core/update/rollback', {})).events.at(-1).data.code, 'core.update_no_previous');

    // riavvio: questo Kelbo esce, uno nuovo (stessi argomenti) riprende la porta
    assert.deepEqual((await call(port, 'POST', '/api/core/update/restart', {})).json, { restarting: true, name: 'kelbo' });
    await new Promise(res => child.once('exit', res));
    let again = null;
    for (let i = 0; i < 80 && !again; i++) {
      await new Promise(res => setTimeout(res, 250));
      again = await call(port, 'GET', '/api/core/system').catch(() => null);
    }
    assert.equal(again?.json.version, current);
  } finally {
    if (child.exitCode === null) child.kill();
    for (const pid of pidsIn(app)) try { process.kill(pid); } catch { /* già uscito */ }
    gh.close();
  }
});

test('kelbo service print: unità systemd con questo eseguibile e le variabili di adesso', { skip: process.platform !== 'linux' }, () => {
  const home = tmpDir('rs-svc-');
  const out = execFileSync(EXE, ['service', 'print'], { env: { PATH: process.env.PATH, HOME: home, KELBO_PORT: '3999' }, encoding: 'utf8' });
  assert.match(out, new RegExp(`ExecStart="${fs.realpathSync(EXE).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}" --service`));
  assert.match(out, /Environment="KELBO_PORT=3999"/);
  assert.match(out, /Restart=always/);
  // PATH e shell del terminale: systemd e launchd partono senza
  assert.match(out, new RegExp(`Environment="PATH=${process.env.PATH.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}"`));
  assert.equal(fs.existsSync(path.join(home, '.config')), false);
});

test('primo avvio accanto a Kelbo 2: config.json di ~/kelbo copiato in ~/.kelbo3, quello di Kelbo 2 non toccato', { skip: process.platform === 'win32' }, async () => {
  const home = tmpDir('rs-adopt-');
  fs.mkdirSync(path.join(home, 'kelbo'));
  const old = { projects: [{ id: 'p', label: 'P', path: home }] };
  fs.writeFileSync(path.join(home, 'kelbo', 'config.json'), JSON.stringify(old));
  const port = await freePort();
  const child = await startApp(path.dirname(EXE), { KELBO_PORT: String(port), HOME: home });
  try {
    const copied = path.join(home, '.kelbo3', 'config.json');
    assert.ok(fs.existsSync(copied));
    assert.deepEqual((await call(port, 'GET', '/api/core/projects')).json.projects.map(p => p.id), ['p']);
    assert.deepEqual(JSON.parse(fs.readFileSync(path.join(home, 'kelbo', 'config.json'))), old);
  } finally { child.kill(); await new Promise(r => child.once('exit', r)); }
  // al secondo avvio non si ricopia: ~/.kelbo3/config.json è suo
  fs.writeFileSync(path.join(home, 'kelbo', 'config.json'), JSON.stringify({ projects: [] }));
  const again = await startApp(path.dirname(EXE), { KELBO_PORT: String(port), HOME: home });
  try {
    assert.deepEqual((await call(port, 'GET', '/api/core/projects')).json.projects.map(p => p.id), ['p']);
  } finally { again.kill(); await new Promise(r => again.once('exit', r)); }
});

test('primo avvio: ~/.kelbo copiata in ~/.kelbo3 senza le estensioni installate, ~/.kelbo non toccata', { skip: process.platform === 'win32' }, async () => {
  const home = tmpDir('rs-home3-');
  const k2 = path.join(home, '.kelbo');
  fs.mkdirSync(path.join(k2, 'extensions', 'notes'), { recursive: true });
  fs.writeFileSync(path.join(k2, 'extensions', 'notes', 'setting.json'), '{}');
  fs.writeFileSync(path.join(k2, 'extensions.lock.json'), '{"extensions":{}}');
  fs.mkdirSync(path.join(k2, 'backups'));
  fs.mkdirSync(path.join(k2, 'data', 'x'), { recursive: true });
  fs.writeFileSync(path.join(k2, 'data', 'x', 'f.txt'), 'dati');
  const config = { projects: [{ id: 'q', label: 'Q', path: home }] };
  fs.writeFileSync(path.join(k2, 'config.json'), JSON.stringify(config));
  // l'installazione mette app prima del primo avvio: la copia si fa lo stesso
  fs.mkdirSync(path.join(home, '.kelbo3', 'app'), { recursive: true });
  const before = JSON.stringify(fs.readdirSync(k2).sort());
  const port = await freePort();
  const child = await startApp(path.dirname(EXE), { KELBO_PORT: String(port), HOME: home });
  try {
    const k3 = path.join(home, '.kelbo3');
    assert.deepEqual((await call(port, 'GET', '/api/core/projects')).json.projects.map(p => p.id), ['q']);
    assert.equal(fs.readFileSync(path.join(k3, 'data', 'x', 'f.txt'), 'utf8'), 'dati');
    assert.ok(fs.existsSync(path.join(k3, 'app')));
    for (const f of ['extensions.lock.json', 'backups']) assert.equal(fs.existsSync(path.join(k3, f)), false, f);
    assert.equal(fs.existsSync(path.join(k3, 'extensions', 'notes')), false);
    assert.equal(fs.readFileSync(path.join(k3, '.from-kelbo2'), 'utf8').trim(), k2);
    // ~/.kelbo com'era
    assert.equal(JSON.stringify(fs.readdirSync(k2).sort()), before);
    assert.deepEqual(JSON.parse(fs.readFileSync(path.join(k2, 'config.json'))), config);
  } finally { child.kill(); await new Promise(r => child.once('exit', r)); }
});

const portOpen = port => new Promise(resolve => {
  const s = require('net').connect({ host: '127.0.0.1', port }, () => { s.destroy(); resolve(true); });
  s.on('error', () => resolve(false));
});

test('kelbo open: solo la finestra su un Kelbo già attivo, mai un server', async () => {
  const port = await freePort();
  const run = args => spawnSync(EXE, ['open', ...args], { env: { PATH: process.env.PATH, HOME: tmpDir('rs-open-'), KELBO_PORT: String(port) }, encoding: 'utf8' });
  // nessun Kelbo sulla porta: errore, e sulla porta non parte niente
  let r = run([]);
  assert.equal(r.status, 1, r.stderr);
  assert.match(r.stderr, new RegExp(`nessun Kelbo su http://127\\.0\\.0\\.1:${port}/`));
  assert.equal(await portOpen(port), false);
  r = run(['--port', '0']);
  assert.equal(r.status, 2);
  assert.match(r.stderr, /porta non valida/);
  assert.equal(run(['--altro']).status, 2);
});

// ---- estensioni in Rust compilate nel core ----

test('backend nativo: solo per le incluse con il codice compilato e i gestori che esistono', async () => {
  const routes = [{ method: 'GET', path: '/projects', handler: 'projects' }];
  const native = (code, r = routes) => ({ 'setting.json': manifest(code, { devdock: '^2.0', backend: { native: true, routes: r } }) });
  const state = async (srv, code) => (await srv.request('GET', '/api/core/extensions')).json.find(e => e.code === code);

  // inclusa con il codice compilato: le rotte rispondono nel processo
  let dir = tmpDir();
  writeExtension(dir, 'env', native('env'));
  writeExtension(dir, 'sconosciuta', native('sconosciuta'));
  let srv = await startServer({ projects: [] }, { extensions: dir });
  try {
    assert.equal((await state(srv, 'env')).state, 'ok');
    const r = await srv.request('GET', '/api/ext/env/projects');
    assert.equal(r.status, 200, r.text);
    assert.deepEqual(r.json, []);
    assert.equal((await srv.request('GET', '/api/ext/env/nulla')).status, 404);
    const u = await state(srv, 'sconosciuta');
    assert.equal(u.state, 'disabled');
    assert.match(u.error, /backend nativo non presente/);
  } finally { srv.stop(); }

  // un gestore del manifest che il codice compilato non ha
  dir = tmpDir();
  writeExtension(dir, 'env', native('env', [...routes, { method: 'GET', path: '/x', handler: 'inesistente' }]));
  srv = await startServer({ projects: [] }, { extensions: dir });
  try {
    assert.match((await state(srv, 'env')).error, /gestori mancanti: inesistente/);
  } finally { srv.stop(); }

  // installata: non prende il codice compilato di un'inclusa
  const inst = tmpDir();
  writeExtension(inst, 'env', native('env'));
  srv = await startServer({ projects: [] }, { extensions: null, install: [path.join(inst, 'env')] });
  try {
    const e = await state(srv, 'env');
    assert.equal(e.state, 'disabled');
    assert.match(e.error, /solo per le estensioni incluse/);
    assert.equal((await srv.request('GET', '/api/ext/env/projects')).status, 404);
  } finally { srv.stop(); }
});

test('backend nativo: servizi per le estensioni JavaScript, sezioni di config e trasporti', async () => {
  const dir = tmpDir();
  writeExtension(dir, 'tunnels', {
    'setting.json': manifest('tunnels', {
      devdock: '^2.0', config: ['groups', 'servers'],
      backend: { native: true, routes: [{ method: 'GET', path: '/state', handler: 'state' }, { method: 'POST', path: '/tunnels', handler: 'startTunnel' }] },
    }),
    'i18n/it.json': JSON.stringify({ 'errors.server_not_found': 'Server non trovato: {key}', 'errors.log_starting': 'Avvio con {transport} [pid {pid}]' }),
  });
  const inst = tmpDir();
  writeExtension(inst, 'usa', {
    'setting.json': manifest('usa', {
      devdock: '^2.0', dependencies: [{ code: 'tunnels', required: false }],
      provides: [{ capability: 'tunnel-transport', id: 'finto', title: 'Finto', handler: 'finto' }],
      backend: { module: 'server.js', routes: [{ method: 'POST', path: '/call', handler: 'call' }] },
    }),
    'server.js': `module.exports = ctx => { const t = ctx.require('tunnels'); return { handlers: {
      async call(req, res) { try { res.json({ out: await t[req.body.fn](...req.body.args) }); }
        catch (e) { res.json({ message: e.message, status: e.status ?? null, code: e.code ?? null }); } },
    }, providers: { finto: {
      fields: () => [], validate: p => p, describe: () => 'finto',
      start(params, port, cb) { setImmediate(() => { cb.onOutput('ciao ' + port); cb.onReady(); }); return { pid: 77, stop() { setImmediate(() => cb.onExit(0)); } }; },
    } } }; };`,
  });
  const cfg = { projects: [], groups: [], servers: [
    { key: 's', label: 'S', port: 45981, remote: 'h.invalid:1', alias: 'kelbo.invalid' },
    { key: 'f', label: 'F', port: 45982, transport: 'finto', params: {} },
  ] };
  const srv = await startServer(cfg, { extensions: dir, install: [path.join(inst, 'usa')] });
  try {
    const call = async (fn, ...args) => (await srv.request('POST', '/api/ext/usa/call', { body: { fn, args } })).json;
    // servizi sincroni e asincroni del codice in Rust, errori come ctx.error di Kelbo 2
    assert.deepEqual(await call('getServer', 's'), { out: cfg.servers[0] });
    assert.deepEqual(await call('getServer', 'nope'), { out: null });
    assert.deepEqual(await call('ensureTunnel', 'nope'), { message: 'Server non trovato: nope', status: 400, code: 'tunnels.server_not_found' });
    assert.deepEqual(await call('activeTunnels'), { out: [] });
    // trasporto di un'estensione JavaScript avviato dal codice in Rust: pid, output e pronto
    const r = await srv.request('POST', '/api/ext/tunnels/tunnels', { body: { serverKey: 'f' } });
    assert.equal(r.status, 200, r.text);
    assert.equal(r.json.pid, 77);
    assert.deepEqual((await call('activeTunnels')).out.map(t => t.pid), [77]);
    assert.deepEqual(await call('stopTunnel', r.json.id, { force: true }), { out: true });
    assert.deepEqual(await call('activeTunnels'), { out: [] });
    // sezioni di config del codice in Rust nell'import, con gli stessi errori di Kelbo 2
    const imp = await srv.request('POST', '/api/core/config/import', { body: { mode: 'replace', config: { servers: 5 } } });
    assert.equal(imp.status, 400);
    assert.equal(imp.json.code, 'core.section_invalid');
    assert.deepEqual(imp.json.params, { section: 'groups', error: '(cfg.servers || []).map is not a function' });
  } finally { srv.stop(); }
});

// ---- estensioni installate in Rust (M7.2): l'eseguibile scaricato dalla release del tag ----
test('installazione: eseguibile dalla release del tag, controllato con SHA256SUMS', async () => {
  const http = require('http');
  const repo = tmpDir('rs-bin-repo-');
  git(repo, 'init', '-q', '-b', 'main');
  const rel = (code, version) => {
    writeExtension(repo, code, {
      'setting.json': manifest(code, { version, kelbo: '>=3', kelbo3: '>=3.0.0-alpha.1', backend: { executable: code, routes: [{ method: 'GET', path: '/x', handler: 'x' }] } }),
    });
    git(repo, 'add', '-A'); git(repo, 'commit', '-qm', `${code} ${version}`); git(repo, 'tag', `${code}@${version}`);
  };
  rel('binok', '1.0.0'); rel('binbad', '1.0.0'); rel('binnone', '1.0.0');
  const port0 = await freePort();
  const target = (await (async () => { const s = await startServer({ projects: [] }, { extensions: null }); try { return (await s.request('GET', '/api/core/update')).json.install.target; } finally { await s.stop(); } })());
  const exe = n => (target.includes('windows') ? `${n}-${target}.exe` : `${n}-${target}`);
  const bytes = Buffer.from('non un vero eseguibile\n');
  const sha = require('crypto').createHash('sha256').update(bytes).digest('hex');
  const seen = [];
  const assets = http.createServer((req, res) => {
    seen.push(decodeURIComponent(req.url));
    const [, tag, file] = decodeURIComponent(req.url).split('/');
    if (file === 'SHA256SUMS') { res.end(tag === 'binok@1.0.0' ? `${sha}  ${exe('binok')}\n` : tag === 'binbad@1.0.0' ? `${'0'.repeat(64)}  ${exe('binbad')}\n` : `${sha}  altro\n`); return; }
    if (file === exe('binok') || file === exe('binbad')) { res.end(bytes); return; }
    res.writeHead(404); res.end();
  });
  await new Promise(r => assets.listen(port0, '127.0.0.1', r));
  const srv = await startServer({ projects: [] }, { extensions: null, env: { KELBO_EXT_ASSETS_URL: `http://127.0.0.1:${port0}/` } });
  try {
    const install = async code => {
      const p = await srv.request('POST', '/api/core/extensions-admin/preview', { body: { source: repo, folder: code } });
      assert.equal(p.status, 200, p.text);
      assert.equal(p.json.compatible, true, 'kelbo3 confrontato con la versione di Kelbo 3');
      return (await srv.request('POST', '/api/core/extensions-admin/install', { body: { id: p.json.id } })).events;
    };
    let ev = await install('binok');
    assert.ok(ev.some(e => e.type === 'step' && e.data.key === 'binary'), JSON.stringify(ev));
    assert.ok(ev.find(e => e.type === 'done'), JSON.stringify(ev.at(-1)));
    const file = path.join(srv.home, 'extensions', 'binok', 'bin', target.includes('windows') ? 'binok.exe' : 'binok');
    assert.deepEqual(fs.readFileSync(file), bytes);
    if (process.platform !== 'win32') assert.equal(fs.statSync(file).mode & 0o777, 0o755);
    assert.ok(seen.includes(`/binok@1.0.0/${exe('binok')}`), seen.join(' '));

    ev = await install('binbad');
    assert.equal(ev.at(-1).data.code, 'core.ext_binary_failed', JSON.stringify(ev.at(-1)));
    assert.match(ev.at(-1).data.error, /checksum/);
    ev = await install('binnone');
    assert.equal(ev.at(-1).data.code, 'core.ext_binary_unavailable', JSON.stringify(ev.at(-1)));
    for (const c of ['binbad', 'binnone']) assert.equal(fs.existsSync(path.join(srv.home, 'extensions', c)), false, `${c} non installata`);
  } finally {
    await srv.stop(); assets.close();
  }
});

test('catalogo ufficiale di Kelbo 3 (extensions-rs): quelli di Kelbo 2 nella lista salvata diventano quello, una volta sola', async () => {
  const srv = await startServer({ projects: [] }, { extensions: null });
  try {
    const official = 'https://raw.githubusercontent.com/kelbodev/extensions-rs/main/index.json';
    const kelbo2 = 'https://raw.githubusercontent.com/kelbodev/kelbo-extensions/main/index.json';
    const legacy = 'https://raw.githubusercontent.com/codo82/devdock-extensions/main/index.json';
    const r = await srv.request('PUT', '/api/core/extensions-admin/catalogs', { body: { catalogs: [kelbo2, 'http://127.0.0.1:1/x.json', legacy] } });
    assert.deepEqual(r.json.catalogs, [official, 'http://127.0.0.1:1/x.json']);
  } finally { await srv.stop(); }
});
