//! Estensioni installate scritte in Rust (M7): un eseguibile per estensione, avviato e fermato da
//! Kelbo, che parla con il core sul canale di `kelbo_ext::wire` (docs/ARCHITECTURE.md, "Installed
//! extensions in Rust"). Per il resto del core è un `Extension` come quelli compilati dentro: le
//! rotte, gli stream, i download, gli strumenti MCP, le sezioni, i servizi e gli hook del vault
//! passano dallo stesso codice di `native.rs`.
use kelbo_ext::wire::{self, Incoming, Rpc};
use kelbo_ext::{Ctx, Extension, ProviderEvent, Request, Section, Service};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};

/// Attesa massima per collegarsi e presentarsi dopo l'avvio
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Attesa massima di `ext.shutdown` prima di fermare il processo
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
/// Attesa massima dopo un crash prima di riavviare
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Il nome dell'eseguibile nel manifest (`backend.executable`), se c'è
pub fn executable(manifest: &Value) -> Option<String> {
    manifest["backend"]["executable"]
        .as_str()
        .map(str::to_string)
}

/// Nome valido: un file in `bin/`, niente percorsi
fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Il percorso dell'eseguibile per questo sistema: `bin/<name>` (`.exe` su Windows)
pub fn path_of(dir: &Path, name: &str) -> Option<PathBuf> {
    if !name_ok(name) {
        return None;
    }
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    Some(dir.join("bin").join(file))
}

/// Uno stream o un download aperto verso il processo
enum Open {
    Sse(Arc<dyn kelbo_ext::Sse>),
    Body(Arc<dyn kelbo_ext::Body>),
}

/// Il processo e la sua connessione, anche attraverso i riavvii
struct Remote {
    code: String,
    exe: PathBuf,
    dir: PathBuf,
    data_dir: PathBuf,
    ctx: Arc<dyn Ctx>,
    conn: RwLock<Option<Arc<Rpc>>>,
    proc: Mutex<Option<kelbo_ext::process::Proc>>,
    /// fermato da Kelbo: niente riavvio
    stopping: AtomicBool,
    /// avvii, per riconoscere l'uscita di un processo vecchio
    generation: AtomicU64,
    crashes: AtomicU32,
    started_at: Mutex<Instant>,
    open: Mutex<HashMap<u64, Open>>,
    next_sid: AtomicU64,
    /// processi avviati dai provider dell'estensione (`served_start`): handle → dove vanno gli eventi
    started: Mutex<HashMap<u64, kelbo_ext::ProviderEvents>>,
}

/// L'estensione vista dal core
pub struct RemoteExt {
    remote: Arc<Remote>,
    handlers: &'static [&'static str],
    tools: &'static [&'static str],
    services: &'static [Service],
    sections: Vec<Value>,
    running: bool,
    project_links: bool,
    serves_providers: bool,
}

fn leak_list(v: &Value) -> &'static [&'static str] {
    let list: Vec<&'static str> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| &*Box::leak(s.to_string().into_boxed_str()))
        .collect();
    Box::leak(list.into_boxed_slice())
}

/// Avvia l'eseguibile dell'estensione e chiede cosa offre
pub fn start(
    code: &str,
    dir: &Path,
    name: &str,
    ctx: Arc<dyn Ctx>,
) -> Result<Box<dyn Extension>, String> {
    let exe =
        path_of(dir, name).ok_or_else(|| format!("nome dell'eseguibile non valido: {name}"))?;
    if !exe.is_file() {
        return Err(format!(
            "eseguibile mancante: bin/{}",
            exe.file_name().unwrap_or_default().to_string_lossy()
        ));
    }
    let remote = Arc::new(Remote {
        code: code.to_string(),
        exe,
        dir: dir.to_path_buf(),
        data_dir: ctx.data_dir(),
        ctx,
        conn: RwLock::new(None),
        proc: Mutex::new(None),
        stopping: AtomicBool::new(false),
        generation: AtomicU64::new(0),
        crashes: AtomicU32::new(0),
        started_at: Mutex::new(Instant::now()),
        open: Mutex::new(HashMap::new()),
        next_sid: AtomicU64::new(1),
        started: Mutex::new(HashMap::new()),
    });
    let desc = match launch(&remote) {
        Ok(d) => d,
        Err(e) => {
            remote.stop();
            return Err(e);
        }
    };
    let services: Vec<Service> = desc["services"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            Some(Service {
                name: Box::leak(s["name"].as_str()?.to_string().into_boxed_str()),
                is_async: s["async"] == true,
            })
        })
        .collect();
    Ok(Box::new(RemoteExt {
        handlers: leak_list(&desc["handlers"]),
        tools: leak_list(&desc["tools"]),
        services: Box::leak(services.into_boxed_slice()),
        sections: desc["sections"].as_array().cloned().unwrap_or_default(),
        running: desc["running"] == true,
        project_links: desc["projectLinks"] == true,
        serves_providers: desc["servesProviders"] == true,
        remote,
    }))
}

/// Un avvio: processo, connessione, presentazione, `ext.start`
fn launch(remote: &Arc<Remote>) -> Result<Value, String> {
    let gen_ = remote.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let secret = format!(
        "{}{}",
        kelbo_ext::random_uuid().replace('-', ""),
        kelbo_ext::random_uuid().replace('-', "")
    );
    let port_s = port.to_string();
    let pid_s = std::process::id().to_string();
    let env = [
        ("KELBO_EXT_RPC", port_s.as_str()),
        ("KELBO_EXT_SECRET", secret.as_str()),
        ("KELBO_EXT_CODE", remote.code.as_str()),
        // il processo di Kelbo (`process.pid` per le estensioni JavaScript)
        ("KELBO_PID", pid_s.as_str()),
    ];
    let tag = format!("[{}]", remote.code);
    let weak = Arc::downgrade(remote);
    let proc = kelbo_ext::process::spawn_streams(
        &remote.exe.to_string_lossy(),
        &[],
        kelbo_ext::process::Options {
            cwd: Some(&remote.dir),
            group: true,
            env: &env,
            ..Default::default()
        },
        move |_, text| {
            for line in text.lines() {
                eprintln!("{tag} {line}");
            }
        },
        move |code| {
            if let Some(r) = weak.upgrade() {
                r.exited(gen_, code);
            }
        },
    )
    .map_err(|e| format!("avvio di {}: {}", remote.exe.display(), e.code))?;
    *remote.proc.lock().expect("proc") = Some(proc);
    *remote.started_at.lock().expect("start") = Instant::now();

    // il processo si collega
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let stream = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > deadline || remote.generation.load(Ordering::SeqCst) != gen_ {
                    return Err("l'eseguibile non si è collegato a Kelbo".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    drop(listener);
    stream.set_nonblocking(false).map_err(|e| e.to_string())?;

    let (hello_tx, hello_rx) = std::sync::mpsc::channel::<()>();
    let hello_tx = Mutex::new(Some(hello_tx));
    let greeted = Arc::new(AtomicBool::new(false));
    let weak = Arc::downgrade(remote);
    let weak_close = Arc::downgrade(remote);
    let rpc = Rpc::start(
        stream,
        Arc::new(move |rpc, m| {
            let Some(r) = weak.upgrade() else { return };
            match m {
                Incoming::Request { id, method, params } if method == "ext.hello" => {
                    let ok = params["secret"].as_str().is_some_and(|s| same(s, &secret))
                        && params["protocol"].as_u64() == Some(wire::PROTOCOL as u64);
                    if !ok {
                        rpc.reply(
                            id,
                            Err(kelbo_ext::Error::internal("presentazione non valida")),
                        );
                        rpc.close();
                        return;
                    }
                    greeted.store(true, Ordering::SeqCst);
                    rpc.reply(
                        id,
                        Ok(json!({
                            "code": r.code, "dir": r.dir.to_string_lossy(),
                            "dataDir": r.data_dir.to_string_lossy(),
                            "sseNotify": true,
                        })),
                    );
                    if let Some(tx) = hello_tx.lock().expect("hello").take() {
                        let _ = tx.send(());
                    }
                }
                _ if !greeted.load(Ordering::SeqCst) => {
                    if let Incoming::Request { id, .. } = m {
                        rpc.reply(
                            id,
                            Err(kelbo_ext::Error::internal("presentazione mancante")),
                        );
                    }
                }
                Incoming::Request { id, method, params } => {
                    let out = r.serve(&method, &params);
                    rpc.reply(id, out);
                }
                Incoming::Notification { method, params } => r.notified(&method, &params),
            }
        }),
        Box::new(move || {
            if let Some(r) = weak_close.upgrade() {
                r.disconnected(gen_);
            }
        }),
    )
    .map_err(|e| e.to_string())?;
    let left = deadline.saturating_duration_since(Instant::now());
    if hello_rx.recv_timeout(left).is_err() {
        rpc.close();
        return Err("l'eseguibile non si è presentato".into());
    }
    let desc = rpc
        .call_timeout("ext.start", json!({}), Some(CONNECT_TIMEOUT))
        .map_err(|e| wire::error_from_rpc(&e).name)?;
    if desc["protocol"].as_u64() != Some(wire::PROTOCOL as u64) {
        rpc.close();
        return Err("protocollo dell'eseguibile diverso da quello di Kelbo".into());
    }
    *remote.conn.write().expect("conn") = Some(rpc);
    Ok(desc)
}

/// Confronto a tempo costante del segreto
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Risposta quando il processo non c'è (si sta riavviando): 502, come node-host caduto
fn unavailable() -> kelbo_ext::Error {
    let mut e = kelbo_ext::Error::internal("l'estensione non è attiva");
    e.status = 502;
    e
}

impl Remote {
    fn conn(&self) -> Option<Arc<Rpc>> {
        self.conn
            .read()
            .expect("conn")
            .clone()
            .filter(|c| !c.is_closed())
    }

    fn call(&self, method: &str, params: Value) -> kelbo_ext::Result<Value> {
        self.conn()
            .ok_or_else(unavailable)?
            .call_ext(method, params)
    }

    /// La connessione è finita: se non l'ha chiusa Kelbo, il processo va riavviato
    fn disconnected(self: &Arc<Self>, gen_: u64) {
        if self.generation.load(Ordering::SeqCst) != gen_ || self.stopping.load(Ordering::SeqCst) {
            return;
        }
        self.conn.write().expect("conn").take();
        if let Some(p) = self.proc.lock().expect("proc").take() {
            p.kill_group(true);
        }
        self.restart_later(gen_);
    }

    /// Il processo è uscito
    fn exited(self: &Arc<Self>, gen_: u64, code: Option<Value>) {
        if self.generation.load(Ordering::SeqCst) != gen_ || self.stopping.load(Ordering::SeqCst) {
            return;
        }
        eprintln!(
            "[{}] l'eseguibile è uscito ({})",
            self.code,
            code.map(|c| c.to_string())
                .unwrap_or_else(|| "segnale".into())
        );
        if let Some(c) = self.conn.write().expect("conn").take() {
            c.close();
        }
        self.lost_started();
        self.restart_later(gen_);
    }

    /// Riavvio dopo un'attesa che cresce a ogni crash ravvicinato (fino a 30 s)
    fn restart_later(self: &Arc<Self>, gen_: u64) {
        // una sola volta per avvio (uscita e connessione chiusa arrivano tutte e due)
        if self
            .generation
            .compare_exchange(gen_, gen_ + 1_000_000, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let lived = self.started_at.lock().expect("start").elapsed();
        let n = if lived > Duration::from_secs(60) {
            self.crashes.store(1, Ordering::SeqCst);
            1
        } else {
            self.crashes.fetch_add(1, Ordering::SeqCst) + 1
        };
        let wait = Duration::from_millis(500u64.saturating_mul(1 << n.min(6))).min(MAX_BACKOFF);
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(wait);
            let Some(r) = weak.upgrade() else { return };
            if r.stopping.load(Ordering::SeqCst) {
                return;
            }
            if let Err(e) = launch(&r) {
                eprintln!("[{}] riavvio non riuscito: {e}", r.code);
                let g = r.generation.load(Ordering::SeqCst);
                if let Some(p) = r.proc.lock().expect("proc").take() {
                    p.kill_group(true);
                }
                r.restart_later(g);
            }
        });
    }

    /// Fermo: `ext.shutdown`, poi il process group
    fn stop(&self) {
        if self.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(c) = self.conn.write().expect("conn").take() {
            let _ = c.call_timeout("ext.shutdown", json!({}), Some(SHUTDOWN_TIMEOUT));
            c.close();
        }
        self.lost_started();
        if let Some(p) = self.proc.lock().expect("proc").take() {
            p.kill_group(false);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                p.kill_group(true);
            });
        }
    }

    fn notified(&self, method: &str, p: &Value) {
        match method {
            // una riga SSE senza risposta (le estensioni che lo sanno, vedi "sseNotify"): se il
            // client se n'è andato, l'estensione lo sa da "stream.closed"
            "sse.send" => {
                let sid = p["sid"].as_u64().unwrap_or(0);
                let sent = match self.open_of(sid) {
                    Some(Open::Sse(sse)) => match p.get("comment").and_then(Value::as_str) {
                        Some(c) => sse.comment(c),
                        None => {
                            let kind = p["type"].as_str().unwrap_or("");
                            match p.get("id").and_then(Value::as_str) {
                                Some(id) => sse.send_id(kind, p["data"].clone(), id),
                                None => sse.send(kind, p["data"].clone()),
                            }
                        }
                    },
                    _ => false,
                };
                if !sent && let Some(conn) = self.conn() {
                    conn.notify("stream.closed", json!({ "sid": sid }));
                }
            }
            "events.emit" => self
                .ctx
                .emit(p["type"].as_str().unwrap_or(""), p["data"].clone()),
            // un evento di un processo avviato da un provider dell'estensione
            "provided.event" => {
                let handle = p["handle"].as_u64().unwrap_or(0);
                let Some(ev) = wire::provider_event_from_json(&p["event"]) else {
                    return;
                };
                let events = {
                    let mut started = self.started.lock().expect("started");
                    if matches!(ev, ProviderEvent::Exit(_)) {
                        started.remove(&handle)
                    } else {
                        started.get(&handle).cloned()
                    }
                };
                if let Some(events) = events {
                    events(ev);
                }
            }
            _ => {}
        }
    }

    /// Il processo non c'è più: i processi avviati dai suoi provider risultano usciti
    fn lost_started(&self) {
        let all: Vec<_> = self.started.lock().expect("started").drain().collect();
        for (_, events) in all {
            events(ProviderEvent::Exit(None));
        }
    }

    fn open_of(&self, sid: u64) -> Option<Open> {
        self.open.lock().expect("open").get(&sid).map(|o| match o {
            Open::Sse(s) => Open::Sse(s.clone()),
            Open::Body(b) => Open::Body(b.clone()),
        })
    }

    /// Una richiesta dell'estensione: il suo `ctx`
    fn serve(&self, method: &str, p: &Value) -> kelbo_ext::Result<Value> {
        let ctx = &self.ctx;
        let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
        let args = || p["args"].as_array().cloned().unwrap_or_default();
        let sid = p["sid"].as_u64().unwrap_or(0);
        match method {
            "ctx.message" => Ok(json!(ctx.message(&wire::error_from_json(&p["error"])))),
            "projects.list" => {
                let traits: Vec<String> = p["traits"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str().map(str::to_string))
                    .collect();
                let t: Vec<&str> = traits.iter().map(String::as_str).collect();
                Ok(json!(
                    ctx.projects(&t)
                        .into_iter()
                        .map(|p| p.raw)
                        .collect::<Vec<_>>()
                ))
            }
            "projects.get" => Ok(ctx.project(&s("id")).map(|p| p.raw).unwrap_or(Value::Null)),
            "config.get" => Ok(ctx.config_get(&s("key"))),
            "config.update" => ctx
                .config_update(wire::map(p.get("values")))
                .map(|_| Value::Null),
            "provider.list" => Ok(json!(
                ctx.providers(&s("capability"))
                    .iter()
                    .map(wire::provider_to_json)
                    .collect::<Vec<_>>()
            )),
            "provider.call" => ctx
                .provider_call(&s("capability"), &s("id"), &s("method"), args())
                .map(|v| json!({ "has": v.is_some(), "value": v })),
            "provider.start" => ctx.provider_start(
                &s("capability"),
                &s("id"),
                p["handle"].as_u64().unwrap_or(0),
                args(),
            ),
            "provider.stop" => {
                ctx.provider_stop(p["handle"].as_u64().unwrap_or(0), p["force"] == true);
                Ok(Value::Null)
            }
            "provider.invoke" => {
                ctx.provider_invoke(&s("capability"), &s("id"), p["request"].clone())
            }
            "provider.handle" => ctx.provider_handle(
                &s("capability"),
                &s("id"),
                &s("op"),
                p["handle"].as_u64().unwrap_or(0),
            ),
            "ctx.require" => Ok(json!(ctx.require(&s("code")))),
            "service.call" => ctx.service_call(&s("code"), &s("name"), &args()),
            "vault.state" => ctx.vault_state().map(Value::String),
            "mcp.bridge" => ctx.mcp_bridge(),
            "vault.encrypt" => ctx.vault_encrypt(&s("plaintext")),
            "vault.decrypt" => ctx.vault_decrypt(&p["box"]).map(Value::String),
            "vault.isRecord" => Ok(json!(ctx.vault_is_record(&p["value"]))),
            "vault.openForeign" => ctx
                .vault_open_foreign(&p["record"], p.get("password").filter(|v| !v.is_null()))
                .map(|h| json!(h)),
            "vault.foreignDecrypt" => ctx
                .vault_foreign_decrypt(p["handle"].as_u64().unwrap_or(0), &p["box"])
                .map(Value::String),
            "sse.send" => Ok(json!(match self.open_of(sid) {
                Some(Open::Sse(sse)) => match p.get("comment").and_then(Value::as_str) {
                    Some(c) => sse.comment(c),
                    None => match p.get("id").and_then(Value::as_str) {
                        Some(id) => sse.send_id(&s("type"), p["data"].clone(), id),
                        None => sse.send(&s("type"), p["data"].clone()),
                    },
                },
                _ => false,
            })),
            "sse.end" => {
                if let Some(Open::Sse(sse)) = self.open_of(sid) {
                    sse.end();
                }
                Ok(Value::Null)
            }
            "body.head" => {
                if let Some(Open::Body(b)) = self.open_of(sid) {
                    let headers: Vec<(String, String)> = p["headers"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|h| {
                            Some((h[0].as_str()?.to_string(), h[1].as_str()?.to_string()))
                        })
                        .collect();
                    b.head(p["status"].as_u64().unwrap_or(200) as u16, headers);
                }
                Ok(Value::Null)
            }
            "body.write" => Ok(json!(match self.open_of(sid) {
                Some(Open::Body(b)) => {
                    let data = wire::base64_decode(&s("data"))
                        .ok_or_else(|| kelbo_ext::Error::internal("pezzo non valido"))?;
                    b.write(&data)
                }
                _ => false,
            })),
            _ => Err(kelbo_ext::Error::internal(format!(
                "metodo sconosciuto: {method}"
            ))),
        }
    }

    /// Uno stream o un download. Un download finisce quando il gestore ritorna; uno stream SSE,
    /// come `ctx.sse(res)` di Kelbo 2, resta aperto anche dopo (il processo continua a scriverci)
    /// finché il processo lo chiude (`sse.end`), il client se ne va (glielo si dice con
    /// `stream.closed`) o il processo esce (lo stream si chiude)
    fn opened(
        self: &Arc<Self>,
        method: &str,
        handler: &str,
        req: &Request,
        open: Open,
    ) -> kelbo_ext::Result<()> {
        let conn = self.conn().ok_or_else(unavailable)?;
        let sid = self.next_sid.fetch_add(1, Ordering::SeqCst);
        let sse = match &open {
            Open::Sse(s) => Some(s.clone()),
            Open::Body(_) => None,
        };
        let closed: Box<dyn Fn() -> bool + Send> = match &open {
            Open::Sse(s) => {
                let s = s.clone();
                Box::new(move || s.closed())
            }
            Open::Body(b) => {
                let b = b.clone();
                Box::new(move || b.closed())
            }
        };
        self.open.lock().expect("open").insert(sid, open);
        // gestore tornato e stream da chiudere (download, o errore)
        let done = Arc::new(AtomicBool::new(false));
        // gestore tornato senza errori: lo stream SSE resta del processo
        let kept = Arc::new(AtomicBool::new(false));
        {
            let (done, kept, conn, me) = (done.clone(), kept.clone(), conn.clone(), self.clone());
            std::thread::spawn(move || {
                loop {
                    if done.load(Ordering::SeqCst) {
                        return;
                    }
                    if conn.is_closed() {
                        if kept.load(Ordering::SeqCst)
                            && let Some(s) = &sse
                        {
                            s.end();
                        }
                        break;
                    }
                    if closed() {
                        conn.notify("stream.closed", json!({ "sid": sid }));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                me.open.lock().expect("open").remove(&sid);
            });
        }
        let out = conn.call_ext(
            method,
            json!({ "sid": sid, "handler": handler, "req": wire::request_to_json(req) }),
        );
        if out.is_ok() && method == "ext.stream" {
            kept.store(true, Ordering::SeqCst);
        } else {
            done.store(true, Ordering::SeqCst);
            self.open.lock().expect("open").remove(&sid);
        }
        out.map(|_| ())
    }
}

impl Drop for RemoteExt {
    fn drop(&mut self) {
        self.remote.stop();
    }
}

impl Extension for RemoteExt {
    fn handlers(&self) -> &'static [&'static str] {
        self.handlers
    }
    fn tools(&self) -> &'static [&'static str] {
        self.tools
    }
    fn services(&self) -> &'static [Service] {
        self.services
    }
    fn has_running(&self) -> bool {
        self.running
    }
    fn has_project_links(&self) -> bool {
        self.project_links
    }
    fn sections(&self) -> Vec<Section> {
        self.sections
            .iter()
            .map(|d| {
                let key = d["key"].as_str().unwrap_or("").to_string();
                let mut s = Section {
                    key: key.clone(),
                    empty: d.get("empty").filter(|v| !v.is_null()).cloned(),
                    id_field: d["idField"].as_str().map(str::to_string),
                    local: d["local"].as_bool(),
                    ..Default::default()
                };
                let weak = || Arc::downgrade(&self.remote);
                if d["validate"] == true {
                    let (w, key) = (weak(), key.clone());
                    s.validate = Some(Arc::new(move |value: &Value, cfg: &Map<String, Value>| {
                        let r: Weak<Remote> = w.clone();
                        r.upgrade()
                            .ok_or_else(unavailable)?
                            .call(
                                "section.validate",
                                json!({ "key": key, "value": value, "cfg": cfg }),
                            )
                            .map(|_| ())
                    }));
                }
                if d["normalize"] == true {
                    let (w, key) = (weak(), key.clone());
                    s.normalize = Some(Arc::new(move |value: Value| {
                        let Some(r) = w.upgrade() else { return value };
                        r.call(
                            "section.normalize",
                            json!({ "key": key, "value": value.clone() }),
                        )
                        .unwrap_or(value)
                    }));
                }
                if d["merge"] == true {
                    let (w, key) = (weak(), key.clone());
                    s.merge = Some(Arc::new(move |current: Option<&Value>, incoming: Value| {
                        w.upgrade().ok_or_else(unavailable)?.call(
                            "section.merge",
                            json!({ "key": key, "current": current, "incoming": incoming }),
                        )
                    }));
                }
                s
            })
            .collect()
    }
    fn route(&self, handler: &str, req: &Request) -> kelbo_ext::Result<Value> {
        self.remote.call(
            "ext.route",
            json!({ "handler": handler, "req": wire::request_to_json(req) }),
        )
    }
    fn stream(
        &self,
        handler: &str,
        req: &Request,
        sse: Arc<dyn kelbo_ext::Sse>,
    ) -> kelbo_ext::Result<()> {
        self.remote
            .opened("ext.stream", handler, req, Open::Sse(sse))
    }
    fn download(
        &self,
        handler: &str,
        req: &Request,
        body: Arc<dyn kelbo_ext::Body>,
    ) -> kelbo_ext::Result<()> {
        self.remote
            .opened("ext.download", handler, req, Open::Body(body))
    }
    fn tool(&self, handler: &str, args: &Value) -> kelbo_ext::Result<Value> {
        self.remote
            .call("ext.tool", json!({ "handler": handler, "args": args }))
    }
    fn service(&self, name: &str, args: &[Value]) -> kelbo_ext::Result<Value> {
        self.remote
            .call("ext.service", json!({ "name": name, "args": args }))
    }
    fn running(&self) -> Vec<Value> {
        self.remote
            .call("ext.running", json!({}))
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
    }
    fn project_links(&self, project: &Value) -> Vec<Value> {
        self.remote
            .call("ext.projectLinks", json!({ "project": project }))
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
    }
    fn detect_trait(&self, id: &str, dir: &Path) -> bool {
        self.remote
            .call("ext.detectTrait", json!({ "id": id, "dir": dir }))
            .is_ok_and(|v| v == true)
    }
    fn serves_providers(&self) -> bool {
        self.serves_providers
    }
    fn served_call(
        &self,
        handler: &str,
        method: &str,
        args: &[Value],
    ) -> kelbo_ext::Result<Option<Value>> {
        let v = self.remote.call(
            "ext.providerCall",
            json!({ "handler": handler, "method": method, "args": args }),
        )?;
        Ok((v["has"] == true).then(|| v["value"].clone()))
    }
    fn served_invoke(&self, handler: &str, request: &Value) -> kelbo_ext::Result<Value> {
        self.remote.call(
            "ext.providerInvoke",
            json!({ "handler": handler, "request": request }),
        )
    }
    fn served_handle(&self, handler: &str, op: &str, handle: u64) -> kelbo_ext::Result<Value> {
        self.remote.call(
            "ext.providerHandle",
            json!({ "handler": handler, "op": op, "handle": handle }),
        )
    }
    fn served_start(
        &self,
        handler: &str,
        handle: u64,
        args: &[Value],
        events: kelbo_ext::ProviderEvents,
    ) -> kelbo_ext::Result<Value> {
        // registrato prima: gli eventi possono arrivare prima della risposta
        self.remote
            .started
            .lock()
            .expect("started")
            .insert(handle, events);
        let out = self.remote.call(
            "ext.providerStart",
            json!({ "handler": handler, "handle": handle, "args": args }),
        );
        if out.is_err() {
            self.remote.started.lock().expect("started").remove(&handle);
        }
        out
    }
    fn served_stop(&self, handle: u64, force: bool) {
        let _ = self.remote.call(
            "ext.providerStop",
            json!({ "handle": handle, "force": force }),
        );
    }
    fn provider_event(&self, handle: u64, event: ProviderEvent) {
        if let Some(c) = self.remote.conn() {
            c.notify(
                "ext.providerEvent",
                json!({ "handle": handle, "event": wire::provider_event_to_json(&event) }),
            );
        }
    }
    fn shutdown(&self) {
        self.remote.stop();
    }
    fn vault_lock(&self) {
        let _ = self.remote.call("vault.lock", json!({}));
    }
    fn vault_reset(&self, cfg: &Map<String, Value>) -> kelbo_ext::Result<Map<String, Value>> {
        self.remote
            .call("vault.reset", json!({ "cfg": cfg }))
            .map(|v| wire::map(Some(&v)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomi_degli_eseguibili() {
        let d = Path::new("/x");
        assert!(path_of(d, "kelbo-notes").is_some());
        for bad in ["", "../a", "a/b", ".hidden", "a b", "a\\b"] {
            assert!(path_of(d, bad).is_none(), "{bad}");
        }
        let p = path_of(d, "n").unwrap();
        assert_eq!(p.parent().unwrap(), Path::new("/x/bin"));
    }
}
