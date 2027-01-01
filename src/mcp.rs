//! Server MCP (Model Context Protocol) su `/mcp`, come `lib/mcp.js` di Kelbo 2: Streamable HTTP
//! senza sessioni con risposte JSON (il trasporto dell'SDK con `sessionIdGenerator: undefined,
//! enableJsonResponse: true`), gli strumenti dichiarati dalle estensioni (`mcp.tools`), un token
//! bearer salvato accanto a config.json (mai esportato), niente richieste da browser.
//! `kelbo mcp`: il ponte stdio per i client che avviano i server MCP come processi.

use crate::app::AppState;
use crate::errors::ApiError;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Versioni del protocollo che l'SDK di Kelbo 2 (1.32) accetta, la più recente per prima
const VERSIONS: [&str; 5] = [
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];
const MAX_BATCH: usize = 100;
/// Uno strumento può lavorare a lungo (ng generate, una query): Kelbo 2 non ha limiti
const TOOL_TIMEOUT: Duration = Duration::from_secs(600);

// ---- token ----

/// File del token accanto a config.json; quello di prima della 2.13 (.devdock-mcp-token) viene
/// rinominato alla prima lettura, così i client già configurati continuano a funzionare
pub fn token_file(config: &Path) -> PathBuf {
    let dir = config.parent().unwrap_or(Path::new("."));
    let (file, old) = (dir.join(".kelbo-mcp-token"), dir.join(".devdock-mcp-token"));
    if !file.exists() && old.exists() {
        let _ = std::fs::rename(&old, &file);
    }
    file
}

fn valid_token(t: &str) -> bool {
    t.len() == 64 && t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Token esistente o nuovo
pub fn get_token(config: &Path) -> std::io::Result<String> {
    if let Ok(t) = std::fs::read_to_string(token_file(config)) {
        let t = t.trim();
        if valid_token(t) {
            return Ok(t.to_string());
        }
    }
    regenerate_token(config)
}

/// 32 byte casuali, file leggibile solo dall'utente
pub fn regenerate_token(config: &Path) -> std::io::Result<String> {
    let mut b = [0u8; 32];
    rand::fill(&mut b[..]);
    let t: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let file = token_file(config);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        o.mode(0o600);
        // un file già esistente tiene i suoi permessi con open(): li si riporta a 0600
        if file.exists() {
            let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
        }
    }
    use std::io::Write;
    o.open(&file)?.write_all(format!("{t}\n").as_bytes())?;
    Ok(t)
}

fn same_token(given: &str, expected: &str) -> bool {
    let (a, b) = (given.as_bytes(), expected.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---- strumenti ----

/// Strumento delle estensioni attive: nome `<codice>_<nome>` (i `-` del codice diventano `_`)
pub struct Tool {
    pub name: String,
    pub extension: String,
    pub handler: String,
    pub description: Value,
    pub input_schema: Value,
    pub read_only: bool,
}

pub fn tools(state: &AppState) -> Vec<Tool> {
    let mut out = Vec::new();
    for e in state
        .extensions
        .all()
        .iter()
        .filter(|e| e.usable() && !e.duplicate)
    {
        if e.backend.is_none() {
            continue;
        }
        for t in e.manifest["mcp"]["tools"].as_array().into_iter().flatten() {
            out.push(Tool {
                name: format!(
                    "{}_{}",
                    e.code().replace('-', "_"),
                    crate::js::string(t.get("name"))
                ),
                extension: e.code().to_string(),
                handler: crate::js::string(t.get("handler")),
                description: t["description"].clone(),
                input_schema: t
                    .get("inputSchema")
                    .filter(|v| !v.is_null())
                    .cloned()
                    .unwrap_or_else(|| json!({ "type": "object", "properties": {} })),
                read_only: t["readOnly"].as_bool().unwrap_or(true),
            });
        }
    }
    out
}

fn instructions(tools: &[Tool]) -> String {
    let mut exts: Vec<&str> = Vec::new();
    for t in tools {
        if !exts.contains(&t.extension.as_str()) {
            exts.push(&t.extension);
        }
    }
    let exts = if exts.is_empty() {
        "none loaded".to_string()
    } else {
        exts.join(", ")
    };
    [
        "Kelbo is a local developer dashboard running on this machine: SSH tunnels, projects (npm scripts, Git repositories, .env files), PM2 processes and a MySQL/MariaDB client.".to_string(),
        format!("Tools are prefixed with the extension they belong to ({exts})."),
        "All tools only read state, except the npm ones that run and stop scripts.".to_string(),
        "Database tools work only while the user has unlocked the Kelbo vault from its UI; if they report a locked vault, ask the user to unlock it. Never ask for the master password.".to_string(),
    ]
    .join("\n")
}

/// Errore come errore dello strumento, con il codice delle API
pub fn tool_error(e: ApiError) -> Value {
    let body = e.body();
    let text = match body["code"].as_str() {
        Some(c) => format!("[{c}] {}", crate::js::string(body.get("error"))),
        None => crate::js::string(body.get("error")),
    };
    json!({ "isError": true, "content": [{ "type": "text", "text": text }], "structuredContent": body })
}

fn call_tool(state: &AppState, tools: &[Tool], name: &Value, args: Value) -> Value {
    let Some(t) = tools
        .iter()
        .find(|t| Some(t.name.as_str()) == name.as_str())
    else {
        let mut p = Map::new();
        p.insert("name".into(), json!(crate::js::string_of(name)));
        return tool_error(
            state
                .errors
                .error(StatusCode::NOT_FOUND, "mcp_tool_unknown", p),
        );
    };
    if let Some(out) = crate::native::call_tool(state, &t.extension, &t.handler, args.clone()) {
        return out;
    }
    let Some(host) = state.host.read().expect("host").clone() else {
        return tool_error(state.errors.internal("node-host non è attivo"));
    };
    let params = json!({ "code": t.extension, "handler": t.handler, "name": t.name, "args": args });
    match host.call_for("mcp.call", params, TOOL_TIMEOUT) {
        Ok(r) => r,
        Err(e) => tool_error(e.to_api(state)),
    }
}

// ---- protocollo ----

fn rpc_error(status: StatusCode, code: i64, message: &str) -> Response {
    (
        status,
        axum::Json(
            json!({ "jsonrpc": "2.0", "error": { "code": code, "message": message }, "id": null }),
        ),
    )
        .into_response()
}

fn is_id(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::String(_))) || v.is_some_and(Value::is_number)
}

/// Messaggio JSON-RPC valido (come JSONRPCMessageSchema): richiesta, notifica o risposta
fn valid_message(m: &Value) -> bool {
    let Some(o) = m.as_object() else {
        return false;
    };
    if o.get("jsonrpc") != Some(&json!("2.0")) {
        return false;
    }
    let params_ok = o.get("params").is_none_or(Value::is_object);
    if o.contains_key("method") {
        return o["method"].is_string()
            && params_ok
            && (!o.contains_key("id") || is_id(o.get("id")));
    }
    if !is_id(o.get("id")) {
        return false;
    }
    if let Some(r) = o.get("result") {
        return r.is_object();
    }
    o.get("error")
        .is_some_and(|e| e["code"].as_i64().is_some() && e["message"].is_string())
}

fn is_request(m: &Value) -> bool {
    m.get("method").is_some() && m.get("id").is_some()
}

fn answer(state: &AppState, tools: &[Tool], m: &Value) -> Value {
    let id = m["id"].clone();
    let ok = |result: Value| json!({ "result": result, "jsonrpc": "2.0", "id": id });
    let err = |code: i64, message: &str| json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } });
    let p = &m["params"];
    match m["method"].as_str().unwrap_or("") {
        "initialize" => {
            let asked = p["protocolVersion"].as_str().unwrap_or("");
            let version = if VERSIONS.contains(&asked) {
                asked
            } else {
                VERSIONS[0]
            };
            ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "kelbo", "version": crate::VERSION },
                "instructions": instructions(tools),
            }))
        }
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({
            "tools": tools.iter().map(|t| json!({
                "name": t.name, "description": t.description, "inputSchema": t.input_schema,
                "annotations": { "readOnlyHint": t.read_only, "openWorldHint": false },
            })).collect::<Vec<_>>(),
        })),
        "tools/call" => {
            if !p["name"].is_string()
                || !(p.get("arguments").is_none()
                    || p["arguments"].is_object()
                    || p["arguments"].is_null())
            {
                return err(-32602, "Invalid params");
            }
            let args = p
                .get("arguments")
                .filter(|a| a.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            ok(call_tool(state, tools, &p["name"], args))
        }
        _ => err(-32601, "Method not found"),
    }
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

/// `/mcp`: qualsiasi metodo (solo POST risponde), dopo i controlli di sicurezza del core
pub async fn handle(
    state: Arc<AppState>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // le richieste dei browser hanno sempre Origin: un client MCP locale no
    if headers.contains_key(header::ORIGIN) {
        return state
            .errors
            .simple(StatusCode::FORBIDDEN, "mcp_browser")
            .into_response();
    }
    let auth = header(&headers, "authorization").and_then(|a| {
        let (scheme, rest) = a.split_once(char::is_whitespace)?;
        scheme
            .eq_ignore_ascii_case("bearer")
            .then(|| rest.trim_start())
            .filter(|t| !t.is_empty())
    });
    // crea il token al primo accesso, anche senza Authorization (ponte stdio)
    let expected = match get_token(state.store.path()) {
        Ok(t) => t,
        Err(e) => return state.errors.internal(&e.to_string()).into_response(),
    };
    if !auth.is_some_and(|a| same_token(a, &expected)) {
        let mut r = state
            .errors
            .simple(StatusCode::UNAUTHORIZED, "mcp_token")
            .into_response();
        r.headers_mut()
            .insert(header::WWW_AUTHENTICATE, "Bearer".parse().expect("header"));
        return r;
    }
    if method != Method::POST {
        let mut r = state
            .errors
            .simple(StatusCode::METHOD_NOT_ALLOWED, "mcp_method")
            .into_response();
        r.headers_mut()
            .insert(header::ALLOW, "POST".parse().expect("header"));
        return r;
    }
    let accept = header(&headers, "accept").unwrap_or("");
    if !accept.contains("application/json") || !accept.contains("text/event-stream") {
        return rpc_error(
            StatusCode::NOT_ACCEPTABLE,
            -32000,
            "Not Acceptable: Client must accept both application/json and text/event-stream",
        );
    }
    let ct = header(&headers, "content-type").unwrap_or("");
    if !ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return rpc_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            -32000,
            "Unsupported Media Type: Content-Type must be application/json",
        );
    }
    // come express.json(): JSON non valido è un errore delle API, un corpo vuoto vale {}
    let text = std::str::from_utf8(&body).unwrap_or("\u{0}");
    let raw: Value = if text.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str::<Value>(text) {
            Ok(v) if v.is_object() || v.is_array() => v,
            _ => {
                return state
                    .errors
                    .simple(StatusCode::BAD_REQUEST, "json_invalid")
                    .into_response();
            }
        }
    };
    if raw.as_array().is_some_and(|a| a.len() > MAX_BATCH) {
        return rpc_error(
            StatusCode::BAD_REQUEST,
            -32600,
            &format!("Invalid Request: Batch must not exceed {MAX_BATCH} messages"),
        );
    }
    let messages: Vec<Value> = match raw {
        Value::Array(a) => a,
        one => vec![one],
    };
    if !messages.iter().all(valid_message) {
        return rpc_error(
            StatusCode::BAD_REQUEST,
            -32700,
            "Parse error: Invalid JSON-RPC message",
        );
    }
    let init = messages
        .iter()
        .any(|m| m["method"] == "initialize" && is_request(m));
    if init && messages.len() > 1 {
        return rpc_error(
            StatusCode::BAD_REQUEST,
            -32600,
            "Invalid Request: Only one initialization request is allowed",
        );
    }
    if !init
        && let Some(v) = header(&headers, "mcp-protocol-version")
        && !VERSIONS.contains(&v)
    {
        return rpc_error(
            StatusCode::BAD_REQUEST,
            -32000,
            &format!(
                "Bad Request: Unsupported protocol version: {v} (supported versions: {})",
                VERSIONS.join(", ")
            ),
        );
    }
    let requests: Vec<Value> = messages.into_iter().filter(is_request).collect();
    if requests.is_empty() {
        // solo notifiche o risposte
        return StatusCode::ACCEPTED.into_response();
    }
    let st = state.clone();
    let answers = tokio::task::spawn_blocking(move || {
        let tools = tools(&st);
        requests
            .iter()
            .map(|m| answer(&st, &tools, m))
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let body = if answers.len() == 1 {
        answers.into_iter().next().unwrap_or_default()
    } else {
        Value::Array(answers)
    };
    axum::Json(body).into_response()
}

/// Il ponte stdio (`kelbo mcp`) e l'URL del server, senza il token: quello che serve per
/// configurare un client MCP (il pannello, l'estensione agents con `ctx.mcp_bridge()`)
pub fn client_config(state: &AppState) -> Value {
    let settings = crate::env::Settings::from_env();
    // il ponte è questo eseguibile (`kelbo mcp`), con il percorso assoluto (le app grafiche non
    // vedono il PATH della shell) e l'ambiente dell'istanza solo quando non è quello predefinito
    let mut env = Map::new();
    if state.port != crate::env::DEFAULT_PORT {
        env.insert("KELBO_PORT".into(), json!(state.port.to_string()));
    }
    if settings.config.is_some() {
        env.insert(
            "KELBO_CONFIG".into(),
            json!(state.store.path().to_string_lossy()),
        );
    }
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "kelbo".into());
    json!({
        "url": format!("http://127.0.0.1:{}/mcp", state.port),
        "bridge": { "command": exe, "args": ["mcp"], "env": env },
    })
}

/// `GET /api/core/mcp`: endpoint, token, ponte stdio e strumenti (per il pannello MCP)
pub fn panel(state: &AppState) -> Result<Value, ApiError> {
    let token = get_token(state.store.path()).map_err(|e| state.errors.internal(&e.to_string()))?;
    let b = client_config(state);
    let list: Vec<Value> = tools(state)
        .iter()
        .map(|t| json!({ "name": t.name, "extension": t.extension, "description": t.description, "readOnly": t.read_only }))
        .collect();
    Ok(json!({
        "url": b["url"],
        "token": token,
        "bridge": b["bridge"],
        "tools": list,
    }))
}

// ---- ponte stdio ----

/// `kelbo mcp`: un messaggio JSON-RPC per riga su stdin → POST /mcp dell'istanza (porta e file
/// del token come per il server, `KELBO_PORT`, `KELBO_CONFIG`), risposte su stdout. Nella
/// configurazione del client non c'è nessun segreto: il token è riletto a ogni richiesta, così
/// il ponte continua a funzionare dopo una rigenerazione.
pub fn bridge() -> i32 {
    use std::io::{BufRead, Write};
    let settings = crate::env::Settings::from_env();
    let errors = crate::errors::Errors::core();
    let config = settings.config_path();
    let origin = format!("http://127.0.0.1:{}", settings.port);
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("kelbo-mcp: {e}");
            return 1;
        }
    };
    let client: hyper_util::client::legacy::Client<_, http_body_util::Full<Bytes>> =
        hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
            .build_http();
    let mut version: Option<String> = None;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("kelbo-mcp: {e}");
                continue;
            }
        };
        let post = |token: String| {
            let mut b = hyper::Request::post(format!("{origin}/mcp"))
                .header("host", origin.trim_start_matches("http://"))
                .header("content-type", "application/json")
                .header("accept", "application/json, text/event-stream")
                .header("authorization", format!("Bearer {token}"));
            if let Some(v) = &version {
                b = b.header("mcp-protocol-version", v);
            }
            let req = b
                .body(http_body_util::Full::new(Bytes::from(line.clone())))
                .expect("richiesta");
            let client = client.clone();
            async move {
                let res = client.request(req).await.map_err(|_| ())?;
                let status = res.status();
                let body = http_body_util::BodyExt::collect(res.into_body())
                    .await
                    .map_err(|_| ())?
                    .to_bytes();
                Ok::<_, ()>((status, body))
            }
        };
        let read_token = || {
            std::fs::read_to_string(token_file(&config))
                .map(|t| t.trim().to_string())
                .unwrap_or_default()
        };
        // un 401 si ritenta una volta con il token riletto: il file nasce alla prima richiesta
        // al server, o il token è appena stato rigenerato
        let result = rt.block_on(async {
            let mut r = post(read_token()).await;
            if matches!(r, Ok((s, _)) if s == StatusCode::UNAUTHORIZED) {
                r = post(read_token()).await;
            }
            r
        });
        let failure = match result {
            Err(()) => {
                let mut p = Map::new();
                p.insert("url".into(), json!(origin));
                Some(errors.message("mcp_bridge_unreachable", &p))
            }
            Ok((s, _)) if s == StatusCode::UNAUTHORIZED => {
                let mut p = Map::new();
                p.insert("file".into(), json!(token_file(&config).to_string_lossy()));
                Some(errors.message("mcp_bridge_token", &p))
            }
            Ok((s, body)) if s.is_success() => {
                if !body.is_empty() {
                    let reply: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    // la versione negoziata va negli header delle richieste successive
                    for r in std::iter::once(&reply).chain(reply.as_array().into_iter().flatten()) {
                        if let Some(v) = r["result"]["protocolVersion"].as_str() {
                            version = Some(v.to_string());
                        }
                    }
                    let lines: Vec<&Value> = match &reply {
                        Value::Array(a) => a.iter().collect(),
                        one => vec![one],
                    };
                    for r in lines {
                        let _ = writeln!(out, "{r}");
                    }
                    let _ = out.flush();
                }
                None
            }
            Ok((s, body)) => {
                let detail = serde_json::from_slice::<Value>(&body)
                    .ok()
                    .and_then(|v| {
                        v["error"]["message"]
                            .as_str()
                            .or(v["error"].as_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| s.to_string());
                let mut p = Map::new();
                p.insert("error".into(), json!(format!("{} {detail}", s.as_u16())));
                Some(errors.message("mcp_bridge_failed", &p))
            }
        };
        if let Some(text) = failure {
            eprintln!("kelbo-mcp: {text}");
            if let Some(id) = msg.get("id").filter(|_| msg.get("method").is_some()) {
                let _ = writeln!(
                    out,
                    "{}",
                    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": text } })
                );
                let _ = out.flush();
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_nel_file_accanto_alla_config() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.json");
        // il file di prima della 2.13 viene rinominato e tenuto
        let old = "a".repeat(64);
        std::fs::write(dir.path().join(".devdock-mcp-token"), format!("{old}\n")).unwrap();
        assert_eq!(get_token(&config).unwrap(), old);
        assert!(dir.path().join(".kelbo-mcp-token").exists());
        let t = regenerate_token(&config).unwrap();
        assert!(valid_token(&t) && t != old);
        assert_eq!(get_token(&config).unwrap(), t);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(token_file(&config))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }
        assert!(same_token(&t, &t) && !same_token(&old, &t) && !same_token("ab", &t));
    }

    #[test]
    fn messaggi_json_rpc() {
        assert!(valid_message(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" })
        ));
        assert!(valid_message(
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
        ));
        assert!(valid_message(
            &json!({ "jsonrpc": "2.0", "id": "a", "result": {} })
        ));
        assert!(valid_message(
            &json!({ "jsonrpc": "2.0", "id": 2, "error": { "code": -1, "message": "x" } })
        ));
        assert!(!valid_message(&json!({ "id": 1, "method": "ping" })));
        assert!(!valid_message(
            &json!({ "jsonrpc": "2.0", "id": true, "method": "ping" })
        ));
        assert!(!valid_message(
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "ping", "params": [] })
        ));
        assert!(!valid_message(&json!([1])));
    }
}
