//! Kelbo 3: core in Rust. Un solo eseguibile: server HTTP con il frontend incorporato e, se c'è
//! uno schermo, una finestra propria (`--headless` per il solo server, es. come servizio).

use kelbo::{VERSION, app, env};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

const HELP: &str = "Uso: kelbo [--headless] [--version]
       kelbo ext list | install <url|codice> | update <codice> | remove <codice> | check
       kelbo mcp

  --headless   solo il server: l'interfaccia si apre nel browser su http://localhost:<porta>
  ext          estensioni installate (kelbo ext per i dettagli)
  mcp          ponte stdio verso il server MCP di Kelbo (per Claude Desktop e simili)

Variabili: KELBO_PORT (predefinita 3500), KELBO_CONFIG, KELBO_HOME, KELBO_HEADLESS=1";

fn main() {
    let mut headless = env::flag("HEADLESS");
    // `kelbo mcp`: ponte stdio verso il server MCP (Claude Desktop e simili)
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        std::process::exit(kelbo::mcp::bridge());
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
            other => {
                eprintln!("kelbo: opzione sconosciuta {other} (--help)");
                std::process::exit(2);
            }
        }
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
    let listener =
        match std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, settings.port))) {
            Ok(l) => l,
            Err(e) => {
                // un altro Kelbo (2 o 3) è già su questa porta: la finestra si apre su quello
                if is_kelbo(settings.port) {
                    if headless {
                        eprintln!("kelbo: Kelbo è già attivo su {url}");
                        std::process::exit(1);
                    }
                    println!("Kelbo è già attivo su {url}: apro la finestra");
                    return kelbo_window::run(&url, || {});
                }
                eprintln!("kelbo: porta {} non disponibile: {e}", settings.port);
                std::process::exit(1);
            }
        };
    listener
        .set_nonblocking(true)
        .expect("socket non bloccante");

    // ~/.devdock → ~/.kelbo prima di leggere la cartella (come Kelbo 2 all'avvio)
    env::migrate_home(&settings);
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
                }
                // come Kelbo 2: ogni shutdown() delle estensioni (tunnel, processi) prima di uscire
                let _ = tokio::task::spawn_blocking(move || st.shutdown()).await;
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
    // la finestra gira sul thread principale (obbligatorio su macOS); chiusa la finestra, Kelbo esce
    kelbo_window::run(&url, move || {
        let _ = stop_tx.send(());
        let _ = server.join();
    });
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
    pub fn run(_url: &str, _on_close: impl FnOnce()) {}
}
