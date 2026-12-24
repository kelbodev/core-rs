//! Frontend incorporato nell'eseguibile: `public/` (copiato da Kelbo 2) è compilato dentro
//! `kelbo`, quindi accanto all'eseguibile non serve nessuna cartella. In debug i file si leggono
//! dal disco a ogni richiesta (comportamento di rust-embed), così si modificano senza ricompilare.

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "public/"]
pub struct Public;

/// Contenuto di un file del frontend (percorso senza `/` iniziale, es. `core/i18n/it.json`).
pub fn file(path: &str) -> Option<Cow<'static, [u8]>> {
    Public::get(path).map(|f| f.data)
}

/// Nomi dei file in una cartella del frontend (solo quelli direttamente dentro).
pub fn list(dir: &str) -> Vec<String> {
    let prefix = format!("{}/", dir.trim_end_matches('/'));
    let mut names: Vec<String> = Public::iter()
        .filter_map(|p| {
            p.strip_prefix(&prefix)
                .filter(|n| !n.contains('/'))
                .map(str::to_string)
        })
        .collect();
    names.sort();
    names
}

// %xx dei percorsi, come express.static; None se la decodifica non è UTF-8 valido
fn percent_decode(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            // %xx non valido: resta com'è
            if let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(b);
                i += 3;
                continue;
            }
            out.push(b'%');
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Risposta per GET/HEAD di un file del frontend; None se non c'è (404 di chi chiama).
pub fn serve(req: &Request) -> Option<Response> {
    let decoded = percent_decode(req.uri().path())?;
    let mut key = decoded.trim_start_matches('/').to_string();
    // mai fuori da public/: niente segmenti "..", "." o vuoti in mezzo
    if key
        .split('/')
        .any(|s| s == ".." || s == "." || s.contains('\\'))
    {
        return None;
    }
    if key.is_empty() || key.ends_with('/') {
        key.push_str("index.html");
    }
    let file = Public::get(&key)?;
    let etag = format!(
        "\"{}\"",
        file.metadata
            .sha256_hash()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    Some(respond(
        req,
        file.data.into_owned(),
        file.metadata.mimetype(),
        &etag,
    ))
}

/// Un file dal disco (frontend delle estensioni), con ETag e tipo dall'estensione del file
pub fn serve_disk(req: &Request, path: &std::path::Path) -> Option<Response> {
    let data = std::fs::read(path).ok()?;
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let etag = format!("W/\"{:x}-{:x}\"", data.len(), mtime);
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    Some(respond(req, data, mime.essence_str(), &etag))
}

fn respond(req: &Request, data: Vec<u8>, mime: &str, etag: &str) -> Response {
    let mut mime = mime.to_string();
    if mime.starts_with("text/")
        || mime == "application/javascript"
        || mime == "application/json"
        || mime.ends_with("+json")
        || mime == "image/svg+xml"
    {
        mime.push_str("; charset=utf-8");
    }
    let not_modified = req
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag));
    let mut res = if not_modified {
        StatusCode::NOT_MODIFIED.into_response()
    } else if req.method() == Method::HEAD {
        let mut r = Response::new(Body::empty());
        r.headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from(data.len()));
        r
    } else {
        Response::new(Body::from(data))
    };
    let h = res.headers_mut();
    // come express.static: la pagina ricontrolla sempre (ETag), niente copie vecchie dopo un aggiornamento
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=0"),
    );
    if let Ok(v) = HeaderValue::from_str(etag) {
        h.insert(header::ETAG, v);
    }
    if !not_modified && let Ok(v) = HeaderValue::from_str(&mime) {
        h.insert(header::CONTENT_TYPE, v);
    }
    res
}

/// Percorso della richiesta decodificato e senza segmenti pericolosi ("..", ".", vuoti, "\\")
pub fn safe_path(req: &Request) -> Option<String> {
    let decoded = percent_decode(req.uri().path())?;
    let key = decoded.trim_start_matches('/');
    (!key
        .split('/')
        .any(|s| s == ".." || s == "." || s.is_empty() || s.contains('\\')))
    .then(|| key.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodifica() {
        assert_eq!(percent_decode("/a%20b").as_deref(), Some("/a b"));
        assert_eq!(percent_decode("/%C3%A8").as_deref(), Some("/è"));
        assert_eq!(percent_decode("/%FF"), None);
        assert_eq!(percent_decode("/50%").as_deref(), Some("/50%"));
    }

    #[test]
    fn cataloghi_incorporati() {
        assert_eq!(list("core/i18n"), vec!["en.json", "it.json"]);
        assert!(file("index.html").is_some());
    }
}
