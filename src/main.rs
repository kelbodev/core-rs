//! Kelbo 3: core in Rust. Un solo eseguibile: server HTTP con il frontend incorporato e, se c'è
//! uno schermo, una finestra propria (`--headless` per il solo server, es. come servizio).

use kelbo::{VERSION, app, env};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

const HELP: &str = "Uso: kelbo [--headless] [--version]
       kelbo open [--port <porta>]
       kelbo service install | uninstall | status | print
       kelbo ext list | install <url|codice> | update <codice> | remove <codice> | check
       kelbo mcp

  --headless   solo il server: l'interfaccia si apre nel browser su http://localhost:<porta>
  open         solo la finestra, su un Kelbo già attivo (es. da Windows su Kelbo dentro WSL)
  service      avvio all'accesso come servizio dell'utente, senza PM2 (kelbo service per i dettagli)
  ext          estensioni installate (kelbo ext per i dettagli)
  mcp          ponte stdio verso il server MCP di Kelbo (per Claude Desktop e simili)

Variabili: KELBO_PORT (predefinita 3500), KELBO_CONFIG, KELBO_HOME, KELBO_HEADLESS=1";

fn main() {
    let mut headless = env::flag("HEADLESS");
    // `kelbo mcp`: ponte stdio verso il server MCP (Claude Desktop e simili)
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        std::process::exit(kelbo::mcp::bridge());
    }
    // `kelbo service …`: avvio all'accesso come servizio dell'utente
    if std::env::args().nth(1).as_deref() == Some("service") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(kelbo::service::main(&args));
    }
    // `kelbo open`: solo la finestra, su un Kelbo già attivo (mai un server)
    if std::env::args().nth(1).as_deref() == Some("open") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(open(&args));
    }
    // `kelbo ext …`: estensioni installate dalla riga di comando
    if std::env::args().nth(1).as_deref() == Some("ext") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(kelbo::cli::ext(&args));
    }
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" | "-V" => return println!("kelbo {VERSION}"),
            "--help" | "-h" => return println!("kelbo {VERSION}\n\n{HELP}"),
            "--headless" => headless = true,
            // avviato dal servizio: solo il server, e il riavvio lo fa il gestore dei servizi
            "--service" => {
                headless = true;
                kelbo::update::set_service();
            }
            other => {
                eprintln!("kelbo: opzione sconosciuta {other} (--help)");
                std::process::exit(2);
            }
        }
    }
    // Windows: la voce Run avvia un programma con la console; Kelbo riparte senza finestra
    #[cfg(windows)]
    if kelbo::update::is_service() && env::var("DETACHED").is_none() {
        use std::os::windows::process::CommandExt;
        let exe = std::env::current_exe().expect("eseguibile");
        let spawned = std::process::Command::new(exe)
            .args(std::env::args_os().skip(1))
            .env("KELBO_DETACHED", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
            .creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000)
            .spawn();
        std::process::exit(if spawned.is_ok() { 0 } else { 1 });
    }
    if !headless && !kelbo_window::available() {
        eprintln!(
            "kelbo: nessuno schermo (o finestra non inclusa in questa build): solo il server"
        );
        headless = true;
    }

    let settings = env::Settings::from_env();
    let url = format!("http://127.0.0.1:{}/", settings.port);
    // solo localhost, come Kelbo 2: la dashboard non è raggiungibile da altri computer
    let listener = match bind(settings.port) {
        Ok(l) => l,
        Err(e) => {
            // un altro Kelbo (2 o 3) è già su questa porta: la finestra si apre su quello
            if is_kelbo(settings.port) {
                if headless {
                    eprintln!("kelbo: Kelbo è già attivo su {url}");
                    std::process::exit(1);
                }
                println!("Kelbo è già attivo su {url}: apro la finestra");
                if !kelbo_window::run(&url, || {}) {
                    eprintln!("kelbo: finestra non disponibile; l'interfaccia è su {url}");
                    std::process::exit(1);
                }
                return;
            }
            eprintln!("kelbo: porta {} non disponibile: {e}", settings.port);
            std::process::exit(1);
        }
    };
    listener
        .set_nonblocking(true)
        .expect("socket non bloccante");

    // primo avvio: ~/.kelbo3 da una copia di ~/.kelbo (senza le estensioni installate)
    env::adopt_kelbo2_home(&settings);
    // primo avvio accanto a Kelbo 2: la sua configurazione copiata (non spostata)
    env::adopt_kelbo2_config(&settings);
    let config = settings.config_path();
    let state =
        app::AppState::with_extensions(settings.port, config.clone(), settings.extension_dirs());
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let shown = url.clone();
    let server = std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().expect("runtime tokio");
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).expect("listener tokio");
            let st = state.clone();
            let home = settings.home_dir();
            tokio::task::spawn_blocking(move || st.load_extensions(&home))
                .await
                .expect("estensioni");
            // stesse righe di Kelbo 2 (chi lo avvia, test compresi, aspetta "Estensioni:")
            println!("Kelbo {VERSION} → {shown}");
            println!("Config: {}", config.display());
            let active: Vec<String> = state
                .extensions
                .list()
                .iter()
                .filter(|e| e["state"] != "disabled")
                .map(|e| kelbo::js::string(e.get("code")))
                .collect();
            println!(
                "Estensioni: {}",
                if active.is_empty() {
                    "nessuna".to_string()
                } else {
                    active.join(", ")
                }
            );
            let st = state.clone();
            let shutdown = async move {
                tokio::select! {
                    _ = stop_rx => {}
                    _ = signal() => {}
                    _ = kelbo::update::restart_requested() => {}
                }
                // come Kelbo 2: ogni shutdown() delle estensioni (tunnel, processi) prima di uscire
                let _ = tokio::task::spawn_blocking(move || st.shutdown()).await;
                // riavvio dall'interfaccia: il servizio riparte da solo, altrimenti ci si rilancia
                if kelbo::update::restarting() {
                    kelbo::update::relaunch();
                }
                std::process::exit(0);
            };
            if let Err(e) = app::serve(listener, state, shutdown).await {
                eprintln!("kelbo: {e}");
            }
        });
        // fermato il server (segnale o finestra chiusa) esce tutto Kelbo, finestra compresa
        std::process::exit(0);
    });

    if headless {
        let _ = server.join();
        return;
    }
    // la finestra gira sul thread principale (obbligatorio su macOS); chiusa la finestra, Kelbo
    // esce dopo lo shutdown() delle estensioni. Su Linux, se la finestra non si apre (manca
    // WebKitGTK), Kelbo resta il server
    // il canale di stop resta qui: se la finestra non si apre, la chiusura passata a run() viene
    // buttata via e un canale chiuso fermerebbe il server
    let stop = std::sync::Arc::new(std::sync::Mutex::new(Some(stop_tx)));
    let sender = stop.clone();
    let server = std::sync::Arc::new(std::sync::Mutex::new(Some(server)));
    let joined = server.clone();
    let closed = kelbo_window::run(&url, move || {
        if let Some(tx) = sender.lock().ok().and_then(|mut s| s.take()) {
            let _ = tx.send(());
        }
        if let Some(h) = joined.lock().ok().and_then(|mut s| s.take()) {
            let _ = h.join();
        }
    });
    if !closed {
        eprintln!("kelbo: finestra non disponibile, solo il server: l'interfaccia è su {url}");
    }
    let handle = server.lock().ok().and_then(|mut s| s.take());
    if let Some(h) = handle {
        let _ = h.join();
    }
    drop(stop);
}

// `kelbo open [--port N]`: la finestra su un Kelbo già attivo su questo computer (127.0.0.1).
// Da Windows apre Kelbo che gira dentro WSL: WSL2 porta le sue porte su localhost di Windows
fn open(args: &[String]) -> i32 {
    let mut port = env::Settings::from_env().port;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match (a.as_str(), it.next()) {
            ("--port", Some(p)) => match p.parse::<u16>() {
                Ok(p) if p > 0 => port = p,
                _ => {
                    eprintln!("kelbo open: porta non valida: {p}");
                    return 2;
                }
            },
            _ => {
                eprintln!("Uso: kelbo open [--port <porta>]");
                return 2;
            }
        }
    }
    let url = format!("http://127.0.0.1:{port}/");
    if !is_kelbo(port) {
        eprintln!("kelbo open: nessun Kelbo su {url} (avvialo con kelbo, o kelbo service install)");
        return 1;
    }
    if !kelbo_window::available() {
        eprintln!(
            "kelbo open: nessuno schermo (o finestra non inclusa in questa build); l'interfaccia è su {url}"
        );
        return 1;
    }
    if kelbo_window::run(&url, || {}) {
        0
    } else {
        eprintln!("kelbo open: finestra non disponibile; l'interfaccia è su {url}");
        1
    }
}

// Rilanciato dal riavvio (`KELBO_RESTART_OF`): la porta si libera appena il Kelbo di prima esce
fn bind(port: u16) -> std::io::Result<std::net::TcpListener> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut tries = if env::var("RESTART_OF").is_some() {
        120
    } else {
        0
    };
    loop {
        match std::net::TcpListener::bind(addr) {
            Err(_) if tries > 0 => {
                tries -= 1;
                std::thread::sleep(Duration::from_millis(250));
            }
            r => return r,
        }
    }
}

// Ctrl+C, e su Unix anche SIGTERM e SIGHUP (chiusura del terminale), come Kelbo 2
async fn signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("SIGTERM");
        let mut hup = signal(SignalKind::hangup()).expect("SIGHUP");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
            _ = hup.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

// Risponde come Kelbo? (un'API che c'è sia in Kelbo 2 sia in Kelbo 3)
fn is_kelbo(port: u16) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(2),
    ) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!(
        "GET /api/core/i18n/languages HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut text = String::new();
    let _ = s.take(64 * 1024).read_to_string(&mut text);
    text.starts_with("HTTP/1.1 200") && text.contains("\"languages\"")
}

#[cfg(feature = "window")]
use kelbo::window as kelbo_window;

#[cfg(not(feature = "window"))]
mod kelbo_window {
    pub fn available() -> bool {
        false
    }
    pub fn run(_url: &str, _on_close: impl FnOnce()) -> bool {
        false
    }
}
