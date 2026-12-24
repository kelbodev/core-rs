// Strumenti esterni disponibili (ssh, autossh, pm2, ...)
const { spawnSync } = require('child_process');
const fs = require('fs');
const path = require('path');

function hasCommand(cmd) {
  const finder = process.platform === 'win32' ? 'where' : 'which';
  return spawnSync(finder, [cmd], { stdio: 'ignore', windowsHide: true }).status === 0;
}

function detectTools() {
  return {
    ssh:     hasCommand('ssh'),
    autossh: hasCommand('autossh'),
    git:     hasCommand('git'),
    npm:     hasCommand('npm'),
    pm2:     hasCommand('pm2'),
    lsof:    hasCommand('lsof'),
    ss:      process.platform === 'linux' && hasCommand('ss'),
  };
}

let tools = detectTools();

const getTools = () => tools;
const refreshTools = () => (tools = detectTools());

// ---- comandi .cmd su Windows ----
// npm, pm2, ng… su Windows sono shim .cmd: Node non li lancia senza shell (ENOENT, o EINVAL
// da Node 20.12), e con la shell gli argomenti passerebbero da cmd.exe. Si legge invece nello
// shim lo script JavaScript che avvia e lo si esegue con Node, senza shell.

const SHIM_PATH_RE = /%(?:~dp0|dp0%)\\?([^"%\r\n]+)/g;

// Script lanciato da uno shim .cmd generato da npm (cmd-shim) o dal npm.cmd di Node; null se non si trova
function shimTarget(file) {
  let text;
  try { text = fs.readFileSync(file, 'utf8'); } catch { return null; }
  const found = [...text.matchAll(SHIM_PATH_RE)].map(m => m[1])
    .filter(p => !/(^|\\)node\.exe$/i.test(p) && !/npm-prefix\.js$/i.test(p))
    .map(p => path.join(path.dirname(file), ...p.split('\\')))
    .filter(p => fs.existsSync(p));
  return found.find(p => /npm-cli\.js$/i.test(p)) || found[0] || null;
}

const SAFE_ARG_RE = /^[\w@./:=+,-]+$/;
const resolved = new Map();

// Primo eseguibile trovato da "where" (.exe/.cmd/.bat/.com), null se manca
function whereFirst(cmd) {
  const r = spawnSync('where', [cmd], { encoding: 'utf8', windowsHide: true });
  if (r.status !== 0) return null;
  return String(r.stdout).split(/\r?\n/).map(l => l.trim()).find(l => /\.(exe|cmd|bat|com)$/i.test(l)) || null;
}

// { command, args, shell } da passare a spawn/execFile per lanciare cmd con args su ogni sistema:
// fuori da Windows invariati; su Windows uno shim .cmd diventa "node <script>", senza shell.
// Uno shim non riconosciuto passa dalla shell solo con argomenti senza caratteri speciali.
function commandLine(cmd, args = [], { platform = process.platform, where = whereFirst } = {}) {
  if (platform !== 'win32') return { command: cmd, args, shell: false };
  if (!resolved.has(cmd)) {
    const file = where(cmd);
    resolved.set(cmd, file && /\.(cmd|bat)$/i.test(file) ? { file, target: shimTarget(file) } : { file: file || cmd });
  }
  const r = resolved.get(cmd);
  if (r.target) return { command: process.execPath, args: [r.target, ...args], shell: false };
  if (/\.(cmd|bat)$/i.test(r.file)) {
    const bad = args.find(a => !SAFE_ARG_RE.test(a));
    if (bad !== undefined) throw Object.assign(new Error(`${cmd}: unsafe argument for cmd.exe: ${bad}`), { code: 'EUNSAFEARG' });
    return { command: r.file, args, shell: true };
  }
  return { command: r.file, args, shell: false };
}

module.exports = { hasCommand, getTools, refreshTools, commandLine, shimTarget, _resolved: resolved };
