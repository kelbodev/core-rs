// Kelbo 3: ctx.lib.config in node-host. config.json lo legge e lo scrive solo il core: qui restano
// quello che le estensioni usano di lib/config.js di Kelbo 2 (ConfigError e pick).
const { ConfigError } = require('./errors');

// Solo i campi noti: nessuna proprietà arbitraria finisce in config.json
const pick = (obj, fields) => Object.fromEntries(fields.filter(f => obj[f] !== undefined).map(f => [f, obj[f]]));

module.exports = { ConfigError, pick };
