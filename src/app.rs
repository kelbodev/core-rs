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
        Arc::new(AppState {
            port,
            errors: Errors::core(),
            vault: Vault::new(store.clone()),
            extensions: Extensions::new(dirs, store.clone()),
            store,
            events: Events::default(),
            tools: Tools::default(),
            traits: Traits::default(),
            host: std::sync::RwLock::new(None),
            client: hyper_util::client::legacy::Client::builder(
                hyper_util::rt::TokioExecutor::new(),
            )
            .build_http(),
        })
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
                |axum::extract::State(s): axum::extract::State<Arc<AppState>>, req: Request| {
                    crate::host::proxy(s, req)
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
        if self.extensions.wants_backend() {
            match crate::host::Host::start(self, home) {
                Ok(h) => {
                    self.extensions
                        .set_backend(Arc::new(crate::host::NodeBackend(h.clone())));
                    self.vault.set_hooks(h.clone());
                    *self.host.write().expect("host") = Some(h);
                }
                Err(e) => {
                    eprintln!("[node-host] {e}");
                    self.extensions.set_unavailable(&e);
                }
            }
        }
        self.extensions.load();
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
