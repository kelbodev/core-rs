//! Vault della master password, come `lib/vault.js` di Kelbo 2: sezione "vault" di config.json
//! (solo verificatore e parametri, mai una chiave), chiave solo in memoria, blocco per
//! inattività, attese crescenti dopo i tentativi sbagliati.
//!
//! Cambio della master password: Kelbo 2 chiede a ogni estensione di ri-cifrare i suoi segreti;
//! qui il core ri-cifra da sé ogni valore cifrato (`{ iv, tag, data }`) che trova in config.json,
//! in qualsiasi sezione, nella stessa scrittura. Così nessun segreto resta con la vecchia chiave,
//! anche di un'estensione che non gira.

use crate::config::{Section, Store};
use crate::errors::ApiError;
use crate::js;
use crate::vault_crypto::{self as crypto, CryptoError, Key};
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const DEFAULT_LOCK_MINUTES: u64 = 30;

fn other_password(current: Option<&Value>, value: &Value) -> bool {
    let verifier = |v: &Value| v.get("verifier").cloned();
    matches!(current, Some(c) if js::truthy(Some(c)) && js::truthy(Some(value)) && verifier(c) != verifier(value))
}

pub fn section() -> Section {
    Section::core()
        .empty(Value::Null)
        // import in unione: lo stesso vault (stesso verificatore) o nessuno attuale
        .merge(|current, incoming, ctx| {
            if other_password(current, &incoming) {
                return Err(ctx.errors.config("vault_other_password", Map::new()));
            }
            Ok(match current {
                Some(c) if !c.is_null() => c.clone(),
                _ => incoming,
            })
        })
        .validate(|v, _, ctx| {
            if !crypto::valid_record(v) {
                return Err(ctx.errors.config("vault_record_invalid", Map::new()));
            }
            // un'altra master password renderebbe illeggibili i segreti salvati: si cambia solo con
            // il cambio della password (che ri-cifra tutto) o con il reset
            if other_password(ctx.current.get("vault"), v) && !ctx.allow_switch {
                return Err(ctx.errors.config("vault_other_password", Map::new()));
            }
            if let Some(m) = v.get("lockAfterMinutes").filter(|m| !m.is_null()) {
                let ok = js::is_integer(Some(m))
                    && m.as_f64().is_some_and(|n| (1.0..=1440.0).contains(&n));
                if !ok {
                    return Err(ctx.errors.config("vault_lock_minutes", Map::new()));
                }
            }
            Ok(())
        })
}

#[derive(Default)]
struct Session {
    key: Option<Key>,
    last_use: Option<Instant>,
}

#[derive(Default)]
struct Throttle {
    failures: u32,
    retry_at: Option<Instant>,
}

pub struct Vault {
    store: Arc<Store>,
    session: Mutex<Session>,
    throttle: Mutex<Throttle>,
    hooks: std::sync::RwLock<Option<Arc<dyn Hooks>>>,
    /// le estensioni in Rust (compilate nel core), avvisate come quelle di node-host
    native_hooks: std::sync::OnceLock<Arc<dyn Hooks>>,
    /// chiavi dei vault di file importati (`ctx.vault.openForeign`): restano nel core
    foreign: Mutex<Vec<Key>>,
}

/// Le estensioni che usano il vault (`ctx.vault.register` in Kelbo 2): avvisate quando si blocca,
/// e al reset danno i valori delle loro sezioni da scrivere insieme (segreti tolti)
pub trait Hooks: Send + Sync {
    fn locked(&self);
    fn reset(&self, cfg: &crate::config::Cfg) -> Result<Map<String, Value>, ApiError>;
}

fn ok_state(state: &str) -> Value {
    json!({ "ok": true, "state": state })
}

impl Vault {
    pub fn new(store: Arc<Store>) -> Self {
        Vault {
            store,
            session: Mutex::default(),
            throttle: Mutex::default(),
            hooks: std::sync::RwLock::new(None),
            native_hooks: std::sync::OnceLock::new(),
            foreign: Mutex::default(),
        }
    }

    pub fn set_hooks(&self, h: Arc<dyn Hooks>) {
        *self.hooks.write().expect("hooks") = Some(h);
    }

    pub fn set_native_hooks(&self, h: Arc<dyn Hooks>) {
        let _ = self.native_hooks.set(h);
    }

    /// node-host e le estensioni in Rust
    fn all_hooks(&self) -> Vec<Arc<dyn Hooks>> {
        let host = self.hooks.read().expect("hooks").clone();
        host.into_iter()
            .chain(self.native_hooks.get().cloned())
            .collect()
    }

    fn err(&self, status: StatusCode, name: &str) -> ApiError {
        self.store.errors.simple(status, name)
    }

    fn record(&self) -> Result<Value, ApiError> {
        Ok(self
            .store
            .load()?
            .get("vault")
            .cloned()
            .unwrap_or(Value::Null))
    }

    fn lock_after(record: &Value) -> Duration {
        let m = record
            .get("lockAfterMinutes")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_LOCK_MINUTES);
        Duration::from_secs(m * 60)
    }

    pub fn lock(&self) {
        let was_open = self.session.lock().expect("sessione").key.take().is_some();
        if was_open {
            for h in self.all_hooks() {
                h.locked();
            }
        }
    }

    // Chiave se il vault è sbloccato e non scaduto per inattività
    fn current_key(&self, record: &Value) -> Option<Key> {
        let mut s = self.session.lock().expect("sessione");
        if s.key.is_some()
            && s.last_use
                .is_some_and(|t| t.elapsed() > Self::lock_after(record))
        {
            s.key = None;
        }
        if s.key.is_some() {
            s.last_use = Some(Instant::now());
        }
        s.key.clone()
    }

    fn open_session(&self, key: Key) {
        let mut s = self.session.lock().expect("sessione");
        s.key = Some(key);
        s.last_use = Some(Instant::now());
    }

    pub fn state(&self) -> Result<&'static str, ApiError> {
        let rec = self.record()?;
        Ok(if rec.is_null() {
            "uninitialized"
        } else if self.current_key(&rec).is_some() {
            "unlocked"
        } else {
            "locked"
        })
    }

    fn retry_after(&self) -> u64 {
        let t = self.throttle.lock().expect("tentativi");
        t.retry_at.map_or(0, |at| {
            at.saturating_duration_since(Instant::now())
                .as_millis()
                .div_ceil(1000) as u64
        })
    }

    // Dal terzo errore attesa doppia ogni volta (max 30 s)
    fn register_failure(&self) {
        let mut t = self.throttle.lock().expect("tentativi");
        t.failures += 1;
        let delay = if t.failures < 3 {
            0
        } else {
            (1000u64 << (t.failures - 3).min(10)).min(30_000)
        };
        t.retry_at = Some(Instant::now() + Duration::from_millis(delay));
    }

    fn reset_failures(&self) {
        *self.throttle.lock().expect("tentativi") = Throttle::default();
    }

    fn check_throttle(&self) -> Result<(), ApiError> {
        let wait = self.retry_after();
        if wait > 0 {
            let mut p = Map::new();
            p.insert("seconds".into(), json!(wait));
            return Err(self
                .store
                .errors
                .error(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", p)
                .with_extra("retryAfter", json!(wait)));
        }
        Ok(())
    }

    fn crypto_error(&self, e: CryptoError) -> ApiError {
        match e {
            CryptoError::PasswordShort => {
                let mut p = Map::new();
                p.insert("min".into(), json!(crypto::MIN_PASSWORD));
                self.store
                    .errors
                    .error(StatusCode::BAD_REQUEST, "password_short", p)
            }
            CryptoError::Params => self
                .store
                .errors
                .internal("vault: unsupported key derivation parameters"),
        }
    }

    pub fn status(&self) -> Result<Value, ApiError> {
        let rec = self.record()?;
        let minutes = rec
            .get("lockAfterMinutes")
            .filter(|m| !m.is_null())
            .cloned()
            .unwrap_or(json!(DEFAULT_LOCK_MINUTES));
        Ok(
            json!({ "state": self.state()?, "lockAfterMinutes": minutes, "minLength": crypto::MIN_PASSWORD, "retryAfter": self.retry_after() }),
        )
    }

    pub async fn init(&self, password: Option<Value>) -> Result<Value, ApiError> {
        if !self.record()?.is_null() {
            return Err(self.err(StatusCode::CONFLICT, "vault_exists"));
        }
        let password = crypto::check_password(password.as_ref())
            .map_err(|e| self.crypto_error(e))?
            .to_string();
        let (record, key) = blocking(move || crypto::create(&password))
            .await
            .map_err(|e| self.crypto_error(e))?;
        self.store.update(|cfg| {
            if cfg.get("vault").is_some_and(|v| !v.is_null()) {
                return Err(self.err(StatusCode::CONFLICT, "vault_exists"));
            }
            cfg.insert("vault".into(), record);
            Ok(())
        })?;
        self.open_session(key);
        Ok(ok_state("unlocked"))
    }

    pub async fn unlock(&self, password: Option<Value>) -> Result<Value, ApiError> {
        let rec = self.record()?;
        if rec.is_null() {
            return Err(self.err(StatusCode::CONFLICT, "vault_missing"));
        }
        self.check_throttle()?;
        let key = blocking(move || crypto::open(&rec, password.as_ref()))
            .await
            .map_err(|e| self.crypto_error(e))?;
        let Some(key) = key else {
            self.register_failure();
            return Err(self.err(StatusCode::UNAUTHORIZED, "wrong_password"));
        };
        self.reset_failures();
        self.open_session(key);
        Ok(ok_state("unlocked"))
    }

    /// Nuova master password: vault e tutti i valori cifrati di config.json ri-cifrati, in una scrittura
    pub async fn change(&self, old: Option<Value>, new: Option<Value>) -> Result<Value, ApiError> {
        let rec = self.record()?;
        if rec.is_null() {
            return Err(self.err(StatusCode::CONFLICT, "vault_missing"));
        }
        self.check_throttle()?;
        let rec2 = rec.clone();
        let old_key = blocking(move || crypto::open(&rec2, old.as_ref()))
            .await
            .map_err(|e| self.crypto_error(e))?;
        let Some(old_key) = old_key else {
            self.register_failure();
            return Err(self.err(StatusCode::UNAUTHORIZED, "wrong_current_password"));
        };
        let new = crypto::check_password(new.as_ref())
            .map_err(|e| self.crypto_error(e))?
            .to_string();
        let (mut record, new_key) = blocking(move || crypto::create(&new))
            .await
            .map_err(|e| self.crypto_error(e))?;
        if let Some(m) = rec.get("lockAfterMinutes").filter(|m| js::truthy(Some(m))) {
            record["lockAfterMinutes"] = m.clone();
        }
        let count = self.store.update_with(true, |cfg| {
            let mut count = 0;
            for (key, value) in cfg.iter_mut() {
                if key != "vault" {
                    count += reencrypt(value, &old_key, &new_key);
                }
            }
            cfg.insert("vault".into(), record);
            Ok(count)
        })?;
        self.open_session(new_key);
        Ok(json!({ "ok": true, "reencrypted": count }))
    }

    /// Password dimenticata: il vault si cancella, e le estensioni tolgono i loro segreti nella
    /// stessa scrittura
    pub fn reset(&self, confirm: Option<&Value>) -> Result<Value, ApiError> {
        if confirm.and_then(Value::as_str) != Some("RESET") {
            return Err(self.err(StatusCode::BAD_REQUEST, "confirm_missing"));
        }
        let hooks = self.all_hooks();
        self.store.update_with(true, |cfg| {
            for h in &hooks {
                for (k, v) in h.reset(cfg)? {
                    cfg.insert(k, v);
                }
            }
            cfg.insert("vault".into(), Value::Null);
            Ok(())
        })?;
        self.lock();
        Ok(ok_state("uninitialized"))
    }

    pub fn settings(&self, minutes: Option<&Value>) -> Result<Value, ApiError> {
        let rec = self.record()?;
        if rec.is_null() {
            return Err(self.err(StatusCode::CONFLICT, "vault_missing"));
        }
        // Number(x) di Kelbo 2: NaN non è un intero valido
        let Some(n) = js::number(minutes) else {
            return Err(self.store.errors.config("vault_lock_minutes", Map::new()));
        };
        let value = js::number_value(Some(n));
        self.store.update(|cfg| {
            let mut v = rec.clone();
            v["lockAfterMinutes"] = value.clone();
            cfg.insert("vault".into(), v);
            Ok(())
        })?;
        Ok(json!({ "ok": true, "lockAfterMinutes": value }))
    }

    /// Per le estensioni (ctx.vault, M3): cifra con la chiave della sessione
    pub fn encrypt(&self, plaintext: &str) -> Result<Value, ApiError> {
        Ok(crypto::encrypt(&self.require_key()?, plaintext))
    }

    pub fn decrypt(&self, bx: &Value) -> Result<String, ApiError> {
        let key = self.require_key()?;
        crypto::decrypt(&key, bx)
            .ok_or_else(|| self.err(StatusCode::BAD_REQUEST, "secret_unreadable"))
    }

    /// Vault di un file da importare: indice della chiave (che resta qui) o None se la password è
    /// sbagliata, che conta come tentativo fallito
    pub async fn open_foreign(
        &self,
        record: Value,
        password: Option<Value>,
    ) -> Result<Option<usize>, ApiError> {
        if record.is_null() || !crypto::valid_record(&record) {
            return Ok(None);
        }
        self.check_throttle()?;
        let key = blocking(move || crypto::open(&record, password.as_ref()))
            .await
            .ok()
            .flatten();
        let Some(key) = key else {
            self.register_failure();
            return Ok(None);
        };
        let mut f = self.foreign.lock().expect("chiavi");
        f.push(key);
        Ok(Some(f.len() - 1))
    }

    pub fn foreign_decrypt(&self, handle: usize, bx: &Value) -> Result<String, ApiError> {
        let key = self.foreign.lock().expect("chiavi").get(handle).cloned();
        key.and_then(|k| crypto::decrypt(&k, bx)).ok_or_else(|| {
            self.store
                .errors
                .internal("unsupported state or unable to authenticate data")
        })
    }

    fn require_key(&self) -> Result<Key, ApiError> {
        let rec = self.record()?;
        self.current_key(&rec).ok_or_else(|| {
            self.err(
                StatusCode::LOCKED,
                if rec.is_null() {
                    "vault_missing"
                } else {
                    "vault_locked"
                },
            )
        })
    }
}

// Ogni { iv, tag, data } leggibile con la vecchia chiave, ri-cifrato con la nuova; quelli illeggibili
// (di un altro vault) restano come sono. Restituisce quanti.
fn reencrypt(v: &mut Value, old: &Key, new: &Key) -> usize {
    if crypto::is_box(v) {
        return match crypto::decrypt(old, v) {
            Some(plain) => {
                *v = crypto::encrypt(new, &plain);
                1
            }
            None => 0,
        };
    }
    match v {
        Value::Array(l) => l.iter_mut().map(|x| reencrypt(x, old, new)).sum(),
        Value::Object(o) => o.values_mut().map(|x| reencrypt(x, old, new)).sum(),
        _ => 0,
    }
}

// scrypt (~128 MB, decine di ms) fuori dai thread del runtime
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f)
        .await
        .expect("derivazione della chiave")
}
