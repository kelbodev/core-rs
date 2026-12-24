//! Corpo JSON delle richieste come `express.json({ limit: '16mb' })` di Kelbo 2: senza corpo, o
//! non JSON, vale `{}`; solo oggetti e liste (strict); oltre 16 MB 413; JSON non valido 400.

use crate::app::{AppState, BODY_LIMIT};
use crate::errors::ApiError;
use axum::extract::{FromRequest, Request};
use axum::http::{StatusCode, header};
use serde_json::{Map, Value, json};
use std::sync::Arc;

pub struct JsonBody(pub Value);

fn too_large() -> ApiError {
    // come body-parser: solo il messaggio, senza codice
    ApiError {
        status: StatusCode::PAYLOAD_TOO_LARGE,
        code: String::new(),
        message: "request entity too large".into(),
        params: Map::new(),
        extra: Map::new(),
    }
}

impl FromRequest<Arc<AppState>> for JsonBody {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &Arc<AppState>) -> Result<Self, ApiError> {
        let headers = req.headers();
        let is_json = headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                v.split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("application/json")
            });
        let declared = headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<usize>().ok());
        if declared.is_some_and(|n| n > BODY_LIMIT) {
            return Err(too_large());
        }
        if !is_json {
            return Ok(JsonBody(json!({})));
        }
        let bytes = axum::body::to_bytes(req.into_body(), BODY_LIMIT)
            .await
            .map_err(|_| too_large())?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| state.errors.simple(StatusCode::BAD_REQUEST, "json_invalid"))?;
        let first = text
            .trim_start_matches([' ', '\t', '\n', '\r'])
            .chars()
            .next();
        match first {
            None => Ok(JsonBody(json!({}))),
            Some('{' | '[') => serde_json::from_str(text)
                .map(JsonBody)
                .map_err(|_| state.errors.simple(StatusCode::BAD_REQUEST, "json_invalid")),
            Some(_) => Err(state.errors.simple(StatusCode::BAD_REQUEST, "json_invalid")),
        }
    }
}
