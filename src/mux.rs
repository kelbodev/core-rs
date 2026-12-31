//! Gli stream delle estensioni di una pagina su una sola connessione.
//!
//! Con HTTP/1.1 il browser tiene poche connessioni per server: ogni `EventSource` aperto (le
//! sessioni del terminale, l'output di npm, i file guardati dall'editor…) ne occupa una finché
//! resta aperto, e quando sono tutte occupate le altre richieste della pagina restano in coda.
//! La shell apre invece un solo stream (`GET /api/core/mux`) e ci fa passare gli altri: il core
//! apre lo stream dell'estensione al suo interno (`POST /api/core/mux/{id}/open`) e ne inoltra
//! gli eventi con il numero che la pagina gli ha dato; `close` lo chiude.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::StreamExt;

use crate::app::AppState;

/// stream aperti da una pagina, e pagine aperte insieme
const MAX_SUBS: usize = 256;
const MAX_MUXES: usize = 64;
/// un evento più lungo di così non è di una UI: lo stream si chiude
const MAX_EVENT: usize = 8 * 1024 * 1024;

struct Mux {
    tx: mpsc::Sender<Bytes>,
    subs: HashMap<u64, tokio::task::AbortHandle>,
}

fn muxes() -> &'static Mutex<HashMap<u64, Mux>> {
    static M: OnceLock<Mutex<HashMap<u64, Mux>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

static NEXT: AtomicU64 = AtomicU64::new(1);

fn frame(v: &Value) -> Bytes {
    Bytes::from(format!("data: {v}\n\n"))
}

/// `GET /api/core/mux`: lo stream della pagina; il primo evento è `{ mux: id }`
pub async fn open_mux() -> Response {
    let (tx, rx) = mpsc::channel(4096);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    {
        let mut all = muxes().lock().expect("mux");
        if all.len() >= MAX_MUXES {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        all.insert(
            id,
            Mux {
                tx: tx.clone(),
                subs: HashMap::new(),
            },
        );
    }
    let _ = tx.try_send(frame(&json!({ "mux": id })));
    // la pagina se ne va: si chiudono anche i suoi stream
    let watch = tx.clone();
    drop(tx);
    tokio::spawn(async move {
        watch.closed().await;
        if let Some(m) = muxes().lock().expect("mux").remove(&id) {
            for (_, task) in m.subs {
                task.abort();
            }
        }
    });
    crate::events::sse_response(rx)
}

/// Il percorso di uno stream di un'estensione: solo `/api/ext/…`, senza salti di cartella
pub(crate) fn valid_path(p: &str) -> bool {
    p.len() <= 4096
        && p.starts_with("/api/ext/")
        && !p
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'#')
        && !p.split(['/', '?']).next_back().is_some_and(|_| {
            p.split('?')
                .next()
                .unwrap_or("")
                .split('/')
                .any(|s| s == ".." || s == ".")
        })
        && p.parse::<axum::http::Uri>().is_ok()
}

pub(crate) fn valid_last_id(v: &str) -> bool {
    (1..=64).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_graphic())
}

/// `POST /api/core/mux/{id}/open` `{ sub, path, lastEventId? }`: `{ ok: true }` se lo stream si è
/// aperto, altrimenti `{ ok: false, status }` (la pagina lo tratta come un EventSource rifiutato)
pub async fn open_sub(
    State(st): State<Arc<AppState>>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    axum::Json(b): axum::Json<Value>,
) -> Response {
    let sub = b["sub"].as_u64().filter(|s| *s > 0);
    let path = b["path"].as_str().filter(|p| valid_path(p));
    let last = b["lastEventId"].as_str().filter(|v| valid_last_id(v));
    let (Some(sub), Some(path)) = (sub, path) else {
        return st
            .errors
            .simple(StatusCode::BAD_REQUEST, "bad_request")
            .into_response();
    };
    let Some(tx) = muxes().lock().expect("mux").get(&id).map(|m| m.tx.clone()) else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "ok": false, "status": 404 })),
        )
            .into_response();
    };
    // la stessa richiesta che manderebbe EventSource, con le intestazioni della pagina
    let mut req = axum::http::Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(header::ACCEPT, "text/event-stream");
    for h in [
        header::HOST,
        header::COOKIE,
        header::ORIGIN,
        header::REFERER,
        header::USER_AGENT,
        header::ACCEPT_LANGUAGE,
    ] {
        if let Some(v) = headers.get(&h) {
            req = req.header(h, v);
        }
    }
    if let Some(l) = last {
        req = req.header("last-event-id", l);
    }
    let Ok(req) = req.body(Body::empty()) else {
        return st
            .errors
            .simple(StatusCode::BAD_REQUEST, "bad_request")
            .into_response();
    };
    let res = match crate::native::dispatch(st.clone(), req).await {
        Ok(r) => r,
        Err(req) => crate::host::proxy(st.clone(), req).await,
    };
    let sse = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"));
    if res.status() != StatusCode::OK || !sse {
        let status = res.status().as_u16();
        return axum::Json(json!({ "ok": false, "status": status })).into_response();
    }
    let task = tokio::spawn(forward(res.into_body(), sub, tx)).abort_handle();
    let mut all = muxes().lock().expect("mux");
    let Some(m) = all.get_mut(&id) else {
        task.abort();
        return axum::Json(json!({ "ok": false, "status": 404 })).into_response();
    };
    if m.subs.len() >= MAX_SUBS && !m.subs.contains_key(&sub) {
        task.abort();
        return axum::Json(json!({ "ok": false, "status": 429 })).into_response();
    }
    if let Some(old) = m.subs.insert(sub, task) {
        old.abort();
    }
    axum::Json(json!({ "ok": true })).into_response()
}

/// Gli eventi di uno stream verso quello della pagina: `{ s, d, i? }`, e `{ s, e: true }` alla fine
async fn forward(body: Body, sub: u64, tx: mpsc::Sender<Bytes>) {
    let mut stream = body.into_data_stream();
    let mut buf: Vec<u8> = vec![];
    'read: while let Some(Ok(chunk)) = stream.next().await {
        buf.extend_from_slice(&chunk);
        while let Some(end) = find_end(&buf) {
            let (ev, skip) = end;
            let raw: Vec<u8> = buf.drain(..ev + skip).take(ev).collect();
            let text = String::from_utf8_lossy(&raw);
            let mut data: Vec<&str> = vec![];
            let mut last = None;
            for line in text.lines() {
                if let Some(d) = line.strip_prefix("data:") {
                    data.push(d.strip_prefix(' ').unwrap_or(d));
                } else if let Some(i) = line.strip_prefix("id:") {
                    last = Some(i.strip_prefix(' ').unwrap_or(i).to_string());
                }
            }
            if data.is_empty() {
                continue;
            }
            let mut m = json!({ "s": sub, "d": data.join("\n") });
            if let Some(i) = last {
                m["i"] = json!(i);
            }
            if tx.send(frame(&m)).await.is_err() {
                return;
            }
        }
        if buf.len() > MAX_EVENT {
            break 'read;
        }
    }
    let _ = tx.send(frame(&json!({ "s": sub, "e": true }))).await;
    if let Some(m) = muxes()
        .lock()
        .expect("mux")
        .values_mut()
        .find(|m| m.tx.same_channel(&tx))
    {
        m.subs.remove(&sub);
    }
}

/// Fine del primo evento nel buffer: (posizione, lunghezza del separatore)
pub(crate) fn find_end(buf: &[u8]) -> Option<(usize, usize)> {
    let lf = buf.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2));
    let crlf = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| (i, 4));
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// `POST /api/core/mux/{id}/close` `{ sub }`
pub async fn close_sub(Path(id): Path<u64>, axum::Json(b): axum::Json<Value>) -> Response {
    let sub = b["sub"].as_u64().unwrap_or(0);
    if let Some(m) = muxes().lock().expect("mux").get_mut(&id)
        && let Some(task) = m.subs.remove(&sub)
    {
        task.abort();
    }
    axum::Json(json!({ "ok": true })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percorsi() {
        assert!(valid_path("/api/ext/terminal/sessions/a1/stream"));
        assert!(valid_path(
            "/api/ext/editor/projects/p/watch?dirs=%5B%22%22%5D"
        ));
        assert!(!valid_path("/api/core/events"));
        assert!(!valid_path("/api/ext/../core/x"));
        assert!(!valid_path("/api/ext/a/./b"));
        assert!(!valid_path("/api/ext/a\nb"));
        assert!(!valid_path("http://x/api/ext/a"));
    }

    #[test]
    fn fine_evento() {
        assert_eq!(find_end(b"data: 1\n\ndata: 2"), Some((7, 2)));
        assert_eq!(find_end(b"data: 1\r\n\r\n"), Some((7, 4)));
        assert_eq!(find_end(b"data: 1\n"), None);
    }
}
