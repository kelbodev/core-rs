//! Il server HTTP: sicurezza davanti a tutto, poi le API e i file del frontend (incorporati).

use crate::errors::Errors;
use crate::{assets, security};
use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use serde_json::{Value, json};
use std::sync::Arc;

/// Corpo delle richieste fino a 16 MB, come Kelbo 2: l'Editor salva e manda ai language server
/// file fino a 2 MB (6 volte tanto nel JSON nel caso peggiore).
pub const BODY_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub struct AppState {
    pub port: u16,
    pub errors: Errors,
}

impl AppState {
    pub fn new(port: u16) -> Arc<Self> {
        Arc::new(AppState {
            port,
            errors: Errors::core(),
        })
    }
}

// GET /api/core/i18n/languages → { source, languages } (per ora le lingue del core)
async fn languages() -> Json<Value> {
    Json(json!({ "source": crate::errors::SOURCE_LANG, "languages": crate::i18n::languages() }))
}

// i file del frontend solo con GET e HEAD; il resto che nessuna rotta prende è 404, come Express
async fn fallback(req: Request) -> axum::response::Response {
    if matches!(*req.method(), Method::GET | Method::HEAD)
        && let Some(res) = assets::serve(&req)
    {
        return res;
    }
    StatusCode::NOT_FOUND.into_response()
}

pub fn router(state: Arc<AppState>) -> Router {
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
