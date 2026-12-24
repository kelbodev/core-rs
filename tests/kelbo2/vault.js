// Vault incrociato: creato da Kelbo 2 → aperto e cambiato da Kelbo 3 → riletto da Kelbo 2, e il contrario
const { spawn } = require('child_process');
const fs = require('fs'), os = require('os'), path = require('path'), http = require('http');
const vc = require(require('path').join(process.env.KELBO2, 'lib/vault-crypto.js'));
const BIN = process.env.KELBO_SERVER;
const assert = require('assert/strict');

function start(config, port) {
  const p = spawn(BIN, ['--headless'], { env: { ...process.env, KELBO_PORT: String(port), KELBO_CONFIG: config, KELBO_HOME: path.dirname(config) } });
  return new Promise(r => p.stdout.on('data', d => { if (String(d).includes('Estensioni:')) r(p); }));
}
const req = (port, method, url, body) => new Promise((resolve, reject) => {
  const data = body ? JSON.stringify(body) : undefined;
  const r = http.request({ host: '127.0.0.1', port, method, path: url, headers: { Host: `127.0.0.1:${port}`, ...(data ? { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(data) } : {}) } }, res => {
    let t = ''; res.on('data', d => t += d); res.on('end', () => resolve({ status: res.statusCode, json: JSON.parse(t || 'null'), headers: res.headers }));
  });
  r.on('error', reject); if (data) r.write(data); r.end();
});

(async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'kelbo-vault-'));
  const config = path.join(dir, 'config.json');
  // 1. Kelbo 2 crea il vault e cifra due segreti in una sezione di un'estensione
  const created = await vc.createVault('password di Kelbo 2 è');
  const secrets = { list: [{ id: 'db', password: vc.encrypt(created.encKey, 'segreto-1') }], other: vc.encrypt(created.encKey, 'segreto-2 😀') };
  fs.writeFileSync(config, JSON.stringify({ vault: created.record, projects: [], dbClient: secrets }, null, 2));
  const port = 3660 + Math.floor(Math.random() * 100);
  let p = await start(config, port);
  assert.equal((await req(port, 'GET', '/api/core/vault')).json.state, 'locked');
  assert.equal((await req(port, 'POST', '/api/core/vault/unlock', { password: 'sbagliata!!' })).status, 401);
  const ok = await req(port, 'POST', '/api/core/vault/unlock', { password: 'password di Kelbo 2 è'.normalize('NFD') });
  assert.equal(ok.status, 200, JSON.stringify(ok.json)); // NFC come Kelbo 2
  console.log('vault di Kelbo 2 aperto da Kelbo 3 (anche con la password in NFD)');
  // 2. cambio della password in Kelbo 3: i segreti ri-cifrati
  const ch = await req(port, 'POST', '/api/core/vault/change', { oldPassword: 'password di Kelbo 2 è', newPassword: 'nuova password 3' });
  assert.equal(ch.status, 200, JSON.stringify(ch.json));
  assert.equal(ch.json.reencrypted, 2);
  const after = JSON.parse(fs.readFileSync(config, 'utf8'));
  const key = await vc.openVault(after.vault, 'nuova password 3');
  assert.ok(key, 'Kelbo 2 apre il vault cambiato da Kelbo 3');
  assert.equal(vc.decrypt(key, after.dbClient.list[0].password), 'segreto-1');
  assert.equal(vc.decrypt(key, after.dbClient.other), 'segreto-2 😀');
  assert.equal(await vc.openVault(after.vault, 'password di Kelbo 2 è'), null);
  console.log('cambio di password di Kelbo 3: Kelbo 2 apre il nuovo vault e decifra i segreti ri-cifrati');
  // 3. reset e nuovo vault creato da Kelbo 3, aperto da Kelbo 2
  assert.equal((await req(port, 'POST', '/api/core/vault/reset', { confirm: 'RESET' })).json.state, 'uninitialized');
  assert.equal((await req(port, 'POST', '/api/core/vault/init', { password: 'corta' })).json.code, 'core.password_short');
  assert.equal((await req(port, 'POST', '/api/core/vault/init', { password: 'creata da Kelbo 3' })).status, 200);
  assert.equal((await req(port, 'POST', '/api/core/vault/settings', { lockAfterMinutes: '15' })).json.lockAfterMinutes, 15);
  const v3 = JSON.parse(fs.readFileSync(config, 'utf8')).vault;
  assert.ok(await vc.openVault(v3, 'creata da Kelbo 3'));
  vc.validateRecord(v3);
  assert.deepEqual(Object.keys(v3), ['version', 'kdf', 'verifier', 'lockAfterMinutes']);
  console.log('vault creato da Kelbo 3 aperto da Kelbo 2:', JSON.stringify(v3.kdf).slice(0, 50) + '…');
  // 4. tentativi ripetuti: dal terzo errore attesa, 429 con Retry-After
  await req(port, 'POST', '/api/core/vault/lock', {});
  let last;
  for (let i = 0; i < 4; i++) last = await req(port, 'POST', '/api/core/vault/unlock', { password: 'sbagliata ' + i });
  assert.equal(last.status, 429);
  assert.equal(last.json.code, 'core.too_many_attempts');
  assert.ok(Number(last.headers['retry-after']) >= 1 && last.json.retryAfter >= 1);
  console.log('troppi tentativi:', last.json.error);
  p.kill();
  fs.rmSync(dir, { recursive: true, force: true });
  console.log('OK');
})().catch(e => { console.error(e); process.exit(1); });
