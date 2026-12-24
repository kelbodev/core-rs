// Confronto con Kelbo 2: la stessa sequenza di richieste a Kelbo 2 (node server.js, senza estensioni)
// config.json devono essere uguali (a parte id casuali, date e messaggi di errore di sistema)
const { spawn } = require('child_process');
const fs = require('fs'), os = require('os'), path = require('path'), http = require('http');

const work = fs.mkdtempSync(path.join(os.tmpdir(), 'kelbo-diff-'));
const mk = (rel, files = {}) => { const d = path.join(work, rel); fs.mkdirSync(d, { recursive: true }); for (const [n, c] of Object.entries(files)) { fs.mkdirSync(path.dirname(path.join(d, n)), { recursive: true }); fs.writeFileSync(path.join(d, n), c); } return d; };
const A = mk('ws/Città Nuova', { 'package.json': JSON.stringify({ name: '  shop-ui  ' }), '.git/HEAD': 'x' });
const B = mk('ws/beta', { '.env.local': 'A=1' });
mk('ws/.hidden', { 'package.json': '{}' }); mk('ws/node_modules/x', { 'package.json': '{}' }); mk('ws/vuota');
const C = mk('ws/Città Nuova/sub', { 'package.json': '{}' });

function start(kind, port, config) {
  const env = { ...process.env, KELBO_PORT: String(port), KELBO_CONFIG: config, KELBO_HOME: path.join(path.dirname(config), 'home'), KELBO_EXTENSIONS_DIR: path.join(work, 'none') };
  const p = kind === 2 ? spawn(process.execPath, [path.join(process.env.KELBO2, 'server.js')], { env }) : spawn(process.env.KELBO_SERVER, ['--headless'], { env });
  return new Promise((r, j) => { let out = ''; const on = d => { out += d; if (out.includes('Estensioni:')) r(p); }; p.stdout.on('data', on); p.stderr.on('data', on); setTimeout(() => j(new Error(out)), 8000); });
}
const send = (port, method, url, body, raw) => new Promise((resolve, reject) => {
  const data = raw ?? (body !== undefined ? JSON.stringify(body) : undefined);
  const r = http.request({ host: '127.0.0.1', port, method, path: url, headers: { Host: `127.0.0.1:${port}`, ...(data !== undefined ? { 'Content-Type': 'application/json' } : {}) } }, res => {
    let t = ''; res.on('data', d => t += d); res.on('end', () => { let j = null; try { j = JSON.parse(t); } catch {} resolve({ status: res.statusCode, json: j, disposition: res.headers['content-disposition'] }); });
  });
  r.on('error', reject); if (data !== undefined) r.write(data); r.end();
});

const steps = [
  ['GET', '/api/core/projects'],
  ['POST', '/api/core/folders', { label: '  Lavoro  ' }],
  ['POST', '/api/core/folders', { label: '   ' }],
  ['POST', '/api/core/projects', { id: 'shop', label: 'Shop', path: A, folder: '$F', traits: { add: ['node', 'node'], remove: ['git', 'node'] } }],
  ['POST', '/api/core/projects', { id: 'shop', label: 'Shop', path: A }],
  ['POST', '/api/core/projects', { id: 'b', label: 'B', path: 'rel/x' }],
  ['POST', '/api/core/projects', { id: 'b', label: 'B', path: path.join(work, 'manca') }],
  ['POST', '/api/core/projects', { id: 'b b', label: 'B', path: B }],
  ['POST', '/api/core/projects', { id: 'b', label: 'B', path: B, folder: 'nope' }],
  ['POST', '/api/core/projects', { id: 'b', label: 'B', path: B, traits: { add: ['Bad'] } }],
  ['POST', '/api/core/projects', { id: 'b', label: 'B', path: B, traits: {} }],
  ['POST', '/api/core/projects', { label: 'x' }],
  ['PUT', '/api/core/projects/b', { label: 'Beta', folder: '$F', extra: 1 }],
  ['PUT', '/api/core/projects/b', { folder: null, traits: { add: ['angular'] } }],
  ['PUT', '/api/core/projects/b', { traits: null, label: '' }],
  ['PUT', '/api/core/projects/nope', { label: 'x' }],
  ['GET', '/api/core/projects'],
  ['POST', '/api/core/projects/scan', { path: path.join(work, 'ws') }],
  ['POST', '/api/core/projects/scan', { path: 'x' }],
  ['POST', '/api/core/projects/import', { paths: [A, C, C + '/../sub/', 'rel', 5, path.join(work, 'ws/vuota')], folder: '$F' }],
  ['POST', '/api/core/projects/import', { paths: [] }],
  ['GET', '/api/core/projects/shop/links'],
  ['GET', '/api/core/projects/zzz/links'],
  ['PUT', '/api/core/folders/$F', { label: 'Rinominata' }],
  ['PUT', '/api/core/folders/zz', { label: 'x' }],
  ['DELETE', '/api/core/folders/$F'],
  ['DELETE', '/api/core/projects/sub'],
  ['GET', '/api/core/layout'],
  ['PUT', '/api/core/layout/tabs', { tabs: ['git', 'git', 'npm'] }],
  ['PUT', '/api/core/layout/tabs', { tabs: 'x' }],
  ['DELETE', '/api/core/layout/tabs'],
  ['PUT', '/api/core/layout/rail', { rail: [] }],
  ['PUT', '/api/core/layout/positions/git', { position: 'header' }],
  ['PUT', '/api/core/layout/theme', { id: 'th/dark-x', scheme: 'light', system: true }],
  ['PUT', '/api/core/layout/theme', { id: 'Bad' }],
  ['PUT', '/api/core/layout/theme', { system: false, scheme: 'dark' }],
  ['GET', '/api/core/layout'],
  ['GET', '/api/core/vault'],
  ['POST', '/api/core/vault/unlock', { password: 'x' }],
  ['POST', '/api/core/vault/settings', { lockAfterMinutes: 5 }],
  ['POST', '/api/core/vault/reset', { confirm: 'no' }],
  ['POST', '/api/core/vault/lock', {}],
  ['GET', '/api/core/config/sections'],
  ['GET', '/api/core/config/export'],
  ['GET', '/api/core/config/export?sections=projects,layout,nope&name=Bad!'],
  ['POST', '/api/core/config/import', { config: { projects: [{ id: 'imp', label: 'Imp', path: B, junk: 1 }], foo: 1 }, mode: 'merge' }],
  ['POST', '/api/core/config/import', { config: { layout: { tabs: ['a'], junk: 2, theme: { id: '' } } }, mode: 'replace' }],
  ['POST', '/api/core/config/import', { config: { foo: 1 }, mode: 'merge' }],
  ['POST', '/api/core/config/import', { config: [], mode: 'merge' }],
  ['POST', '/api/core/config/import', { config: { projects: [] }, mode: 'x' }],
  ['POST', '/api/core/config/import', { config: { projects: [{ id: 'q', label: 'Q', path: B, folder: 'none' }] }, mode: 'merge' }],
  ['POST', '/api/core/config/import', { config: { extensions: { disabled: ['a'], catalogs: ['https://x.invalid/i.json'] } }, mode: 'merge' }],
  ['POST', '/api/core/config/import', { config: { extensions: { disabled: ['a', 'b'] } }, mode: 'merge' }],
  ['POST', '/api/core/folders', null, '{bad'],
  ['POST', '/api/core/folders', null, '"x"'],
  ['GET', '/api/core/system'],
  ['GET', '/api/core/i18n/languages'],
];

async function run(kind) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), `kelbo-diff-${kind}-`));
  const config = path.join(dir, 'config.json');
  fs.writeFileSync(config, JSON.stringify({ projects: [] }, null, 2));
  const port = 3700 + kind * 50 + Math.floor(Math.random() * 40);
  const p = await start(kind, port, config);
  const out = [];
  let folder = null;
  for (const [m, u, b, raw] of steps) {
    const fix = v => JSON.parse(JSON.stringify(v ?? null).replaceAll('$F', folder));
    const r = await send(port, m, folder ? u.replace('$F', folder) : u, b === undefined ? undefined : fix(b), raw);
    if (u === '/api/core/folders' && r.json?.id && !folder) folder = r.json.id;
    out.push({ step: `${m} ${u}`, status: r.status, json: r.json, disposition: r.disposition });
  }
  const text = fs.readFileSync(config, 'utf8');
  p.kill();
  return { out, text, folder };
}

(async () => {
  const [k2, k3] = [await run(2), await run(3)];
  const norm = (s, folder) => s.replaceAll(folder, '$F').replace(/\d{4}-\d{2}-\d{2}/g, 'DATE');
  let diffs = 0;
  k2.out.forEach((a, i) => {
    const b = k3.out[i];
    const x = norm(JSON.stringify(a), k2.folder), y = norm(JSON.stringify(b), k3.folder);
    if (a.step.includes('/system')) { if (a.status !== b.status || JSON.stringify(a.json.tools) !== JSON.stringify(b.json.tools) || a.json.platform !== b.json.platform) { diffs++; console.log('DIFF', a.step, x, y); } return; }
    if (x !== y) { diffs++; console.log(`DIFF ${i} ${a.step}\n  K2: ${x}\n  K3: ${y}`); }
  });
  const c2 = norm(k2.text, k2.folder), c3 = norm(k3.text, k3.folder);
  if (c2 !== c3) { diffs++; console.log('DIFF config.json\n--K2--\n' + c2 + '\n--K3--\n' + c3); }
  console.log(`${steps.length} richieste confrontate, config.json ${c2 === c3 ? 'identico' : 'diverso'}, differenze: ${diffs}`);
  fs.rmSync(work, { recursive: true, force: true });
  process.exit(diffs ? 1 : 0);
})().catch(e => { console.error(e); process.exit(1); });
