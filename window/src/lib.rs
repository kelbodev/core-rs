//! Finestra propria di Kelbo: il frontend nel motore web del sistema (WebKit su macOS, WebView2 su
//! Windows, WebKitGTK su Linux) tramite wry/tao, senza aprire un browser. La pagina è la stessa
//! servita su `http://127.0.0.1:<porta>/`: link esterni e download vanno al sistema.

use std::path::{Path, PathBuf};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder};
use tao::window::{Icon, WindowBuilder};
use wry::{NewWindowResponse, WebViewBuilder};

/// C'è uno schermo su cui aprire la finestra? (su Linux e BSD serve X11 o Wayland)
pub fn available() -> bool {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        return true;
    }
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

/// Un URL di Kelbo: http, 127.0.0.1 o localhost, con la porta (la finestra non apre altro)
pub fn local_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let host_port = rest.split('/').next().unwrap_or("");
    let Some((host, port)) = host_port.rsplit_once(':') else {
        return false;
    };
    matches!(host, "127.0.0.1" | "localhost") && port.parse::<u16>().is_ok_and(|p| p > 0)
}

/// Apre la finestra su `url` e non torna: alla chiusura chiama `on_close` ed esce.
pub fn run(url: &str, on_close: impl FnOnce() + 'static) {
    let event_loop = EventLoop::new();
    open(event_loop, url, on_close);
}

/// Come `run`, ma la finestra si chiude anche alla fine dello stdin (il processo `kelbo` che
/// l'ha avviata è uscito): per `kelbo-window`
pub fn run_until_stdin_closes(url: &str) {
    let event_loop = EventLoopBuilder::<()>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = proxy.send_event(());
    });
    open(event_loop, url, || {});
}

fn open(event_loop: EventLoop<()>, url: &str, on_close: impl FnOnce() + 'static) {
    let window = WindowBuilder::new()
        .with_title("Kelbo")
        .with_inner_size(LogicalSize::new(1400.0, 900.0))
        .with_min_inner_size(LogicalSize::new(640.0, 400.0))
        .with_window_icon(icon())
        .build(&event_loop)
        .expect("finestra");

    let origin = url.trim_end_matches('/').to_string();
    let own = move |u: &str| {
        u == origin
            || u.starts_with(&format!("{origin}/"))
            || u.starts_with("about:")
            || u.starts_with("blob:")
            || u.starts_with("data:")
    };
    let own_nav = own.clone();
    let builder = WebViewBuilder::new()
        .with_url(url)
        .with_devtools(cfg!(debug_assertions))
        // un link fuori da Kelbo nella finestra principale si apre nel browser del sistema
        .with_navigation_handler(move |u| {
            if own_nav(&u) {
                return true;
            }
            open_external(&u);
            false
        })
        // target="_blank" e window.open: nel browser del sistema
        .with_new_window_req_handler(move |u, _| {
            if !own(&u) {
                open_external(&u);
            }
            NewWindowResponse::Deny
        })
        // export della configurazione e gli altri download: nella cartella Download
        .with_download_started_handler(|u, dest| {
            let name = dest
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| name_from_url(&u));
            *dest = free_path(&downloads_dir(), &name);
            true
        });

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let webview = builder.build(&window);
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("contenitore GTK"))
    };
    let webview = match webview {
        Ok(w) => w,
        Err(e) => {
            eprintln!("kelbo: finestra non disponibile ({e}); l'interfaccia è su {url}");
            on_close();
            std::process::exit(1);
        }
    };

    let mut on_close = Some(on_close);
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let _keep = &webview;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(f) = on_close.take() {
                    f();
                }
                *flow = ControlFlow::Exit;
            }
            // kelbo è uscito: la finestra non ha più niente da mostrare
            Event::UserEvent(()) => *flow = ControlFlow::Exit,
            _ => {}
        }
    });
}

// Icona della finestra (quella della PWA)
fn icon() -> Option<Icon> {
    let bytes: &[u8] = include_bytes!("../../public/icons/icon-192.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()]
            .chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return None,
    };
    Icon::from_rgba(rgba, info.width, info.height).ok()
}

// Solo http, https e mailto, passati come argomento (mai attraverso una shell)
fn open_external(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:")) {
        return;
    }
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = r {
        eprintln!("kelbo: impossibile aprire {url}: {e}");
    }
}

fn downloads_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("XDG_DOWNLOAD_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = home.join("Downloads");
    if dir.is_dir() { dir } else { home }
}

// Ultimo pezzo dell'URL, senza caratteri che non vanno in un nome di file
fn name_from_url(url: &str) -> String {
    let last = url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('/')
        .next()
        .unwrap_or("");
    let clean: String = last
        .chars()
        .filter(|c| {
            !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()
        })
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "kelbo-download".into()
    } else {
        clean
    }
}

// nome (1).ext, nome (2).ext… se il file c'è già
fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("nome libero")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomi_dei_download() {
        assert_eq!(
            name_from_url("http://127.0.0.1:3500/api/core/config/export?name=all"),
            "export"
        );
        assert_eq!(
            name_from_url("blob:http://127.0.0.1:3500/"),
            "kelbo-download"
        );
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.json"), "").unwrap();
        std::fs::write(dir.path().join("a (1).json"), "").unwrap();
        assert_eq!(
            free_path(dir.path(), "a.json"),
            dir.path().join("a (2).json")
        );
        assert_eq!(free_path(dir.path(), "b"), dir.path().join("b"));
    }

    #[test]
    fn solo_url_di_kelbo() {
        assert!(local_url("http://127.0.0.1:3500/"));
        assert!(local_url("http://localhost:3600"));
        for u in [
            "https://127.0.0.1:3500/",
            "http://example.com:3500/",
            "http://127.0.0.1/",
            "http://127.0.0.1:0/",
            "file:///etc/passwd",
            "http://127.0.0.1.evil:3500/",
        ] {
            assert!(!local_url(u), "{u}");
        }
    }
}
