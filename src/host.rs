//! node-host: il processo Node.js che esegue i backend JavaScript delle estensioni
//! (docs/NODE-HOST.md). I suoi file sono incorporati nell'eseguibile e si scrivono nella cartella
//! di Kelbo al primo avvio di ogni versione. Il canale è JSON-RPC su TCP locale (una riga per
//! messaggio), con un segreto; le richieste di node-host si servono su thread propri, così il core
//! può chiamare node-host mentre una sua richiesta aspetta (le regole delle sezioni durante una
//! scrittura chiesta da un'estensione).

use crate::app::AppState;
use crate::config::Section;
use crate::errors::ApiError;
use crate::extensions::{Backend, Ext, Started};
use axum::http::StatusCode;
use rust_embed::RustEmbed;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

#[derive(RustEmbed)]
#[folder = "node-host/"]
struct Files;

const TIMEOUT: Duration = Duration::from_secs(30);

/// Errore di una chiamata a node-host: quello di un'estensione (stato e corpo come in Kelbo 2)
/// o del canale
#[derive(Debug, Clone)]
pub struct RpcError {
    pub message: String,
    pub data: Value,
}

impl RpcError {
    fn channel(m: impl Into<String>) -> Self {
        RpcError {
            message: m.into(),
            data: Value::Null,
        }
    }
    pub fn is_config(&self) -> bool {
        self.data["config"] == true
    }
    /// Come risposta HTTP del core (lo stesso che Kelbo 2 avrebbe mandato)
    pub fn to_api(&self, state: &AppState) -> ApiError {
        let Some(status) = self.data["status"]
            .as_u64()
            .and_then(|s| StatusCode::from_u16(s as u16).ok())
        else {
            return state.errors.internal(&self.message);
        };
        let body = self.data["body"].as_object().cloned().unwrap_or_default();
        let mut extra = body.clone();
        for k in ["error", "code", "params"] {
            extra.shift_remove(k);
        }
        ApiError {
            status,
            code: body
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            message: body
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or(&self.message)
                .into(),
            params: body
                .get("params")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default(),
            extra,
        }
    }
}

/// ApiError del core → errore JSON-RPC per node-host (`config`: errore di validazione)
fn api_to_rpc(e: &ApiError) -> Value {
    let mut body = Map::new();
    body.insert("error".into(), json!(e.message));
    if !e.code.is_empty() {
        body.insert("code".into(), json!(e.code));
    }
    if !e.params.is_empty() {
        body.insert("params".into(), Value::Object(e.params.clone()));
    }
    body.extend(e.extra.clone());
    json!({ "code": -32000, "message": e.message, "data": {
        "status": e.status.as_u16(), "config": e.status == StatusCode::BAD_REQUEST, "body": body } })
}

type Reply = mpsc::Sender<Result<Value, RpcError>>;

/// Risposta di Express quando nessuna rotta prende la richiesta (finalhandler)
pub fn express_404(method: &str, path: &str) -> axum::response::Response {
    let esc = |t: &str| {
        t.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#39;")
    };
    let body = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Error</title>\n</head>\n<body>\n<pre>Cannot {} {}</pre>\n</body>\n</html>\n",
        esc(method),
        esc(path)
    );
    let mut res = axum::response::Response::new(axum::body::Body::from(body));
    *res.status_mut() = StatusCode::NOT_FOUND;
    res.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    res
}

/// `/api/ext/<code>/*` verso node-host, in streaming nei due sensi (SSE comprese)
pub async fn proxy(state: Arc<AppState>, req: axum::extract::Request) -> axum::response::Response {
    use axum::response::IntoResponse;
    let host = state.host.read().expect("host").clone();
    let port = host
        .as_ref()
        .map(|h| h.port.load(Ordering::SeqCst))
        .unwrap_or(0);
    let Some(host) = host.filter(|_| port != 0) else {
        // node-host è caduto (si sta riavviando): le rotte delle sue estensioni non rispondono
        if state.host_restarting.load(Ordering::SeqCst) {
            let mut e = state.errors.internal("node-host non è attivo");
            e.status = StatusCode::BAD_GATEWAY;
            return e.into_response();
        }
        return express_404(req.method().as_str(), req.uri().path());
    };
    let pq = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/")
        .to_string();
    let (mut parts, body) = req.into_parts();
    let Ok(uri) = format!("http://127.0.0.1:{port}{pq}").parse() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    parts.uri = uri;
    if let Ok(v) = axum::http::HeaderValue::from_str(&host.secret) {
        parts.headers.insert("x-kelbo-host", v);
    }
    match state
        .client
        .request(axum::http::Request::from_parts(parts, body))
        .await
    {
        Ok(res) => res.map(axum::body::Body::new),
        Err(e) => {
            eprintln!("[node-host] {pq}: {e}");
            StatusCode::BAD_GATEWAY.into_response()
        }
    }
}

pub struct Host {
    state: Weak<AppState>,
    writer: Mutex<Option<TcpStream>>,
    pending: Mutex<HashMap<u64, Reply>>,
    next: AtomicU64,
    /// porta HTTP di node-host (0 finché non è pronto)
    pub port: AtomicU16,
    pub secret: String,
    child: Mutex<Option<Child>>,
    runtime: tokio::runtime::Handle,
    /// fermato da Kelbo (non è un crash: niente riavvio)
    stopping: std::sync::atomic::AtomicBool,
}

fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::fill(&mut b[..]);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// I file di node-host nella cartella di Kelbo (`node-host/<versione>-<impronta>`), con il
/// catalogo degli errori del core accanto (lib/errors.js lo legge da public/core/i18n)
fn install(home: &Path) -> std::io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let mut names: Vec<String> = Files::iter().map(|f| f.to_string()).collect();
    names.sort();
    let mut h = Sha256::new();
    for n in &names {
        h.update(n.as_bytes());
        h.update(
            Files::get(n)
                .map(|f| f.metadata.sha256_hash())
                .unwrap_or([0; 32]),
        );
    }
    let digest: String = h.finalize()[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let dir = home
        .join("node-host")
        .join(format!("{}-{digest}", crate::VERSION));
    if dir.join("main.js").is_file() {
        return Ok(dir);
    }
    let tmp = home
        .join("node-host")
        .join(format!(".tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    for n in &names {
        let p = tmp.join(n);
        std::fs::create_dir_all(p.parent().unwrap_or(&tmp))?;
        std::fs::write(&p, Files::get(n).map(|f| f.data).unwrap_or_default())?;
    }
    for tag in crate::i18n::catalog_tags() {
        let p = tmp.join("public/core/i18n").join(format!("{tag}.json"));
        std::fs::create_dir_all(p.parent().unwrap_or(&tmp))?;
        let data = crate::assets::file(&format!("core/i18n/{tag}.json")).unwrap_or_default();
        std::fs::write(p, data)?;
    }
    match std::fs::rename(&tmp, &dir) {
        Ok(()) => Ok(dir),
        // un'altra istanza l'ha appena scritta
        Err(_) if dir.join("main.js").is_file() => {
            let _ = std::fs::remove_dir_all(&tmp);
            Ok(dir)
        }
        Err(e) => Err(e),
    }
}

/// Eseguibile di Node.js: `KELBO_NODE`, altrimenti `node` del PATH
fn node_command() -> Command {
    let node = std::env::var_os("KELBO_NODE").unwrap_or_else(|| "node".into());
    #[allow(unused_mut)]
    let mut c = Command::new(node);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

impl Host {
    /// Avvia node-host e aspetta che sia pronto (connesso e con il suo server HTTP)
    pub fn start(
        state: &Arc<AppState>,
        home: &Path,
        runtime: tokio::runtime::Handle,
    ) -> Result<Arc<Host>, String> {
        let dir = install(home).map_err(|e| format!("node-host: {e}"))?;
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let rpc_port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let secret = random_hex(24);
        let mut cmd = node_command();
        cmd.arg(dir.join("main.js"))
            .env("KELBO_HOST_SECRET", &secret)
            .env("KELBO_HOST_PID", std::process::id().to_string())
            .env("KELBO_HOST_RPC", rpc_port.to_string())
            .env("KELBO_HOME", home)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "Node.js non trovato: serve per i backend JavaScript delle estensioni".to_string()
            } else {
                format!("node-host: {e}")
            }
        })?;
        // i log delle estensioni passano così come sono (in Kelbo 2 erano quelli del server)
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || forward(out));
        }
        if let Some(err) = child.stderr.take() {
            std::thread::spawn(move || forward(err));
        }
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let deadline = std::time::Instant::now() + TIMEOUT;
        let stream = loop {
            match listener.accept() {
                Ok((s, _)) => break s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if let Ok(Some(status)) = child.try_wait() {
                        return Err(format!("node-host uscito all'avvio ({status})"));
                    }
                    if std::time::Instant::now() > deadline {
                        let _ = child.kill();
                        return Err("node-host non si è collegato".into());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        stream.set_nonblocking(false).map_err(|e| e.to_string())?;
        stream.set_nodelay(true).ok();
        let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        let mut hello = String::new();
        reader.read_line(&mut hello).map_err(|e| e.to_string())?;
        let hello: Value = serde_json::from_str(&hello).unwrap_or(Value::Null);
        if hello["method"] != "host.hello" || hello["params"]["secret"] != secret.as_str() {
            let _ = child.kill();
            return Err("node-host: collegamento non riconosciuto".into());
        }
        let host = Arc::new(Host {
            state: Arc::downgrade(state),
            writer: Mutex::new(Some(stream)),
            pending: Mutex::default(),
            next: AtomicU64::new(1),
            port: AtomicU16::new(0),
            secret,
            child: Mutex::new(Some(child)),
            runtime,
            stopping: std::sync::atomic::AtomicBool::new(false),
        });
        let (ready_tx, ready_rx) = mpsc::channel::<()>();
        let h = host.clone();
        std::thread::spawn(move || h.read_loop(reader, ready_tx));
        ready_rx
            .recv_timeout(TIMEOUT)
            .map_err(|_| "node-host non è pronto".to_string())?;
        Ok(host)
    }

    fn send(&self, msg: &Value) -> Result<(), RpcError> {
        let mut w = self.writer.lock().expect("canale");
        let Some(s) = w.as_mut() else {
            return Err(RpcError::channel("node-host non è attivo"));
        };
        let mut line = serde_json::to_vec(msg).unwrap_or_default();
        line.push(b'\n');
        s.write_all(&line)
            .map_err(|e| RpcError::channel(format!("node-host: {e}")))
    }

    /// Chiamata con risposta (fino a 30 s). Si può usare anche da una richiesta di node-host.
    pub fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.call_for(method, params, TIMEOUT)
    }

    /// Come `call`, con un'attesa diversa (gli strumenti MCP possono durare minuti)
    pub fn call_for(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().expect("attese").insert(id, tx);
        if let Err(e) =
            self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
        {
            self.pending.lock().expect("attese").remove(&id);
            return Err(e);
        }
        let out = rx.recv_timeout(timeout);
        self.pending.lock().expect("attese").remove(&id);
        out.unwrap_or_else(|_| {
            Err(RpcError::channel(format!(
                "{method}: node-host non ha risposto in 30 s"
            )))
        })
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    fn read_loop(self: Arc<Self>, reader: BufReader<TcpStream>, ready: mpsc::Sender<()>) {
        for line in reader.lines() {
            let Ok(line) = line else { break };
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(method) = msg["method"].as_str().map(str::to_string) {
                if method == "host.ready" {
                    let port = msg["params"]["port"].as_u64().unwrap_or(0) as u16;
                    self.port.store(port, Ordering::SeqCst);
                    let _ = ready.send(());
                    continue;
                }
                // eventi dei processi dei provider: nell'ordine in cui arrivano
                if method == "provider.event" {
                    if let Some(state) = self.state.upgrade() {
                        crate::native::provider_event(&state, &msg["params"]);
                    }
                    continue;
                }
                let h = self.clone();
                std::thread::spawn(move || h.serve(&method, msg));
                continue;
            }
            let Some(id) = msg["id"].as_u64() else {
                continue;
            };
            if let Some(tx) = self.pending.lock().expect("attese").remove(&id) {
                let out = if msg.get("error").is_some_and(|e| !e.is_null()) {
                    Err(RpcError {
                        message: msg["error"]["message"].as_str().unwrap_or("errore").into(),
                        data: msg["error"]["data"].clone(),
                    })
                } else {
                    Ok(msg["result"].clone())
                };
                let _ = tx.send(out);
            }
        }
        // node-host se ne è andato: le attese finiscono subito
        *self.writer.lock().expect("canale") = None;
        self.port.store(0, Ordering::SeqCst);
        for (_, tx) in self.pending.lock().expect("attese").drain() {
            let _ = tx.send(Err(RpcError::channel("node-host è terminato")));
        }
        if let Some(mut c) = self.child.lock().expect("processo").take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if !self.stopping.load(Ordering::SeqCst)
            && let Some(state) = self.state.upgrade()
        {
            state.host_lost();
        }
    }

    /// Una richiesta di node-host (ctx delle estensioni)
    fn serve(&self, method: &str, msg: Value) {
        let id = msg.get("id").cloned().filter(|v| !v.is_null());
        let Some(state) = self.state.upgrade() else {
            return;
        };
        let out = self.handle(&state, method, &msg["params"]);
        let Some(id) = id else { return };
        let reply = match out {
            Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
            Err(e) => {
                let mut err = api_to_rpc(&e);
                // un servizio di un'estensione in Rust lancia come ctx.error (ApiError), mai
                // ConfigError
                if method == "service.call" {
                    err["data"]["config"] = json!(false);
                }
                json!({ "jsonrpc": "2.0", "id": id, "error": err })
            }
        };
        let _ = self.send(&reply);
    }

    fn handle(&self, s: &Arc<AppState>, method: &str, p: &Value) -> Result<Value, ApiError> {
        let text = |k: &str| p[k].as_str().unwrap_or_default().to_string();
        match method {
            "config.get" => Ok(s
                .store
                .load()?
                .get(&text("key"))
                .cloned()
                .unwrap_or(Value::Null)),
            "config.update" => {
                let values = p["values"].as_object().cloned().unwrap_or_default();
                s.store.update(|cfg| {
                    for (k, v) in values {
                        cfg.insert(k, v);
                    }
                    Ok(())
                })?;
                Ok(Value::Null)
            }
            "vault.state" => Ok(json!(s.vault.state()?)),
            "vault.isRecord" => Ok(json!(
                !p["value"].is_null() && crate::vault_crypto::valid_record(&p["value"])
            )),
            "vault.encrypt" => s.vault.encrypt(&crate::js::string(p.get("plaintext"))),
            "vault.decrypt" => Ok(json!(s.vault.decrypt(&p["box"])?)),
            "vault.openForeign" => {
                let (record, password) = (p["record"].clone(), p.get("password").cloned());
                Ok(json!(
                    self.runtime
                        .block_on(s.vault.open_foreign(record, password))?
                ))
            }
            "vault.foreignDecrypt" => {
                Ok(json!(s.vault.foreign_decrypt(
                    p["handle"].as_u64().unwrap_or(u64::MAX) as usize,
                    &p["box"]
                )?))
            }
            "projects.list" => {
                let wanted: Option<Vec<String>> = p["traits"].as_array().map(|l| {
                    l.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                });
                let list = crate::projects::list(&s.store)?;
                Ok(Value::Array(match wanted.filter(|w| !w.is_empty()) {
                    None => list,
                    Some(w) => list
                        .into_iter()
                        .filter(|x| s.traits.active(x).iter().any(|t| w.contains(t)))
                        .collect(),
                }))
            }
            "projects.get" => {
                Ok(crate::projects::get(&s.store, &text("id"))?.unwrap_or(Value::Null))
            }
            // servizi delle estensioni native per ctx.require() delle estensioni JavaScript
            "service.list" => Ok(crate::native::services(s, &text("code"))),
            "service.call" => {
                let args = p["args"].as_array().cloned().unwrap_or_default();
                crate::native::call_service(s, &text("code"), &text("name"), &args)
            }
            "projects.folders" => Ok(Value::Array(crate::projects::folders(&s.store)?)),
            "projects.traitsOf" => Ok(json!(s.traits.active(&p["project"]))),
            "events.emit" => {
                let data = p.get("data").cloned().unwrap_or(Value::Null);
                if let Err(e) = s.events.emit(&text("code"), &text("type"), data) {
                    eprintln!("[ext:{}] events.emit: {e}", text("code"));
                }
                Ok(Value::Null)
            }
            other => Err(s.errors.internal(&format!("metodo sconosciuto: {other}"))),
        }
    }

    /// Ferma node-host (ogni `shutdown()` delle estensioni, poi esce)
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.call("host.shutdown", json!({}));
        if let Some(mut c) = self.child.lock().expect("processo").take() {
            for _ in 0..50 {
                if matches!(c.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = c.kill();
        }
    }
}

fn forward(r: impl std::io::Read) {
    let mut err = std::io::stderr();
    for line in BufReader::new(r).lines().map_while(Result::ok) {
        let _ = writeln!(err, "{line}");
    }
}

/// Regole di una sezione di un'estensione: le chiede a node-host
fn section_for(host: &Arc<Host>, code: &str, key: &str, info: &Value) -> Section {
    let mut s = Section {
        owner: code.into(),
        empty: info.get("empty").cloned(),
        id_field: info["idField"].as_str().map(str::to_string),
        local: info["local"].as_bool(),
        ..Default::default()
    };
    if info["validate"] == true {
        let (h, c, k) = (host.clone(), code.to_string(), key.to_string());
        s.validate = Some(Arc::new(move |value, cfg, ctx| {
            h.call(
                "section.validate",
                json!({ "code": c, "key": k, "value": value, "cfg": cfg }),
            )
            .map(|_| ())
            .map_err(|e| {
                if e.is_config() {
                    let mut err = ctx.errors.config("section_invalid", Map::new());
                    err.message = e.data["body"]["error"]
                        .as_str()
                        .unwrap_or(&e.message)
                        .into();
                    err.code = e.data["body"]["code"].as_str().unwrap_or_default().into();
                    err.params = e.data["body"]["params"]
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    err
                } else {
                    let mut p = Map::new();
                    p.insert("section".into(), json!(k));
                    p.insert("error".into(), json!(e.message));
                    ctx.errors.config("section_invalid", p)
                }
            })
        }));
    }
    if info["normalize"] == true {
        let (h, c, k) = (host.clone(), code.to_string(), key.to_string());
        s.normalize = Some(Arc::new(move |value| {
            match h.call(
                "section.normalize",
                json!({ "code": c, "key": k, "value": value }),
            ) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[ext:{c}] normalize {k}: {}", e.message);
                    value
                }
            }
        }));
    }
    if info["merge"] == true {
        let (h, c, k) = (host.clone(), code.to_string(), key.to_string());
        s.merge = Some(Arc::new(move |current, incoming, ctx| {
            h.call(
                "section.merge",
                json!({ "code": c, "key": k, "current": current, "incoming": incoming }),
            )
            .map_err(|e| {
                let mut p = Map::new();
                p.insert("section".into(), json!(k));
                p.insert("error".into(), json!(e.message));
                ctx.errors.config("section_invalid", p)
            })
        }));
    }
    s
}

/// node-host come avvio dei backend per il gestore delle estensioni
pub struct NodeBackend(pub Arc<Host>);

impl Backend for NodeBackend {
    fn start(&self, ext: &Ext) -> Result<Started, String> {
        let out = self
            .0
            .call(
                "ext.start",
                json!({ "code": ext.code(), "dir": ext.dir, "manifest": ext.manifest }),
            )
            .map_err(|e| e.message)?;
        let mut sections = HashMap::new();
        for (key, info) in out["sections"].as_object().into_iter().flatten() {
            sections.insert(key.clone(), section_for(&self.0, ext.code(), key, info));
        }
        let has: HashSet<String> = out["has"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        Ok(Started { sections, has })
    }

    fn stop(&self, code: &str) {
        let _ = self.0.call("ext.stop", json!({ "code": code }));
    }

    fn state(&self, code: &str, ok: bool) {
        self.0
            .notify("ext.state", json!({ "code": code, "ok": ok }));
    }
}

impl crate::vault::Hooks for Host {
    fn locked(&self) {
        self.notify("vault.lock", json!({}));
    }
    fn reset(&self, cfg: &crate::config::Cfg) -> Result<Map<String, Value>, ApiError> {
        let s = self.state.upgrade();
        self.call("vault.reset", json!({ "cfg": cfg }))
            .map(|v| v.as_object().cloned().unwrap_or_default())
            .map_err(|e| match &s {
                Some(s) => e.to_api(s),
                None => crate::errors::Errors::core().internal(&e.message),
            })
    }
}
