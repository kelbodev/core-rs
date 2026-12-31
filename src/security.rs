//! Sicurezza, come `lib/security.js` di Kelbo 2: l'API esegue ssh, npm, git… e accetta solo
//! richieste dalla UI locale.
//! - anti DNS rebinding: header Host solo `127.0.0.1:<porta>` o `localhost:<porta>` (421)
//! - anti CSRF: Origin (o, senza Origin, il Referer delle scritture) solo della UI stessa (403)
//! - su /api le scritture (POST, PUT, PATCH) solo con un corpo JSON (415): i form HTML di altri
//!   siti possono mandare solo tipi "semplici"
//! - header di sicurezza e CSP su ogni risposta

use crate::app::AppState;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

// La CSP ammette script inline (la UI usa onclick inline) e cdnjs per le librerie delle
// estensioni (Swagger UI); connect-src resta aperto per il "Try it out" di Swagger.
pub const CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline' https://cdnjs.cloudflare.com; style-src 'self' 'unsafe-inline' https://cdnjs.cloudflare.com; img-src 'self' data:; font-src 'self' data:; connect-src 'self' http: https:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

pub(crate) fn allowed_origin(port: u16, origin: &str) -> bool {
    origin == format!("http://127.0.0.1:{port}") || origin == format!("http://localhost:{port}")
}

/// Origine (`schema://host[:porta]`) di un URL assoluto, in minuscolo; None se non è un URL.
fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host.is_empty() {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let host = host.to_ascii_lowercase();
    // la porta predefinita dello schema non fa parte dell'origine (come new URL())
    let host = match (
        scheme.as_str(),
        host.strip_suffix(":80"),
        host.strip_suffix(":443"),
    ) {
        ("http", Some(h), _) => h.to_string(),
        ("https", _, Some(h)) => h.to_string(),
        _ => host,
    };
    Some(format!("{scheme}://{host}"))
}

// Come req.is('application/json') di Express: tipo giusto (parametri esclusi) e un corpo
// (Content-Length > 0 o Transfer-Encoding); senza corpo la richiesta non è JSON
fn is_json_body(headers: &HeaderMap) -> bool {
    let has_body = headers.contains_key(header::TRANSFER_ENCODING)
        || headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .is_some_and(|n| n > 0);
    let json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
        .unwrap_or(false);
    has_body && json
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

pub async fn guard(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    let mut res = match check(&state, &req) {
        Some(refused) => refused,
        None => next.run(req).await,
    };
    // come in Kelbo 2 (impostati prima delle rotte): una risposta che ne porta già uno lo tiene
    // (le estensioni restringono la CSP di una pagina, per esempio con sandbox)
    let h = res.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, CSP),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            header::HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin",
        ),
        (
            header::HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
    ] {
        h.entry(name).or_insert(HeaderValue::from_static(value));
    }
    res
}

// La risposta di rifiuto, o None se la richiesta passa
fn check(state: &AppState, req: &Request) -> Option<Response> {
    let headers = req.headers();
    let port = state.port;
    let host = header_str(headers, header::HOST)
        .unwrap_or("")
        .to_ascii_lowercase();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return Some(
            state
                .errors
                .simple(StatusCode::MISDIRECTED_REQUEST, "host_not_allowed")
                .into_response(),
        );
    }
    let unsafe_method = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    match header_str(headers, header::ORIGIN) {
        Some(origin) if !allowed_origin(port, origin) => {
            return Some(
                state
                    .errors
                    .simple(StatusCode::FORBIDDEN, "origin_not_allowed")
                    .into_response(),
            );
        }
        None if unsafe_method => {
            if let Some(referer) = header_str(headers, header::REFERER) {
                // un Referer che non è un URL non è della UI
                if !origin_of(referer).is_some_and(|o| allowed_origin(port, &o)) {
                    return Some(
                        state
                            .errors
                            .simple(StatusCode::FORBIDDEN, "origin_not_allowed")
                            .into_response(),
                    );
                }
            }
        }
        _ => {}
    }
    let path = req.uri().path();
    let api = path == "/api" || path.starts_with("/api/");
    if api
        && matches!(*req.method(), Method::POST | Method::PUT | Method::PATCH)
        && !is_json_body(headers)
    {
        return Some(
            state
                .errors
                .simple(StatusCode::UNSUPPORTED_MEDIA_TYPE, "json_required")
                .into_response(),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origine_di_un_url() {
        assert_eq!(
            origin_of("http://LocalHost:3500/a?b").as_deref(),
            Some("http://localhost:3500")
        );
        assert_eq!(
            origin_of("https://u:p@evil.example:443/x").as_deref(),
            Some("https://evil.example")
        );
        assert_eq!(
            origin_of("http://127.0.0.1:80").as_deref(),
            Some("http://127.0.0.1")
        );
        assert_eq!(origin_of("non un url"), None);
        assert_eq!(origin_of("http:///x"), None);
    }
}
