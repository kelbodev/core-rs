//! Estensioni scritte in Rust (crate di kelbodev/extensions-rs compilati dentro Kelbo): stesso
//! contratto di quelle JavaScript, senza node-host. Il manifest resta nella cartella
//! dell'estensione, con `"backend": { "native": true, "routes": [...] }` al posto di `"module"`;
//! le rotte si abbinano come Express (`/projects/:id`) e chiamano il gestore con quel nome.

use crate::app::AppState;
use crate::errors::{ApiError, Errors};
use crate::extensions::Ext;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kelbo_ext::{Ctx, Extension, Project, Request};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// L'implementazione compilata per un codice, se c'è
pub fn create(code: &str) -> Option<Box<dyn Extension>> {
    match code {
        "env" => Some(kelbo_ext_env::create()),
        _ => None,
    }
}

/// Il manifest chiede un backend nativo
pub fn wanted(manifest: &Value) -> bool {
    manifest["backend"]["native"] == true
}

/// Un'estensione nativa avviata: l'istanza e gli errori con il suo catalogo
#[derive(Clone)]
pub struct Running {
    pub ext: Arc<dyn Extension>,
    pub errors: Errors,
}

/// Avvio: solo le estensioni incluse (una installata non prende il codice compilato di un'altra),
/// e ogni gestore del manifest deve esistere, come in node-host
pub fn start(e: &Ext) -> Result<Running, String> {
    let code = e.code();
    if e.source != "builtin" {
        return Err("backend nativo solo per le estensioni incluse".into());
    }
    let ext = create(code).ok_or("backend nativo non presente in questa versione di Kelbo")?;
    let handlers = ext.handlers();
    let tools = ext.tools();
    let mut missing: Vec<String> = vec![];
    for r in e.manifest["backend"]["routes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let h = crate::js::string(r.get("handler"));
        if !handlers.contains(&h.as_str()) && !missing.contains(&h) {
            missing.push(h);
        }
    }
    for t in e.manifest["mcp"]["tools"].as_array().into_iter().flatten() {
        let h = crate::js::string(t.get("handler"));
        if !tools.contains(&h.as_str()) && !missing.contains(&h) {
            missing.push(h);
        }
    }
    if !missing.is_empty() {
        return Err(format!("gestori mancanti: {}", missing.join(", ")));
    }
    Ok(Running {
        ext: Arc::from(ext),
        errors: Errors::extension(code, &e.dir),
    })
}

/// Il `ctx` del backend sul core
struct CoreCtx<'a> {
    state: &'a AppState,
    errors: &'a Errors,
}

fn project_of(v: &Value) -> Option<Project> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    Some(Project {
        id: s("id")?,
        label: s("label").unwrap_or_default(),
        path: s("path")?.into(),
        folder: s("folder").filter(|f| !f.is_empty()),
        raw: v.clone(),
    })
}

impl Ctx for CoreCtx<'_> {
    fn projects(&self, traits: &[&str]) -> Vec<Project> {
        let list = crate::projects::list(&self.state.store).unwrap_or_default();
        list.iter()
            .filter(|p| {
                traits.is_empty()
                    || self
                        .state
                        .traits
                        .active(p)
                        .iter()
                        .any(|t| traits.contains(&t.as_str()))
            })
            .filter_map(project_of)
            .collect()
    }

    fn project(&self, id: &str) -> Option<Project> {
        crate::projects::get(&self.state.store, id)
            .ok()
            .flatten()
            .as_ref()
            .and_then(project_of)
    }

    fn message(&self, e: &kelbo_ext::Error) -> String {
        api_error(self.errors, e).message
    }
}

fn api_error(errors: &Errors, e: &kelbo_ext::Error) -> ApiError {
    if e.internal {
        return Errors::core().internal(&crate::js::string(e.params.get("error")));
    }
    let status = StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    errors.error(status, &e.name, e.params.clone())
}

// ---- rotte ----

/// `decodeURIComponent`: None se la sequenza non è valida
fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Percorso di una rotta come path-to-regexp 0.1 (Express 4): segmenti `:nome`, maiuscole e
/// minuscole uguali, `/` finale facoltativa. Ok(None): non corrisponde; Err: parametro non
/// decodificabile (400 come Express).
fn matches(pattern: &str, path: &str) -> Result<Option<HashMap<String, String>>, String> {
    let trim = |p: &str| -> String {
        let t = p.strip_suffix('/').unwrap_or(p);
        if t.is_empty() { "/".into() } else { t.into() }
    };
    let (pattern, path) = (trim(pattern), trim(path));
    let ps: Vec<&str> = pattern.split('/').collect();
    let xs: Vec<&str> = path.split('/').collect();
    if ps.len() != xs.len() {
        return Ok(None);
    }
    let mut params = HashMap::new();
    for (p, x) in ps.iter().zip(&xs) {
        if let Some(name) = p.strip_prefix(':') {
            if x.is_empty() {
                return Ok(None);
            }
            let v = decode(x).ok_or_else(|| format!("Failed to decode param '{x}'"))?;
            params.insert(name.to_string(), v);
        } else if !p.eq_ignore_ascii_case(x) {
            return Ok(None);
        }
    }
    Ok(Some(params))
}

/// Query come `req.query` per i valori semplici: il primo valore di ogni chiave, `+` come spazio
fn query(q: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for pair in q.unwrap_or("").split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let d = |s: &str| {
            let s = s.replace('+', " ");
            decode(&s).unwrap_or(s)
        };
        out.entry(d(k)).or_insert_with(|| d(v));
    }
    out
}

/// `/api/ext/<code>/…` di un'estensione nativa avviata: la risposta. None: non è nativa (va a
/// node-host).
pub async fn dispatch(
    state: Arc<AppState>,
    req: axum::extract::Request,
) -> Result<Response, axum::extract::Request> {
    let path = req.uri().path().to_string();
    let rest = path.strip_prefix("/api/ext/").unwrap_or("");
    let (code, sub) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let Some(running) = state.extensions.native(code) else {
        return Err(req);
    };
    let Some(ext) = state.extensions.get(code).filter(Ext::usable) else {
        return Ok(crate::host::express_404(req.method().as_str(), &path));
    };
    let method = req.method().clone();
    let mut found = None;
    for r in ext.manifest["backend"]["routes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let m = crate::js::string(r.get("method"));
        let same = m == method.as_str() || (method == Method::HEAD && m == "GET");
        if !same {
            continue;
        }
        match matches(&crate::js::string(r.get("path")), sub) {
            Ok(Some(params)) => {
                found = Some((crate::js::string(r.get("handler")), params));
                break;
            }
            Ok(None) => {}
            Err(msg) => {
                let e = ApiError {
                    status: StatusCode::BAD_REQUEST,
                    code: String::new(),
                    message: msg,
                    params: Map::new(),
                    extra: Map::new(),
                };
                return Ok(e.into_response());
            }
        }
    }
    let Some((handler, params)) = found else {
        return Ok(crate::host::express_404(method.as_str(), &path));
    };
    let q = query(req.uri().query());
    let body = match crate::body::JsonBody::from_request(req, &state).await {
        Ok(b) => b.0,
        Err(e) => return Ok(e.into_response()),
    };
    let request = Request {
        params,
        query: q,
        body,
    };
    let s = state.clone();
    let out = tokio::task::spawn_blocking(move || {
        let ctx = CoreCtx {
            state: &s,
            errors: &running.errors,
        };
        running
            .ext
            .route(&ctx, &handler, &request)
            .map_err(|e| api_error(&running.errors, &e))
    })
    .await;
    Ok(match out {
        Ok(Ok(v)) => axum::Json(v).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => state.errors.internal(&e.to_string()).into_response(),
    })
}

use axum::extract::FromRequest;

// ---- strumenti MCP ----

const MCP_MAX_TEXT: usize = 20000;

/// Risultato di uno strumento come `toolResult` di node-host
fn tool_result(value: Value) -> Value {
    let data = match value {
        Value::Object(_) => value,
        other => json!({ "result": other }),
    };
    let mut text = crate::js::stringify_pretty(&data);
    if text.encode_utf16().count() > MCP_MAX_TEXT {
        let cut: Vec<u16> = text.encode_utf16().take(MCP_MAX_TEXT).collect();
        text = String::from_utf16_lossy(&cut) + "\n… (truncated)";
    }
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": data })
}

/// Uno strumento di un'estensione nativa: None se l'estensione non è nativa
pub fn call_tool(state: &AppState, code: &str, handler: &str, args: Value) -> Option<Value> {
    let running = state.extensions.native(code)?;
    let ctx = CoreCtx {
        state,
        errors: &running.errors,
    };
    let args = if args.is_object() { args } else { json!({}) };
    Some(match running.ext.tool(&ctx, handler, &args) {
        Ok(v) => tool_result(v),
        Err(e) => crate::mcp::tool_error(api_error(&running.errors, &e)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotte_come_express() {
        let m = |p: &str, x: &str| matches(p, x).unwrap();
        let ps = m(
            "/projects/:id/files/:file/value",
            "/Projects/a%20b/files/..%2Fx/value/",
        )
        .unwrap();
        assert_eq!((ps["id"].as_str(), ps["file"].as_str()), ("a b", "../x"));
        assert!(m("/projects/:id", "/projects").is_none());
        assert!(m("/projects/:id", "/projects/a/b").is_none());
        assert!(m("/projects", "/projects/").is_some());
        assert!(m("/", "/").is_some());
        assert!(matches("/p/:id", "/p/%E0%A4%A").is_err());
        let q = query(Some("key=A%3Db&key=c&x=a+b&flag"));
        assert_eq!((q["key"].as_str(), q["x"].as_str()), ("A=b", "a b"));
        assert_eq!(q["flag"], "");
    }

    #[test]
    fn risultato_degli_strumenti() {
        assert_eq!(
            tool_result(json!(3))["structuredContent"],
            json!({ "result": 3 })
        );
        let big = tool_result(json!({ "t": "x".repeat(30000) }));
        assert!(
            big["content"][0]["text"]
                .as_str()
                .unwrap()
                .ends_with("… (truncated)")
        );
    }
}
