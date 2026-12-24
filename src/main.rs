//! Kelbo 3: core in Rust. Per ora solo l'eseguibile e il server HTTP (M1.1); frontend, API e
//! estensioni arrivano con le milestone successive (ROADMAP.md).

mod env;

use std::net::{Ipv4Addr, SocketAddr};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--version" | "-V") => {
            println!("kelbo {VERSION}");
            return;
        }
        Some("--help" | "-h") => {
            println!(
                "kelbo {VERSION}\n\nUso: kelbo [--version]\n\nVariabili: KELBO_PORT (predefinita {}), KELBO_CONFIG, KELBO_HOME",
                env::DEFAULT_PORT
            );
            return;
        }
        Some(other) => {
            eprintln!("kelbo: opzione sconosciuta {other} (--help)");
            std::process::exit(2);
        }
        None => {}
    }

    let settings = env::Settings::from_env();
    // solo localhost, come Kelbo 2: la dashboard non è raggiungibile da altri computer
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, settings.port));
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("kelbo: porta {} non disponibile: {e}", settings.port);
            std::process::exit(1);
        }
    };
    let app = axum::Router::new();
    println!("Kelbo {VERSION} su http://localhost:{}", settings.port);
    if let Some(c) = &settings.config {
        println!("configurazione: {}", c.display());
    }
    if let Some(h) = &settings.home {
        println!("cartella di Kelbo: {}", h.display());
    }
    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    if let Err(e) = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
    {
        eprintln!("kelbo: {e}");
        std::process::exit(1);
    }
}
