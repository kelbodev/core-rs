//! Estensioni scritte in Rust (crate di kelbodev/extensions-rs compilati dentro Kelbo): stesso
//! contratto di quelle JavaScript, senza node-host. Il manifest resta nella cartella
//! dell'estensione, con `"backend": { "native": true, "routes": [...] }` al posto di `"module"`;
//! le rotte si abbinano come Express (`/projects/:id`) e chiamano il gestore con quel nome.

use crate::app::AppState;
use crate::config::Section;
use crate::errors::{ApiError, Errors};
use crate::extensions::{Ext, Started};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kelbo_ext::{Ctx, Extension, Project, Provider, ProviderEvent, Request};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// Attesa massima di una chiamata a un provider JavaScript (una query può durare)
const PROVIDER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// L'implementazione compilata per un codice, se c'è
pub fn create(code: &str, ctx: Arc<dyn Ctx>) -> Option<Box<dyn Extension>> {
    match code {
        "env" => Some(kelbo_ext_env::create(ctx)),
        "tunnels" => Some(kelbo_ext_tunnels::create(ctx)),
        "dashboard" => Some(kelbo_ext_dashboard::create(ctx)),
        "mock-server" => Some(kelbo_ext_mock_server::create(ctx)),
        "npm" => Some(kelbo_ext_npm::create(ctx)),
        "git" => Some(kelbo_ext_git::create(ctx)),
        "http-client" => Some(kelbo_ext_http_client::create(ctx)),
        "db-client" => Some(kelbo_ext_db_client::create(ctx)),
        "db-mysql" => Some(kelbo_ext_db_mysql::create(ctx)),
        _ => None,
    }
}

/// C'è un'implementazione compilata per questo codice?
pub fn exists(code: &str) -> bool {
    matches!(
        code,
        "env"
            | "tunnels"
            | "dashboard"
            | "mock-server"
            | "npm"
            | "git"
            | "http-client"
            | "db-client"
            | "db-mysql"
    )
}

/// Il manifest chiede un backend in Rust: compilato nel core (`native`) o eseguibile a parte
/// (`executable`, le estensioni installate)
pub fn wanted(manifest: &Value) -> bool {
    manifest["backend"]["native"] == true || crate::process::executable(manifest).is_some()
}

/// Un'estensione nativa avviata: l'istanza e gli errori con il suo catalogo
#[derive(Clone)]
pub struct Running {
    pub ext: Arc<dyn Extension>,
    pub errors: Errors,
}

/// Avvio: solo le estensioni incluse (una installata non prende il codice compilato di un'altra),
/// e ogni gestore del manifest deve esistere, come in node-host. Restituisce anche le regole
/// delle sezioni di config e cosa offre (`running`).
pub fn start(e: &Ext, app: Weak<AppState>) -> Result<(Running, Started), String> {
    let code = e.code();
    let executable = crate::process::executable(&e.manifest);
    if executable.is_none() {
        if e.source != "builtin" {
            return Err("backend nativo solo per le estensioni incluse".into());
        }
        if !exists(code) {
            return Err("backend nativo non presente in questa versione di Kelbo".into());
        }
    }
    let errors = Errors::extension(code, &e.dir);
    let owned: HashSet<String> = e.config_keys().into_iter().collect();
    let ctx = Arc::new(CoreCtx {
        app,
        code: code.to_string(),
        errors: errors.clone(),
        owned,
    });
    let ext = match executable {
        Some(name) => crate::process::start(code, &e.dir, &name, ctx)?,
        None => {
            create(code, ctx).ok_or("backend nativo non presente in questa versione di Kelbo")?
        }
    };
    let handlers = ext.handlers();
    let tools = ext.tools();
    let mut missing: Vec<String> = vec![];
    for r in e.manifest["backend"]["routes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let h = crate::js::string(r.get("handler"));
        if !handlers.contains(&h.as_str()) && !missing.contains(&h) {
            missing.push(h);
        }
    }
    for t in e.manifest["mcp"]["tools"].as_array().into_iter().flatten() {
        let h = crate::js::string(t.get("handler"));
        if !tools.contains(&h.as_str()) && !missing.contains(&h) {
            missing.push(h);
        }
    }
    if !missing.is_empty() {
        ext.shutdown();
        return Err(format!("gestori mancanti: {}", missing.join(", ")));
    }
    let mut started = Started::default();
    for sec in ext.sections() {
        started
            .sections
            .insert(sec.key.clone(), section(code, &errors, sec));
    }
    if ext.has_project_links() {
        started.has.insert("projectLinks".into());
    }
    if ext.has_running() {
        started.has.insert("running".into());
    }
    Ok((
        Running {
            ext: Arc::from(ext),
            errors,
        },
        started,
    ))
}

/// Regole di una sezione di un'estensione nativa per il config del core
fn section(code: &str, errors: &Errors, sec: kelbo_ext::Section) -> Section {
    // un'eccezione qualunque (non ConfigError) diventa section_invalid, come in Kelbo 2
    let key = sec.key.clone();
    let wrap = move |errors: &Errors, e: kelbo_ext::Error, ctx: &crate::config::Ctx| {
        if e.internal && e.body.is_none() {
            let mut p = Map::new();
            p.insert("section".into(), json!(key));
            p.insert(
                "error".into(),
                e.params.get("error").cloned().unwrap_or_default(),
            );
            return ctx.errors.config("section_invalid", p);
        }
        api_error(errors, &e)
    };
    let mut s = Section {
        owner: code.into(),
        empty: sec.empty,
        id_field: sec.id_field,
        local: sec.local,
        ..Default::default()
    };
    if let Some(v) = sec.validate {
        let errors = errors.clone();
        let wrap = wrap.clone();
        s.validate = Some(Arc::new(move |value, cfg, ctx| {
            v(value, cfg).map_err(|e| wrap(&errors, e, ctx))
        }));
    }
    if let Some(n) = sec.normalize {
        s.normalize = Some(Arc::new(move |value| n(value)));
    }
    if let Some(m) = sec.merge {
        let errors = errors.clone();
        s.merge = Some(Arc::new(move |current, incoming, ctx| {
            m(current, incoming).map_err(|e| wrap(&errors, e, ctx))
        }));
    }
    s
}

/// Il `ctx` del backend sul core
struct CoreCtx {
    app: Weak<AppState>,
    code: String,
    errors: Errors,
    /// sezioni di config dichiarate nel manifest
    owned: HashSet<String>,
}

fn project_of(v: &Value) -> Option<Project> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    Some(Project {
        id: s("id")?,
        label: s("label").unwrap_or_default(),
        path: s("path")?.into(),
        folder: s("folder").filter(|f| !f.is_empty()),
        raw: v.clone(),
    })
}

/// Errore di node-host (un provider) → errore per l'estensione: quelli con uno stato restano come
/// sono, gli altri sono il messaggio dell'eccezione
fn from_rpc(e: crate::host::RpcError) -> kelbo_ext::Error {
    let status = e.data["status"].as_u64().unwrap_or(0) as u16;
    match e.data["body"].as_object() {
        Some(body) if status >= 400 => kelbo_ext::Error::with_body(status, body.clone()),
        _ => kelbo_ext::Error::internal(e.message),
    }
}

impl CoreCtx {
    fn host(&self) -> Option<Arc<crate::host::Host>> {
        self.app.upgrade()?.host.read().expect("host").clone()
    }
}

impl Ctx for CoreCtx {
    fn code(&self) -> &str {
        &self.code
    }

    fn projects(&self, traits: &[&str]) -> Vec<Project> {
        let Some(state) = self.app.upgrade() else {
            return vec![];
        };
        let list = crate::projects::list(&state.store).unwrap_or_default();
        list.iter()
            .filter(|p| {
                traits.is_empty()
                    || state
                        .traits
                        .active(p)
                        .iter()
                        .any(|t| traits.contains(&t.as_str()))
            })
            .filter_map(project_of)
            .collect()
    }

    fn project(&self, id: &str) -> Option<Project> {
        let state = self.app.upgrade()?;
        crate::projects::get(&state.store, id)
            .ok()
            .flatten()
            .as_ref()
            .and_then(project_of)
    }

    fn widgets(&self, project: &str) -> Vec<Value> {
        let Some(state) = self.app.upgrade() else {
            return vec![];
        };
        let Some(p) = crate::projects::get(&state.store, project).ok().flatten() else {
            return vec![];
        };
        let active = state.traits.active(&p);
        let mut out = vec![];
        for e in state.extensions.all().iter().filter(|e| e.usable()) {
            let m = &e.manifest;
            let needs: Vec<&str> = m["projects"]["traits"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if !needs.is_empty() && !active.iter().any(|t| needs.contains(&t.as_str())) {
                continue;
            }
            for w in m["widgets"].as_array().into_iter().flatten() {
                out.push(json!({
                    "key": format!("{}/{}", e.code(), w["id"].as_str().unwrap_or("")),
                    "extension": e.code(),
                    "title": w["title"],
                    "size": w["size"],
                }));
            }
        }
        out
    }

    fn message(&self, e: &kelbo_ext::Error) -> String {
        api_error(&self.errors, e).message
    }

    fn config_get(&self, key: &str) -> Value {
        if !self.owned.contains(key) {
            eprintln!(
                "[ext:{}] chiave di config \"{key}\" non dichiarata in setting.json",
                self.code
            );
            return Value::Null;
        }
        self.app
            .upgrade()
            .and_then(|s| s.store.load().ok())
            .and_then(|c| c.get(key).cloned())
            .unwrap_or(Value::Null)
    }

    fn config_update(&self, values: Map<String, Value>) -> kelbo_ext::Result<()> {
        if let Some(k) = values.keys().find(|k| !self.owned.contains(*k)) {
            return Err(kelbo_ext::Error::internal(format!(
                "[ext:{}] chiave di config \"{k}\" non dichiarata in setting.json",
                self.code
            )));
        }
        let state = self
            .app
            .upgrade()
            .ok_or_else(|| kelbo_ext::Error::internal("Kelbo si sta chiudendo"))?;
        state
            .store
            .update(|cfg| {
                for (k, v) in values {
                    cfg.insert(k, v);
                }
                Ok(())
            })
            .map_err(|e| kelbo_ext::Error::with_body(e.status.as_u16(), body_of(&e)))
    }

    fn emit(&self, kind: &str, data: Value) {
        if let Some(s) = self.app.upgrade()
            && let Err(e) = s.events.emit(&self.code, kind, data)
        {
            eprintln!("[ext:{}] events.emit: {e}", self.code);
        }
    }

    // prima i provider delle estensioni in Rust (nell'ordine delle estensioni), poi quelli
    // JavaScript di node-host; un id già visto non si ripete, come in providersOf
    fn providers(&self, capability: &str) -> Vec<Provider> {
        let mut out: Vec<Provider> = native_providers(&self.app, capability)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        let Some(h) = self.host() else { return out };
        let list = h
            .call("provider.list", json!({ "capability": capability }))
            .unwrap_or(Value::Null);
        for p in list.as_array().into_iter().flatten() {
            let id = crate::js::string(p.get("id"));
            if out.iter().any(|x| x.id == id) {
                continue;
            }
            out.push(Provider {
                id,
                title: p["title"].clone(),
                extension: crate::js::string(p.get("extension")),
                native: false,
            });
        }
        out
    }

    fn provider_object(
        &self,
        capability: &str,
        id: &str,
    ) -> Option<Arc<dyn std::any::Any + Send + Sync>> {
        let (p, handler) = native_providers(&self.app, capability)
            .into_iter()
            .find(|(p, _)| p.id == id)?;
        self.app
            .upgrade()?
            .extensions
            .native(&p.extension)?
            .ext
            .provider_object(&handler)
    }

    fn provider_call(
        &self,
        capability: &str,
        id: &str,
        method: &str,
        args: Vec<Value>,
    ) -> kelbo_ext::Result<Option<Value>> {
        if let Some(sv) = served(&self.app, capability, id) {
            return sv
                .r
                .ext
                .served_call(&sv.handler, method, &args)
                .map_err(|e| provider_error(&sv.r, e));
        }
        let h = self
            .host()
            .ok_or_else(|| kelbo_ext::Error::internal("node-host non è attivo"))?;
        let out = h
            .call(
                "provider.call",
                json!({ "capability": capability, "id": id, "method": method, "args": args }),
            )
            .map_err(from_rpc)?;
        Ok((out["has"] == true).then(|| out["value"].clone()))
    }

    fn provider_invoke(
        &self,
        capability: &str,
        id: &str,
        request: Value,
    ) -> kelbo_ext::Result<Value> {
        if let Some(sv) = served(&self.app, capability, id) {
            return sv
                .r
                .ext
                .served_invoke(&sv.handler, &request)
                .map_err(|e| provider_error(&sv.r, e));
        }
        let h = self
            .host()
            .ok_or_else(|| kelbo_ext::Error::internal("node-host non è attivo"))?;
        let mut params = match request {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        params.insert("capability".into(), json!(capability));
        params.insert("id".into(), json!(id));
        h.call_for("provider.invoke", Value::Object(params), PROVIDER_TIMEOUT)
            .map_err(from_rpc)
    }

    fn provider_handle(
        &self,
        capability: &str,
        id: &str,
        op: &str,
        handle: u64,
    ) -> kelbo_ext::Result<Value> {
        if let Some(sv) = served(&self.app, capability, id) {
            return sv
                .r
                .ext
                .served_handle(&sv.handler, op, handle)
                .map_err(|e| provider_error(&sv.r, e));
        }
        let method = match op {
            "next" => "provider.next",
            "drop" => "provider.drop",
            _ => return Err(kelbo_ext::Error::internal(format!("operazione {op}"))),
        };
        let h = self
            .host()
            .ok_or_else(|| kelbo_ext::Error::internal("node-host non è attivo"))?;
        h.call_for(
            method,
            json!({ "capability": capability, "id": id, "handle": handle }),
            PROVIDER_TIMEOUT,
        )
        .map_err(from_rpc)
    }

    fn provider_start(
        &self,
        capability: &str,
        id: &str,
        handle: u64,
        args: Vec<Value>,
    ) -> kelbo_ext::Result<Value> {
        if let Some(sv) = served(&self.app, capability, id) {
            return start_served(&self.app, &self.code, handle, sv, &args);
        }
        let h = self
            .host()
            .ok_or_else(|| kelbo_ext::Error::internal("node-host non è attivo"))?;
        h.call(
            "provider.start",
            json!({ "code": self.code, "capability": capability, "id": id, "handle": handle, "args": args }),
        )
        .map(|v| v["pid"].clone())
        .map_err(from_rpc)
    }

    fn provider_stop(&self, handle: u64, force: bool) {
        let served = started()
            .lock()
            .expect("started")
            .get(&(self.code.clone(), handle))
            .cloned();
        if let Some((code, global)) = served {
            if let Some(r) = self.app.upgrade().and_then(|s| s.extensions.native(&code)) {
                r.ext.served_stop(global, force);
            }
            return;
        }
        if let Some(h) = self.host() {
            let _ = h.call(
                "provider.stop",
                json!({ "code": self.code, "handle": handle, "force": force }),
            );
        }
    }

    fn data_dir(&self) -> PathBuf {
        let home = self
            .app
            .upgrade()
            .and_then(|s| s.runtime.get().map(|(_, h)| h.clone()))
            .unwrap_or_else(|| crate::env::Settings::from_env().home_dir());
        let d = home.join("data").join(&self.code);
        let _ = std::fs::create_dir_all(&d);
        d
    }

    // le estensioni JavaScript non offrono servizi al codice in Rust: solo quelle native
    fn require(&self, code: &str) -> bool {
        let Some(state) = self.app.upgrade() else {
            return false;
        };
        let declared = state.extensions.get(&self.code).is_some_and(|e| {
            e.manifest["dependencies"]
                .as_array()
                .is_some_and(|l| l.iter().any(|d| d["code"] == code))
        });
        if !declared {
            eprintln!(
                "[ext:{}] \"{code}\" non è tra le dipendenze in setting.json",
                self.code
            );
            return false;
        }
        state.extensions.native(code).is_some()
            && state.extensions.get(code).is_some_and(|e| e.usable())
    }

    fn dir(&self) -> PathBuf {
        self.app
            .upgrade()
            .and_then(|s| s.extensions.get(&self.code))
            .map(|e| e.dir.clone())
            .unwrap_or_default()
    }

    fn vault_state(&self) -> kelbo_ext::Result<String> {
        let state = self.state()?;
        state
            .vault
            .state()
            .map(str::to_string)
            .map_err(|e| foreign(&e))
    }

    fn vault_encrypt(&self, plaintext: &str) -> kelbo_ext::Result<Value> {
        self.state()?
            .vault
            .encrypt(plaintext)
            .map_err(|e| foreign(&e))
    }

    fn vault_decrypt(&self, bx: &Value) -> kelbo_ext::Result<String> {
        self.state()?.vault.decrypt(bx).map_err(|e| foreign(&e))
    }

    fn vault_is_record(&self, v: &Value) -> bool {
        !v.is_null() && crate::vault_crypto::valid_record(v)
    }

    fn vault_open_foreign(
        &self,
        record: &Value,
        password: Option<&Value>,
    ) -> kelbo_ext::Result<Option<u64>> {
        let state = self.state()?;
        let fut = state.vault.open_foreign(record.clone(), password.cloned());
        // i gestori nativi girano fuori dal runtime (spawn_blocking, thread propri): si aspetta lì
        let rt = state
            .runtime
            .get()
            .map(|(h, _)| h.clone())
            .ok_or_else(|| kelbo_ext::Error::internal("Kelbo non è ancora avviato"))?;
        let out = rt.block_on(fut);
        out.map(|h| h.map(|h| h as u64)).map_err(|e| foreign(&e))
    }

    fn vault_foreign_decrypt(&self, handle: u64, bx: &Value) -> kelbo_ext::Result<String> {
        self.state()?
            .vault
            .foreign_decrypt(handle as usize, bx)
            .map_err(|e| foreign(&e))
    }

    fn service_call(&self, code: &str, name: &str, args: &[Value]) -> kelbo_ext::Result<Value> {
        let state = self
            .app
            .upgrade()
            .ok_or_else(|| kelbo_ext::Error::internal("Kelbo si sta chiudendo"))?;
        if !self.require(code) {
            return Err(kelbo_ext::Error::internal(format!(
                "estensione {code} non attiva"
            )));
        }
        call_service(&state, code, name, args)
            .map_err(|e| kelbo_ext::Error::with_body(e.status.as_u16(), body_of(&e)))
    }
}

impl CoreCtx {
    fn state(&self) -> kelbo_ext::Result<Arc<AppState>> {
        self.app
            .upgrade()
            .ok_or_else(|| kelbo_ext::Error::internal("Kelbo si sta chiudendo"))
    }
}

/// I provider di una capacità offerti dalle estensioni in Rust avviate: (provider, handler)
fn native_providers(app: &Weak<AppState>, capability: &str) -> Vec<(Provider, String)> {
    let Some(state) = app.upgrade() else {
        return vec![];
    };
    let mut out: Vec<(Provider, String)> = vec![];
    for e in state.extensions.all().iter() {
        if !e.usable() || state.extensions.native(e.code()).is_none() {
            continue;
        }
        for pr in e.manifest["provides"].as_array().into_iter().flatten() {
            let id = crate::js::string(pr.get("id"));
            if pr["capability"] != capability || out.iter().any(|(p, _)| p.id == id) {
                continue;
            }
            // un'estensione che serve i provider come quelli JavaScript (in un processo a parte)
            // non ha l'oggetto: chi li usa li chiama con provider_call/invoke/start
            let native = !state
                .extensions
                .native(e.code())
                .is_some_and(|r| r.ext.serves_providers());
            out.push((
                Provider {
                    id,
                    title: pr["title"].clone(),
                    extension: e.code().to_string(),
                    native,
                },
                crate::js::string(pr.get("handler")),
            ));
        }
    }
    out
}

/// Un provider servito da un'estensione in Rust con `served_*` (in un processo a parte): la sua
/// estensione (codice e istanza) e il gestore
struct Served {
    code: String,
    r: Running,
    handler: String,
}

fn served(app: &Weak<AppState>, capability: &str, id: &str) -> Option<Served> {
    let (p, handler) = native_providers(app, capability)
        .into_iter()
        .find(|(p, _)| p.id == id && !p.native)?;
    let r = app.upgrade()?.extensions.native(&p.extension)?;
    Some(Served {
        code: p.extension,
        r,
        handler,
    })
}

/// L'errore di un provider con il messaggio del catalogo della sua estensione, come arriva da
/// node-host per quelli JavaScript (ogni stato fra 400 e 599, es. 502 e 503 di kubectl)
fn provider_error(r: &Running, e: kelbo_ext::Error) -> kelbo_ext::Error {
    if !e.internal && (400..600).contains(&e.status) {
        foreign(&api_error(&r.errors, &e))
    } else {
        e
    }
}

/// Processi avviati da provider serviti: (estensione che li usa, il suo handle) → (estensione
/// del provider, handle globale scelto dal core). Due estensioni possono scegliere lo stesso
/// handle, quello del provider no.
type StartedMap = Mutex<HashMap<(String, u64), (String, u64)>>;

fn started() -> &'static StartedMap {
    static STARTED: OnceLock<StartedMap> = OnceLock::new();
    STARTED.get_or_init(Default::default)
}

/// `start` di un provider servito per l'estensione `user`, che ha scelto `handle`
fn start_served(
    app: &Weak<AppState>,
    user: &str,
    handle: u64,
    sv: Served,
    args: &[Value],
) -> kelbo_ext::Result<Value> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let global = NEXT.fetch_add(1, Ordering::SeqCst);
    let key = (user.to_string(), handle);
    started()
        .lock()
        .expect("started")
        .insert(key.clone(), (sv.code.clone(), global));
    let (app2, user2) = (app.clone(), user.to_string());
    let events: kelbo_ext::ProviderEvents = Arc::new(move |ev: ProviderEvent| {
        if matches!(ev, ProviderEvent::Exit(_)) {
            let mut m = started().lock().expect("started");
            if m.get(&key).is_some_and(|(_, g)| *g == global) {
                m.remove(&key);
            }
        }
        if let Some(r) = app2.upgrade().and_then(|s| s.extensions.native(&user2)) {
            r.ext.provider_event(handle, ev);
        }
    });
    let out =
        sv.r.ext
            .served_start(&sv.handler, global, args, events)
            .map_err(|e| provider_error(&sv.r, e));
    if out.is_err() {
        let key = (user.to_string(), handle);
        let mut m = started().lock().expect("started");
        if m.get(&key).is_some_and(|(_, g)| *g == global) {
            m.remove(&key);
        }
    }
    out
}

/// Un errore del core (vault bloccato…) rimandato com'è dall'estensione
fn foreign(e: &ApiError) -> kelbo_ext::Error {
    kelbo_ext::Error::with_body(e.status.as_u16(), body_of(e))
}

/// Il vault avvisa anche le estensioni in Rust (`ctx.vault.register` di Kelbo 2): blocco e reset
pub struct VaultHooks(pub Weak<AppState>);

impl crate::vault::Hooks for VaultHooks {
    fn locked(&self) {
        let Some(state) = self.0.upgrade() else {
            return;
        };
        for (_, r) in state.extensions.natives() {
            r.ext.vault_lock();
        }
    }

    fn reset(&self, cfg: &crate::config::Cfg) -> Result<Map<String, Value>, ApiError> {
        let mut out = Map::new();
        let Some(state) = self.0.upgrade() else {
            return Ok(out);
        };
        for (code, r) in state.extensions.natives() {
            let owned = state
                .extensions
                .get(&code)
                .map(|e| e.config_keys())
                .unwrap_or_default();
            for (k, v) in r
                .ext
                .vault_reset(cfg)
                .map_err(|e| api_error(&r.errors, &e))?
            {
                if !owned.contains(&k) {
                    return Err(Errors::core()
                        .internal(&format!("[vault] {code} non può scrivere la sezione {k}")));
                }
                out.insert(k, v);
            }
        }
        Ok(out)
    }
}

/// Corpo `{ error, code, params, … }` di un errore del core
fn body_of(e: &ApiError) -> Map<String, Value> {
    match e.body() {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

pub fn api_error(errors: &Errors, e: &kelbo_ext::Error) -> ApiError {
    let status = StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    if let Some(body) = &e.body {
        let mut extra = body.clone();
        for k in ["error", "code", "params"] {
            extra.shift_remove(k);
        }
        return ApiError {
            status,
            code: crate::js::string(body.get("code")),
            message: crate::js::string(body.get("error")),
            params: body
                .get("params")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            extra,
        };
    }
    if e.internal {
        let mut out = Errors::core().internal(&crate::js::string(e.params.get("error")));
        // 502: il processo di un'estensione installata si sta riavviando
        if status == StatusCode::BAD_GATEWAY {
            out.status = status;
        }
        return out;
    }
    let mut out = errors.error(status, &e.name, e.params.clone());
    for (k, v) in &e.extra {
        if !matches!(k.as_str(), "error" | "code" | "params") {
            out.extra.insert(k.clone(), v.clone());
        }
    }
    out
}

/// `running()` delle estensioni native: `[{ code, key, params }]`
pub fn running(state: &AppState, code: &str) -> Vec<Value> {
    ext_call(state, code, "running", &Value::Null)
}

/// `running()` / `projectLinks(project)` di un'estensione nativa: `[{ code, key, params }]`
pub fn ext_call(state: &AppState, code: &str, func: &str, args: &Value) -> Vec<Value> {
    let Some(r) = state.extensions.native(code) else {
        return vec![];
    };
    let list = match func {
        "running" => r.ext.running(),
        "projectLinks" => r.ext.project_links(args.get(0).unwrap_or(&Value::Null)),
        _ => vec![],
    };
    list.into_iter()
        .filter(|l| l["key"].is_string())
        .map(|l| json!({ "code": code, "key": l["key"], "params": if l["params"].is_object() { l["params"].clone() } else { json!({}) } }))
        .collect()
}

/// I servizi di un'estensione nativa avviata, per `ctx.require()` di node-host
pub fn services(state: &AppState, code: &str) -> Value {
    let Some(r) = state.extensions.native(code) else {
        return Value::Null;
    };
    let Some(ext) = state.extensions.get(code).filter(|e| e.usable()) else {
        return Value::Null;
    };
    let list: Vec<Value> = r
        .ext
        .services()
        .iter()
        .map(|s| json!({ "name": s.name, "async": s.is_async }))
        .collect();
    // `backend.jsServices`: un file della cartella dell'estensione (niente percorsi)
    let module = ext.manifest["backend"]["jsServices"]
        .as_str()
        .filter(|f| {
            !f.is_empty() && f.ends_with(".js") && !f.contains(['/', '\\']) && !f.starts_with('.')
        })
        .map(|f| ext.dir.join(f))
        .filter(|p| p.is_file())
        .map_or(Value::Null, |p| json!(p.to_string_lossy()));
    json!({ "list": list, "module": module })
}

/// Un servizio di un'estensione nativa chiamato da un'estensione JavaScript
pub fn call_service(
    state: &AppState,
    code: &str,
    name: &str,
    args: &[Value],
) -> Result<Value, ApiError> {
    let Some(r) = state
        .extensions
        .native(code)
        .filter(|_| state.extensions.get(code).is_some_and(|e| e.usable()))
    else {
        return Err(state
            .errors
            .internal(&format!("estensione {code} non attiva")));
    };
    r.ext
        .service(name, args)
        .map_err(|e| api_error(&r.errors, &e))
}

/// Un evento di un processo di un provider, per l'estensione nativa che l'ha avviato
pub fn provider_event(state: &AppState, p: &Value) {
    let code = crate::js::string(p.get("code"));
    let Some(r) = state.extensions.native(&code) else {
        return;
    };
    let Some(handle) = p["handle"].as_u64() else {
        return;
    };
    let ev = match p["kind"].as_str() {
        Some("output") => ProviderEvent::Output(crate::js::string(p.get("data"))),
        Some("ready") => ProviderEvent::Ready,
        Some("exit") => ProviderEvent::Exit(Some(p["data"].clone()).filter(|v| !v.is_null())),
        _ => return,
    };
    r.ext.provider_event(handle, ev);
}

// ---- rotte ----

/// `decodeURIComponent`: None se la sequenza non è valida
fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Percorso di una rotta come path-to-regexp 0.1 (Express 4): segmenti `:nome`, maiuscole e
/// minuscole uguali, `/` finale facoltativa. Ok(None): non corrisponde; Err: parametro non
/// decodificabile (400 come Express).
fn matches(pattern: &str, path: &str) -> Result<Option<HashMap<String, String>>, String> {
    let trim = |p: &str| -> String {
        let t = p.strip_suffix('/').unwrap_or(p);
        if t.is_empty() { "/".into() } else { t.into() }
    };
    let (pattern, path) = (trim(pattern), trim(path));
    let ps: Vec<&str> = pattern.split('/').collect();
    let xs: Vec<&str> = path.split('/').collect();
    if ps.len() != xs.len() {
        return Ok(None);
    }
    let mut params = HashMap::new();
    for (p, x) in ps.iter().zip(&xs) {
        if let Some(name) = p.strip_prefix(':') {
            if x.is_empty() {
                return Ok(None);
            }
            let v = decode(x).ok_or_else(|| format!("Failed to decode param '{x}'"))?;
            params.insert(name.to_string(), v);
        } else if !p.eq_ignore_ascii_case(x) {
            return Ok(None);
        }
    }
    Ok(Some(params))
}

/// Query come `req.query` per i valori semplici: il primo valore di ogni chiave, `+` come spazio
fn query(q: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in q.unwrap_or("").split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let d = |s: &str| {
            let s = s.replace('+', " ");
            decode(&s).unwrap_or(s)
        };
        out.entry(d(k)).or_insert_with(|| d(v));
    }
    out
}

/// `/api/ext/<code>/…` di un'estensione nativa avviata: la risposta. None: non è nativa (va a
/// node-host).
pub async fn dispatch(
    state: Arc<AppState>,
    req: axum::extract::Request,
) -> Result<Response, axum::extract::Request> {
    let path = req.uri().path().to_string();
    let rest = path.strip_prefix("/api/ext/").unwrap_or("");
    let (code, sub) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let Some(running) = state.extensions.native(code) else {
        return Err(req);
    };
    let Some(ext) = state.extensions.get(code).filter(Ext::usable) else {
        return Ok(crate::host::express_404(req.method().as_str(), &path));
    };
    let method = req.method().clone();
    let mut found = None;
    for r in ext.manifest["backend"]["routes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let m = crate::js::string(r.get("method"));
        let same = m == method.as_str() || (method == Method::HEAD && m == "GET");
        if !same {
            continue;
        }
        match matches(&crate::js::string(r.get("path")), sub) {
            Ok(Some(params)) => {
                found = Some((
                    crate::js::string(r.get("handler")),
                    params,
                    r["stream"] == true,
                    r["download"] == true,
                ));
                break;
            }
            Ok(None) => {}
            Err(msg) => {
                let e = ApiError {
                    status: StatusCode::BAD_REQUEST,
                    code: String::new(),
                    message: msg,
                    params: Map::new(),
                    extra: Map::new(),
                };
                return Ok(e.into_response());
            }
        }
    }
    let Some((handler, params, stream, download)) = found else {
        return Ok(crate::host::express_404(method.as_str(), &path));
    };
    let q = query(req.uri().query());
    // `req.get(name)`: nomi in minuscolo, doppioni uniti con ", "
    let mut headers: HashMap<String, String> = HashMap::new();
    for (k, v) in req.headers() {
        let v = v.as_bytes().iter().map(|&b| b as char).collect::<String>();
        headers
            .entry(k.as_str().to_string())
            .and_modify(|e| {
                e.push_str(", ");
                e.push_str(&v);
            })
            .or_insert(v);
    }
    let body = match crate::body::JsonBody::from_request(req, &state).await {
        Ok(b) => b.0,
        Err(e) => return Ok(e.into_response()),
    };
    let request = Request {
        params,
        query: q,
        body,
        headers,
    };
    if download {
        return Ok(download_response(&state, running, handler, request).await);
    }
    if stream {
        // `ctx.sse(res)`: lo stream si apre se il gestore torna senza errori
        let (tx, rx) = tokio::sync::mpsc::channel(4096);
        let sse = Arc::new(CoreSse {
            tx: Mutex::new(Some(tx)),
            closed: AtomicBool::new(false),
        });
        let out = tokio::task::spawn_blocking(move || {
            running
                .ext
                .stream(&handler, &request, sse)
                .map_err(|e| failure(&running.errors, &e))
        })
        .await;
        return Ok(match out {
            Ok(Ok(())) => crate::events::sse_response(rx),
            Ok(Err(e)) => e,
            Err(e) => state.errors.internal(&e.to_string()).into_response(),
        });
    }
    let out = tokio::task::spawn_blocking(move || {
        running
            .ext
            .route(&handler, &request)
            .map_err(|e| failure(&running.errors, &e))
    })
    .await;
    Ok(match out {
        Ok(Ok(v)) => axum::Json(v).into_response(),
        Ok(Err(e)) => e,
        Err(e) => state.errors.internal(&e.to_string()).into_response(),
    })
}

/// La risposta di un gestore che non è andato a buon fine: un errore, o una risposta con lo
/// stato e il corpo scelti dall'estensione (`Error::reply`)
fn failure(errors: &Errors, e: &kelbo_ext::Error) -> Response {
    if e.raw {
        let status = StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = Value::Object(e.body.clone().unwrap_or_default());
        return (status, axum::Json(body)).into_response();
    }
    api_error(errors, e).into_response()
}

/// Rotta `"download": true`: il gestore sceglie stato e intestazioni, poi scrive il corpo a
/// pezzi; se fallisce prima delle intestazioni, la risposta è l'errore
async fn download_response(
    state: &AppState,
    running: Running,
    handler: String,
    request: Request,
) -> Response {
    let (head_tx, head_rx) = tokio::sync::oneshot::channel();
    let (tx, rx) = tokio::sync::mpsc::channel::<Chunk>(8);
    let body = Arc::new(CoreBody {
        head: Mutex::new(Some(head_tx)),
        tx: Mutex::new(Some(tx)),
        closed: AtomicBool::new(false),
    });
    let task = tokio::task::spawn_blocking(move || {
        let out = running
            .ext
            .download(&handler, &request, body.clone())
            .map_err(|e| failure(&running.errors, &e));
        let head_sent = body.head.lock().expect("download").take().is_none();
        let tx = body.tx.lock().expect("download").take();
        // errore dopo le intestazioni: la risposta si interrompe (come res.destroy di Express),
        // il client non scambia un file troncato per uno completo
        if let (Err(_), true, Some(tx)) = (&out, head_sent, tx) {
            let _ = tx.blocking_send(Err(std::io::Error::other("download interrotto")));
        }
        out
    });
    match head_rx.await {
        Ok((status, headers)) => {
            let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
            let mut res = Response::new(axum::body::Body::from_stream(stream));
            *res.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
            for (k, v) in headers {
                if let (Ok(k), Ok(v)) = (
                    axum::http::HeaderName::from_bytes(k.as_bytes()),
                    axum::http::HeaderValue::from_str(&v),
                ) {
                    res.headers_mut().insert(k, v);
                }
            }
            res
        }
        Err(_) => match task.await {
            Ok(Ok(())) => StatusCode::OK.into_response(),
            Ok(Err(e)) => e,
            Err(e) => state.errors.internal(&e.to_string()).into_response(),
        },
    }
}

/// Stato e intestazioni della risposta, mandati una volta
type Head = (u16, Vec<(String, String)>);

/// Un pezzo del corpo, o l'errore che interrompe la risposta
type Chunk = std::result::Result<axum::body::Bytes, std::io::Error>;

/// Il corpo di una rotta `"download": true`
struct CoreBody {
    head: Mutex<Option<tokio::sync::oneshot::Sender<Head>>>,
    tx: Mutex<Option<tokio::sync::mpsc::Sender<Chunk>>>,
    closed: AtomicBool,
}

impl kelbo_ext::Body for CoreBody {
    fn head(&self, status: u16, headers: Vec<(String, String)>) {
        if let Some(h) = self.head.lock().expect("download").take() {
            let _ = h.send((status, headers));
        }
    }
    // dal thread del gestore: aspetta finché il client legge (backpressure)
    fn write(&self, chunk: &[u8]) -> bool {
        let tx = self.tx.lock().expect("download").clone();
        let Some(tx) = tx else { return false };
        if tx
            .blocking_send(Ok(axum::body::Bytes::copy_from_slice(chunk)))
            .is_err()
        {
            self.closed.store(true, Ordering::SeqCst);
            return false;
        }
        true
    }
    fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
            || self
                .tx
                .lock()
                .expect("download")
                .as_ref()
                .is_none_or(|t| t.is_closed())
    }
}

use axum::extract::FromRequest;

/// Lo stream SSE di una rotta nativa: righe già pronte verso `events::sse_response`
struct CoreSse {
    /// None dopo `end()`: lo stream finisce quando il canale si chiude
    tx: Mutex<Option<tokio::sync::mpsc::Sender<axum::body::Bytes>>>,
    closed: AtomicBool,
}

impl CoreSse {
    fn write(&self, b: axum::body::Bytes) -> bool {
        use tokio::sync::mpsc::error::TrySendError;
        let tx = self.tx.lock().expect("sse");
        let Some(tx) = tx.as_ref() else { return false };
        match tx.try_send(b) {
            Ok(()) => true,
            // client lento: la riga si perde, lo stream resta
            Err(TrySendError::Full(_)) => true,
            Err(TrySendError::Closed(_)) => {
                self.closed.store(true, Ordering::SeqCst);
                false
            }
        }
    }
}

impl kelbo_ext::Sse for CoreSse {
    fn send(&self, kind: &str, data: Value) -> bool {
        self.write(crate::events::sse_line(kind, &data))
    }
    fn comment(&self, text: &str) -> bool {
        let text = text.replace(['\r', '\n'], " ");
        self.write(axum::body::Bytes::from(format!(": {text}\n\n")))
    }
    fn closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
            || self
                .tx
                .lock()
                .expect("sse")
                .as_ref()
                .is_none_or(|t| t.is_closed())
    }
    fn send_id(&self, kind: &str, data: Value, id: &str) -> bool {
        let ok = !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
        if !ok {
            return self.send(kind, data);
        }
        let line = crate::events::sse_line(kind, &data);
        let mut b = format!("id: {id}\n").into_bytes();
        b.extend_from_slice(&line);
        self.write(axum::body::Bytes::from(b))
    }
    fn end(&self) {
        self.tx.lock().expect("sse").take();
    }
}

// ---- strumenti MCP ----

const MCP_MAX_TEXT: usize = 20000;

/// Risultato di uno strumento come `toolResult` di node-host
fn tool_result(value: Value) -> Value {
    let data = match value {
        Value::Object(_) => value,
        other => json!({ "result": other }),
    };
    let mut text = crate::js::stringify_pretty(&data);
    if text.encode_utf16().count() > MCP_MAX_TEXT {
        let cut: Vec<u16> = text.encode_utf16().take(MCP_MAX_TEXT).collect();
        text = String::from_utf16_lossy(&cut) + "\n… (truncated)";
    }
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": data })
}

/// Uno strumento di un'estensione nativa: None se l'estensione non è nativa
pub fn call_tool(state: &AppState, code: &str, handler: &str, args: Value) -> Option<Value> {
    let running = state.extensions.native(code)?;
    let args = if args.is_object() { args } else { json!({}) };
    Some(match running.ext.tool(handler, &args) {
        Ok(v) => tool_result(v),
        Err(e) => crate::mcp::tool_error(api_error(&running.errors, &e)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotte_come_express() {
        let m = |p: &str, x: &str| matches(p, x).unwrap();
        let ps = m(
            "/projects/:id/files/:file/value",
            "/Projects/a%20b/files/..%2Fx/value/",
        )
        .unwrap();
        assert_eq!((ps["id"].as_str(), ps["file"].as_str()), ("a b", "../x"));
        assert!(m("/projects/:id", "/projects").is_none());
        assert!(m("/projects/:id", "/projects/a/b").is_none());
        assert!(m("/projects", "/projects/").is_some());
        assert!(m("/", "/").is_some());
        assert!(matches("/p/:id", "/p/%E0%A4%A").is_err());
        let q = query(Some("key=A%3Db&key=c&x=a+b&flag"));
        assert_eq!((q["key"].as_str(), q["x"].as_str()), ("A=b", "a b"));
        assert_eq!(q["flag"], "");
    }

    #[test]
    fn risultato_degli_strumenti() {
        assert_eq!(
            tool_result(json!(3))["structuredContent"],
            json!({ "result": 3 })
        );
        let big = tool_result(json!({ "t": "x".repeat(30000) }));
        assert!(
            big["content"][0]["text"]
                .as_str()
                .unwrap()
                .ends_with("… (truncated)")
        );
    }
}
