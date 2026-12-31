//! Una sola connessione WebSocket per pagina (`GET /api/core/ws`), per le estensioni che la
//! dichiarano nel manifest (`"transport": { "ws": true }`). Ogni messaggio dice di quale
//! estensione è (`ext`): il core lo instrada sulle rotte di quell'estensione, le stesse di HTTP,
//! che restano. Dalla pagina:
//!
//! - `{ ext, id, method, path, body? }`: una richiesta; risposta `{ ext, id, status, body }`
//! - `{ ext, sub, open: path, lastEventId? }`: uno stream (SSE) della rotta; `{ ext, sub, ok, status? }`,
//!   poi `{ ext, sub, d, i? }` a ogni evento e `{ ext, sub, e: true }` quando finisce
//! - `{ ext, sub, close: true }`: chiude lo stream
//!
//! `path` è quello della rotta dell'estensione (`/sessions/t1/input`), senza `/api/ext/<ext>`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_stream::StreamExt;

use crate::app::{AppState, BODY_LIMIT};

/// stream aperti insieme da una pagina
const MAX_SUBS: usize = 256;
/// un evento più lungo di così non è di una UI: lo stream si chiude
const MAX_EVENT: usize = 8 * 1024 * 1024;
const PING: Duration = Duration::from_secs(25);

/// `GET /api/core/ws`: solo dalla UI (origine di Kelbo obbligatoria)
pub async fn open(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let ok = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|o| crate::security::allowed_origin(st.port, o));
    if !ok {
        return st
            .errors
            .simple(StatusCode::FORBIDDEN, "origin_not_allowed")
            .into_response();
    }
    ws.max_message_size(BODY_LIMIT)
        .on_upgrade(move |sock| session(st, headers, sock))
}

type Subs = Arc<Mutex<HashMap<u64, tokio::task::AbortHandle>>>;

async fn session(st: Arc<AppState>, headers: HeaderMap, mut sock: WebSocket) {
    let (tx, mut rx) = mpsc::channel::<Message>(4096);
    let subs: Subs = Arc::default();
    let headers = Arc::new(headers);
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
    // un solo task legge e scrive: risposte, eventi degli stream e ping escono in ordine
    loop {
        tokio::select! {
            msg = sock.recv() => {
                let text = match msg {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => continue,
                };
                if let Ok(m) = serde_json::from_str::<Value>(text.as_str()) {
                    handle(&st, &headers, &subs, &tx, m);
                }
            }
            out = rx.recv() => {
                let Some(out) = out else { break };
                if sock.send(out).await.is_err() {
                    break;
                }
            }
            _ = ping.tick() => {
                if sock.send(Message::Ping(Default::default())).await.is_err() {
                    break;
                }
            }
        }
    }
    for (_, task) in subs.lock().expect("ws").drain() {
        task.abort();
    }
}

fn send(tx: &mpsc::Sender<Message>, v: Value) -> impl std::future::Future<Output = bool> + use<> {
    let tx = tx.clone();
    async move { tx.send(Message::Text(v.to_string().into())).await.is_ok() }
}

/// L'estensione del messaggio, se è attiva e ha dichiarato il WebSocket
fn ext_of(st: &AppState, m: &Value) -> Option<String> {
    let code = m["ext"].as_str()?;
    let ok = !code.is_empty()
        && code.len() <= 64
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let ext = st.extensions.get(code).filter(|e| ok && e.usable())?;
    (ext.manifest["transport"]["ws"] == true).then(|| code.to_string())
}

/// `/api/ext/<ext><path>`, se il percorso è uno di quelli dell'estensione
fn full_path(ext: &str, path: Option<&str>) -> Option<String> {
    let p = path.filter(|p| p.starts_with('/'))?;
    let full = format!("/api/ext/{ext}{p}");
    crate::mux::valid_path(&full).then_some(full)
}

fn handle(
    st: &Arc<AppState>,
    headers: &Arc<HeaderMap>,
    subs: &Subs,
    tx: &mpsc::Sender<Message>,
    m: Value,
) {
    // "core": solo lo stream degli eventi del server (come GET /api/core/events), mai un'estensione
    let core = m["ext"] == "core";
    let ext = if core { None } else { ext_of(st, &m) };
    if let Some(id) = m.get("id").filter(|v| v.is_u64()).cloned() {
        let (st, headers, tx) = (st.clone(), headers.clone(), tx.clone());
        tokio::spawn(async move {
            let (status, body) = match ext.as_deref() {
                Some(code) => request(&st, &headers, code, &m).await,
                None => refused(&st, StatusCode::FORBIDDEN, "ws_not_allowed"),
            };
            send(
                &tx,
                json!({ "ext": m["ext"], "id": id, "status": status, "body": body }),
            )
            .await;
        });
        return;
    }
    let Some(sub) = m["sub"].as_u64().filter(|s| *s > 0) else {
        return;
    };
    if m["close"] == true {
        if let Some(task) = subs.lock().expect("ws").remove(&sub) {
            task.abort();
        }
        return;
    }
    let (st, headers, tx, subs) = (st.clone(), headers.clone(), tx.clone(), subs.clone());
    tokio::spawn(async move {
        let name = m["ext"].clone();
        let opened = match ext.as_deref() {
            _ if core && m["open"] == "/events" => Ok(st.events.stream()),
            _ if core => Err(400),
            Some(code) => open_sub(&st, &headers, code, &m).await,
            None => Err(403),
        };
        let res = match opened {
            Ok(res) => res,
            Err(status) => {
                send(
                    &tx,
                    json!({ "ext": name, "sub": sub, "ok": false, "status": status }),
                )
                .await;
                return;
            }
        };
        // la conferma prima degli eventi: escono tutti dallo stesso canale, in ordine
        let full = {
            let mut all = subs.lock().expect("ws");
            if all.len() >= MAX_SUBS && !all.contains_key(&sub) {
                true
            } else {
                let _ = tx.try_send(Message::Text(
                    json!({ "ext": name, "sub": sub, "ok": true })
                        .to_string()
                        .into(),
                ));
                let task = tokio::spawn(forward(
                    res.into_body(),
                    name.clone(),
                    sub,
                    tx.clone(),
                    subs.clone(),
                ));
                if let Some(old) = all.insert(sub, task.abort_handle()) {
                    old.abort();
                }
                false
            }
        };
        if full {
            send(
                &tx,
                json!({ "ext": name, "sub": sub, "ok": false, "status": 429 }),
            )
            .await;
        }
    });
}

fn refused(st: &AppState, status: StatusCode, name: &str) -> (u16, Value) {
    let e = st.errors.simple(status, name);
    (
        status.as_u16(),
        json!({ "error": e.message, "code": e.code }),
    )
}

/// La richiesta interna verso la rotta dell'estensione, con le intestazioni della pagina
fn internal(
    headers: &HeaderMap,
    method: Method,
    path: &str,
    body: Option<&Value>,
    sse: bool,
    last: Option<&str>,
) -> Option<axum::http::Request<Body>> {
    let mut req = axum::http::Request::builder().method(method).uri(path);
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
    if sse {
        req = req.header(header::ACCEPT, "text/event-stream");
    }
    if let Some(l) = last {
        req = req.header("last-event-id", l);
    }
    let body = match body {
        Some(b) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    req.body(body).ok()
}

async fn dispatch(st: &Arc<AppState>, req: axum::http::Request<Body>) -> Response {
    match crate::native::dispatch(st.clone(), req).await {
        Ok(r) => r,
        Err(req) => crate::host::proxy(st.clone(), req).await,
    }
}

async fn request(st: &Arc<AppState>, headers: &HeaderMap, ext: &str, m: &Value) -> (u16, Value) {
    let method = match m["method"].as_str().unwrap_or("GET") {
        "GET" => Method::GET,
        "POST" => Method::POST,
        "PUT" => Method::PUT,
        "PATCH" => Method::PATCH,
        "DELETE" => Method::DELETE,
        _ => return refused(st, StatusCode::BAD_REQUEST, "bad_request"),
    };
    let Some(path) = full_path(ext, m["path"].as_str()) else {
        return refused(st, StatusCode::BAD_REQUEST, "bad_request");
    };
    let with_body = matches!(method, Method::POST | Method::PUT | Method::PATCH);
    let body = with_body.then(|| m.get("body").cloned().unwrap_or_else(|| json!({})));
    let Some(req) = internal(headers, method, &path, body.as_ref(), false, None) else {
        return refused(st, StatusCode::BAD_REQUEST, "bad_request");
    };
    let res = dispatch(st, req).await;
    let status = res.status().as_u16();
    let sse = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"));
    if sse {
        // uno stream va aperto con { sub, open }
        return refused(st, StatusCode::BAD_REQUEST, "bad_request");
    }
    let Ok(bytes) = axum::body::to_bytes(res.into_body(), BODY_LIMIT).await else {
        return refused(st, StatusCode::INTERNAL_SERVER_ERROR, "internal");
    };
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, body)
}

async fn open_sub(
    st: &Arc<AppState>,
    headers: &HeaderMap,
    ext: &str,
    m: &Value,
) -> Result<Response, u16> {
    let path = full_path(ext, m["open"].as_str()).ok_or(400u16)?;
    let last = m["lastEventId"]
        .as_str()
        .filter(|v| crate::mux::valid_last_id(v));
    let req = internal(headers, Method::GET, &path, None, true, last).ok_or(400u16)?;
    let res = dispatch(st, req).await;
    let sse = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/event-stream"));
    if res.status() != StatusCode::OK || !sse {
        return Err(res.status().as_u16());
    }
    Ok(res)
}

/// Gli eventi di uno stream verso la pagina: `{ ext, sub, d, i? }`, `{ ext, sub, e: true }` alla fine
async fn forward(body: Body, ext: Value, sub: u64, tx: mpsc::Sender<Message>, subs: Subs) {
    let mut stream = body.into_data_stream();
    let mut buf: Vec<u8> = vec![];
    'read: while let Some(Ok(chunk)) = stream.next().await {
        buf.extend_from_slice(&chunk);
        while let Some((ev, skip)) = crate::mux::find_end(&buf) {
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
            let mut m = json!({ "ext": ext, "sub": sub, "d": data.join("\n") });
            if let Some(i) = last {
                m["i"] = json!(i);
            }
            if !send(&tx, m).await {
                return;
            }
        }
        if buf.len() > MAX_EVENT {
            break 'read;
        }
    }
    send(&tx, json!({ "ext": ext, "sub": sub, "e": true })).await;
    subs.lock().expect("ws").remove(&sub);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percorsi() {
        assert_eq!(
            full_path("terminal", Some("/sessions/t1/input")).as_deref(),
            Some("/api/ext/terminal/sessions/t1/input")
        );
        assert_eq!(full_path("terminal", Some("sessions")), None);
        assert_eq!(full_path("terminal", Some("/../../core/x")), None);
        assert_eq!(full_path("terminal", None), None);
    }
}
