// Kelbo 3: env.js di node-host (al posto di lib/env.js di Kelbo 2). ROOT è la cartella di
// node-host, dove il core mette anche public/core/i18n (per gli errori del core in lib/errors.js).
const path = require('path');

const env = name => process.env[`KELBO_${name}`] ?? process.env[`DEVDOCK_${name}`];

const ROOT = path.join(__dirname, '..');
const HOME = env('HOME');

module.exports = { ROOT, HOME, env };
