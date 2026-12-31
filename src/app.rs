//! Il server HTTP: sicurezza davanti a tutto, poi le API e i file del frontend (incorporati).

use crate::config::Store;
use crate::errors::Errors;
use crate::events::Events;
use crate::extensions::Extensions;
use crate::projects::Traits;
use crate::system::Tools;
use crate::vault::Vault;
use crate::{assets, config, layout, projects, security, vault};
use axum::Router;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{Method, StatusCode};
use axum::response::IntoResponse;
use std::path::PathBuf;
use std::sync::Arc;

/// Corpo delle richieste fino a 16 MB, come Kelbo 2: l'Editor salva e manda ai language server
/// file fino a 2 MB (6 volte tanto nel JSON nel caso peggiore).
pub const BODY_LIMIT: usize = 16 * 1024 * 1024;

pub struct AppState {
    pub port: u16,
    pub errors: Errors,
    pub store: Arc<Store>,
    pub vault: Vault,
    pub events: Events,
    pub tools: Tools,
    pub traits: Traits,
    pub extensions: Extensions,
    /// node-host, se qualche estensione ha un backend JavaScript
    pub host: std::sync::RwLock<Option<Arc<crate::host::Host>>>,
    /// Installazione delle estensioni: anteprime, cataloghi, ultimo controllo degli aggiornamenti
    pub installer: crate::install::Installer,
    /// Aggiornamento di Kelbo stesso dalle release
    pub updater: crate::update::Updater,
    /// node-host è caduto e si sta riavviando
    pub host_restarting: std::sync::atomic::AtomicBool,
    pub(crate) runtime: std::sync::OnceLock<(tokio::runtime::Handle, std::path::PathBuf)>,
    pub client: hyper_util::client::legacy::Client<
        hyper_util::client::legacy::connect::HttpConnector,
        axum::body::Body,
    >,
}

impl AppState {
    /// Sezioni del core nell'ordine di Kelbo 2 (quello di un config.json nuovo)
    pub fn new(port: u16, config_path: PathBuf) -> Arc<Self> {
        Self::with_extensions(port, config_path, vec![])
    }

    /// `dirs`: cartelle delle estensioni con la loro origine ("builtin", "installed")
    pub fn with_extensions(
        port: u16,
        config_path: PathBuf,
        dirs: Vec<(PathBuf, String)>,
    ) -> Arc<Self> {
        let store = Arc::new(Store::new(config_path, Errors::core()));
        store.register("vault", vault::section());
        store.register("extensions", config::extensions_section());
        store.register("projectFolders", projects::folders_section());
        store.register("projects", projects::projects_section());
        store.register("layout", layout::section());
        // ~/.kelbo: la cartella sopra quella delle installate (lock file, backup, staging)
        let home = dirs
            .iter()
            .find(|(_, src)| src == "installed")
            .and_then(|(d, _)| d.parent().map(std::path::Path::to_path_buf))
            .unwrap_or_else(|| crate::env::Settings::from_env().home_dir());
        let state = Arc::new(AppState {
            updater: crate::update::Updater::new(home.clone()),
            installer: crate::install::Installer::new(home),
            port,
            errors: Errors::core(),
            vault: Vault::new(store.clone()),
            extensions: Extensions::new(dirs, store.clone()),
            store,
            events: Events::default(),
            tools: Tools::default(),
            traits: Traits::default(),
            host: std::sync::RwLock::new(None),
            host_restarting: std::sync::atomic::AtomicBool::new(false),
            runtime: std::sync::OnceLock::new(),
            client: hyper_util::client::legacy::Client::builder(
                hyper_util::rt::TokioExecutor::new(),
            )
            .build_http(),
        });
        state.extensions.set_app(Arc::downgrade(&state));
        state
            .vault
            .set_native_hooks(Arc::new(crate::native::VaultHooks(Arc::downgrade(&state))));
        // tratti dei progetti portati dalle estensioni attive (accese, spente o ricaricate valgono subito)
        let weak = Arc::downgrade(&state);
        state.traits.set_source(Arc::new(move || {
            let Some(s) = weak.upgrade() else {
                return vec![];
            };
            s.extension_traits()
        }));
        state
    }

    fn extension_traits(self: &Arc<Self>) -> Vec<crate::projects::ExtTrait> {
        let mut out = Vec::new();
        for e in self
            .extensions
            .all()
            .iter()
            .filter(|e| e.usable() && !e.duplicate)
        {
            for tr in e.manifest["projectTraits"].as_array().into_iter().flatten() {
                let strings = |k: &str| -> Vec<String> {
                    tr[k]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                };
                let (code, id) = (e.code().to_string(), crate::js::string(tr.get("id")));
                let detect: Option<crate::projects::DetectFn> = if tr["detect"] == true {
                    let weak = Arc::downgrade(self);
                    let (code, id) = (code.clone(), id.clone());
                    Some(Arc::new(move |dir: &std::path::Path| {
                        let Some(state) = weak.upgrade() else {
                            return false;
                        };
                        // un'estensione in Rust (compilata o eseguibile) risponde da sé
                        if let Some(r) = state.extensions.native(&code) {
                            return r.ext.detect_trait(&id, dir);
                        }
                        let host = state.host.read().expect("host").clone();
                        host.and_then(|h| {
                            h.call(
                                "trait.detect",
                                serde_json::json!({ "code": code, "id": id, "dir": dir }),
                            )
                            .ok()
                        }) == Some(serde_json::Value::Bool(true))
                    }))
                } else {
                    None
                };
                out.push(crate::projects::ExtTrait {
                    id,
                    label: tr["label"].clone(),
                    source: code,
                    files: strings("files"),
                    dependencies: strings("dependencies"),
                    detect,
                });
            }
        }
        out
    }

    /// `projectLinks(progetto)` / `running()` delle estensioni attive: `[{ code, key, params }]`
    /// (tradotte con il catalogo dell'estensione); un errore di una non ferma le altre
    pub fn ext_call(&self, func: &str, args: serde_json::Value) -> Vec<serde_json::Value> {
        let host = self.host.read().expect("host").clone();
        let mut out = Vec::new();
        for e in self
            .extensions
            .all()
            .iter()
            .filter(|e| e.usable() && !e.duplicate)
        {
            if !e.backend.as_ref().is_some_and(|b| b.has.contains(func)) {
                continue;
            }
            if crate::native::wanted(&e.manifest) {
                out.extend(crate::native::ext_call(self, e.code(), func, &args));
                continue;
            }
            let Some(host) = &host else { continue };
            match host.call(
                "ext.call",
                serde_json::json!({ "code": e.code(), "fn": func, "args": args }),
            ) {
                Ok(list) => {
                    for l in list.as_array().into_iter().flatten() {
                        out.push(serde_json::json!({ "code": e.code(), "key": l["key"], "params": l["params"] }));
                    }
                }
                Err(err) => eprintln!("[ext:{}] {func}: {}", e.code(), err.message),
            }
        }
        out
    }
}

// i file del frontend solo con GET e HEAD; il resto che nessuna rotta prende è 404, come Express
async fn fallback(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    req: Request,
) -> axum::response::Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return StatusCode::NOT_FOUND.into_response();
    }
    // /ext/<codice>/<file>: solo i file dichiarati nel manifest (mai server.js o altro)
    if let Some(path) = assets::safe_path(&req)
        && let Some(rest) = path.strip_prefix("ext/")
        && let Some((code, file)) = rest.split_once('/')
        && let Some(disk) = state.extensions.frontend_file(code, file)
        && let Some(res) = assets::serve_disk(&req, &disk)
    {
        return res;
    }
    if let Some(res) = assets::serve(&req) {
        return res;
    }
    StatusCode::NOT_FOUND.into_response()
}

pub fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .nest("/api/core", crate::routes::router())
        .route(
            "/api/ext/{*rest}",
            axum::routing::any(
                |axum::extract::State(s): axum::extract::State<Arc<AppState>>, req: Request| async move {
                    // estensioni in Rust nel processo, le altre verso node-host
                    match crate::native::dispatch(s.clone(), req).await {
                        Ok(res) => res,
                        Err(req) => crate::host::proxy(s, req).await,
                    }
                },
            ),
        )
        // server MCP per gli agenti (token bearer, nessuna richiesta da browser)
        .route(
            "/mcp",
            axum::routing::any(
                |axum::extract::State(s): axum::extract::State<Arc<AppState>>,
                 method: axum::http::Method,
                 headers: axum::http::HeaderMap,
                 body: axum::body::Bytes| {
                    crate::mcp::handle(s, method, headers, body)
                },
            ),
        )
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            security::guard,
        ))
        .with_state(state)
}

impl AppState {
    /// Avvia node-host se qualche estensione accesa ha un backend, poi le estensioni
    pub fn load_extensions(self: &Arc<Self>, home: &std::path::Path) {
        let _ = self
            .runtime
            .set((tokio::runtime::Handle::current(), home.to_path_buf()));
        if self.extensions.wants_backend() {
            match self.start_host() {
                Ok(h) => self
                    .extensions
                    .set_backend(Arc::new(crate::host::NodeBackend(h))),
                Err(e) => {
                    eprintln!("[node-host] {e}");
                    self.extensions.set_unavailable(&e);
                }
            }
        }
        self.extensions.load();
        crate::admin::migrate_legacy(self);
        self.updater.cleanup();
        // aggiornamenti (installate e Kelbo stesso): un minuto dopo l'avvio, poi ogni 30 minuti, ma solo
        // con la macchina scarica; se resta occupata si riprova ogni 5 minuti e dopo 2 ore si fa
        // comunque. Le pagine ricevono lo stato con l'evento core:updates
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            use std::time::{Duration, Instant};
            let mut wait = Duration::from_secs(60);
            loop {
                std::thread::sleep(wait);
                let due = Instant::now();
                while !crate::update::system_idle() && due.elapsed() < Duration::from_secs(2 * 3600)
                {
                    std::thread::sleep(Duration::from_secs(300));
                }
                let Some(s) = weak.upgrade() else { return };
                crate::admin::run_check(&s);
                drop(s);
                wait = Duration::from_secs(30 * 60);
            }
        });
    }

    /// node-host avviato se un'estensione ora ne ha bisogno (installata, accesa o ricaricata
    /// quando nessun'altra aveva un backend)
    pub fn ensure_host(self: &Arc<Self>) {
        use std::sync::atomic::Ordering;
        if self.host.read().expect("host").is_some()
            || self.host_restarting.load(Ordering::SeqCst)
            || self.runtime.get().is_none()
            || !self.extensions.wants_backend()
        {
            return;
        }
        match self.start_host() {
            Ok(h) => self
                .extensions
                .set_backend(Arc::new(crate::host::NodeBackend(h))),
            Err(e) => {
                eprintln!("[node-host] {e}");
                self.extensions.set_unavailable(&e);
            }
        }
    }

    fn start_host(self: &Arc<Self>) -> Result<Arc<crate::host::Host>, String> {
        let (rt, home) = self.runtime.get().ok_or("runtime")?.clone();
        let h = crate::host::Host::start(self, &home, rt)?;
        self.vault.set_hooks(h.clone());
        *self.host.write().expect("host") = Some(h.clone());
        Ok(h)
    }

    /// node-host è terminato da solo: estensioni ferme, poi node-host di nuovo con attese
    /// crescenti (1 s, 2 s, 4 s… fino a 30 s) e le estensioni ripartono
    pub fn host_lost(self: &Arc<Self>) {
        use std::sync::atomic::Ordering;
        if self.host_restarting.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.host.write().expect("host") = None;
        eprintln!("[node-host] terminato: riavvio");
        let me = self.clone();
        std::thread::spawn(move || {
            let codes = me
                .extensions
                .backends_lost("node-host è terminato, riavvio in corso");
            let mut wait = std::time::Duration::from_secs(1);
            loop {
                std::thread::sleep(wait);
                match me.start_host() {
                    Ok(h) => {
                        me.extensions
                            .backends_back(Arc::new(crate::host::NodeBackend(h)), &codes);
                        me.host_restarting.store(false, Ordering::SeqCst);
                        eprintln!("[node-host] di nuovo attivo");
                        return;
                    }
                    Err(e) => {
                        eprintln!("[node-host] {e}");
                        wait = (wait * 2).min(std::time::Duration::from_secs(30));
                    }
                }
            }
        });
    }

    /// Kelbo si ferma: ogni `shutdown()` delle estensioni, poi node-host esce
    pub fn shutdown(&self) {
        self.extensions.shutdown();
        if let Some(h) = self.host.write().expect("host").take() {
            h.shutdown();
        }
    }
}

/// Il server fino a `shutdown`.
pub async fn serve(
    listener: tokio::net::TcpListener,
    state: Arc<AppState>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown)
        .await
}
