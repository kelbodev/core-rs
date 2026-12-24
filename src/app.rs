//! Il server HTTP: sicurezza davanti a tutto, poi le API e i file del frontend (`public/`).

use crate::errors::Errors;
use crate::security;
use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;
use tower_http::services::ServeDir;

/// Corpo delle richieste fino a 16 MB, come Kelbo 2: l'Editor salva e manda ai language server
/// file fino a 2 MB (6 volte tanto nel JSON nel caso peggiore).
pub const BODY_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub struct AppState {
    pub port: u16,
    pub public: PathBuf,
    pub errors: Errors,
}

impl AppState {
    pub fn new(port: u16, public: &Path) -> Arc<Self> {
        Arc::new(AppState {
            port,
            public: public.to_path_buf(),
            errors: Errors::core(public),
        })
    }
}

// GET /api/core/i18n/languages → { source, languages } (per ora le lingue del core)
async fn languages(State(state): State<Arc<AppState>>) -> Json<Value> {
    let list = crate::i18n::languages(&state.public.join("core/i18n"));
    Json(json!({ "source": crate::errors::SOURCE_LANG, "languages": list }))
}

pub fn router(state: Arc<AppState>) -> Router {
    let files = ServeDir::new(&state.public).append_index_html_on_directories(true);
    // i file del frontend solo con GET e HEAD; il resto che nessuna rotta prende è 404, come Express
    let fallback = move |req: Request| {
        let files = files.clone();
        async move {
            if matches!(*req.method(), Method::GET | Method::HEAD) {
                files.oneshot(req).await.into_response()
            } else {
                StatusCode::NOT_FOUND.into_response()
            }
        }
    };
    Router::new()
        .route("/api/core/i18n/languages", get(languages))
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            security::guard,
        ))
        .with_state(state)
}
