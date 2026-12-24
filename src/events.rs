//! Canale eventi server → pagina, come `lib/events.js` di Kelbo 2: un solo stream SSE per pagina
//! (`GET /api/core/events`) con gli eventi di tutti, `"<codice>:<tipo>"`.

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::broadcast;

/// Ogni 15 s un commento ": ping" tiene viva la connessione e scopre i client spariti
pub const HEARTBEAT: Duration = Duration::from_secs(15);

/// `[a-z0-9][a-z0-9_.-]{0,63}`
pub fn valid_type(t: &str) -> bool {
    let b = t.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || b"_.-".contains(x))
}

#[derive(Clone)]
pub struct Events {
    tx: broadcast::Sender<(String, Value)>,
}

impl Default for Events {
    fn default() -> Self {
        Events {
            tx: broadcast::channel(1024).0,
        }
    }
}

/// Una riga SSE `data: {"type", "data"}` come `openSse` di Kelbo 2
pub fn sse_line(name: &str, data: &Value) -> Bytes {
    Bytes::from(format!(
        "data: {}\n\n",
        json!({ "type": name, "data": data })
    ))
}

/// Risposta in streaming con gli header SSE; `rx` dà le righe già pronte
pub fn sse_response(mut rx: tokio::sync::mpsc::Receiver<Bytes>) -> Response {
    let stream = async_stream(move |tx| async move {
        let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
        loop {
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(b) => if tx.send(Ok(b)).await.is_err() { break },
                    None => break,
                },
                _ = ping.tick() => if tx.send(Ok(Bytes::from_static(b": ping\n\n"))).await.is_err() { break },
            }
        }
    });
    let mut res = Response::new(Body::from_stream(stream));
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    res
}

// Stream da un compito che scrive in un canale; il compito finisce quando il client se ne va
fn async_stream<F, Fut>(
    f: F,
) -> tokio_stream::wrappers::ReceiverStream<Result<Bytes, std::io::Error>>
where
    F: FnOnce(tokio::sync::mpsc::Sender<Result<Bytes, std::io::Error>>) -> Fut,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(f(tx));
    tokio_stream::wrappers::ReceiverStream::new(rx)
}

impl Events {
    /// Evento di `code` (il core o un'estensione) per tutte le pagine aperte; tipo non valido → Err
    pub fn emit(&self, code: &str, kind: &str, data: Value) -> Result<(), String> {
        if !valid_type(kind) {
            return Err(format!("events.emit: invalid type \"{kind}\""));
        }
        let _ = self.tx.send((format!("{code}:{kind}"), data));
        Ok(())
    }

    /// `GET /api/core/events`: `core:ready` all'apertura, poi gli eventi
    pub fn stream(&self) -> Response {
        let mut sub = self.tx.subscribe();
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        tokio::spawn(async move {
            if tx.send(sse_line("core:ready", &json!({}))).await.is_err() {
                return;
            }
            loop {
                match sub.recv().await {
                    Ok((name, data)) => {
                        if tx.send(sse_line(&name, &data)).await.is_err() {
                            return;
                        }
                    }
                    // pagina troppo lenta: gli eventi persi si recuperano come dopo una riconnessione
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if tx.send(sse_line("core:ready", &json!({}))).await.is_err() {
                            return;
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                }
            }
        });
        sse_response(rx)
    }
}
