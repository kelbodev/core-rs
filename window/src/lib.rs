//! Finestra propria di Kelbo: il frontend nel motore web del sistema (WebKit su macOS, WebView2 su
//! Windows, WebKitGTK su Linux) tramite wry/tao, senza aprire un browser. La pagina è la stessa
//! servita su `http://127.0.0.1:<porta>/`: link esterni e download vanno al sistema.

#[cfg(target_os = "macos")]
mod dialogs_macos;

use std::path::{Path, PathBuf};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder};
use tao::window::{Icon, Window, WindowBuilder};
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

/// Posizione e dimensione della finestra (in pixel dello schermo), e se era ingrandita: salvate in
/// un file alla chiusura, rimesse all'apertura dopo
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl Geometry {
    /// Il file è testo, una chiave per riga (`x=10`); un file rotto o di valori assurdi non vale
    pub fn parse(text: &str) -> Option<Geometry> {
        let mut g = Geometry {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            maximized: false,
        };
        let (mut x, mut y, mut w, mut h) = (false, false, false, false);
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "x" => (g.x, x) = (v.parse().ok()?, true),
                "y" => (g.y, y) = (v.parse().ok()?, true),
                "width" => (g.width, w) = (v.parse().ok()?, true),
                "height" => (g.height, h) = (v.parse().ok()?, true),
                "maximized" => g.maximized = v == "true",
                _ => {}
            }
        }
        let sane = |n: u32| (200..=20_000).contains(&n);
        (x && y
            && w
            && h
            && sane(g.width)
            && sane(g.height)
            && g.x.abs() < 100_000
            && g.y.abs() < 100_000)
            .then_some(g)
    }

    pub fn format(&self) -> String {
        format!(
            "x={}\ny={}\nwidth={}\nheight={}\nmaximized={}\n",
            self.x, self.y, self.width, self.height, self.maximized
        )
    }

    /// L'angolo in alto a sinistra (con un margine per la barra del titolo) è su uno degli schermi
    /// collegati, dati come (x, y, larghezza, altezza)? Se no (uno schermo staccato) la posizione
    /// non si rimette e il sistema sceglie
    pub fn visible_on(&self, monitors: &[(i32, i32, u32, u32)]) -> bool {
        let (px, py) = (self.x.saturating_add(40), self.y.saturating_add(20));
        monitors.iter().any(|&(mx, my, mw, mh)| {
            px >= mx
                && py >= my
                && (px as i64) < mx as i64 + mw as i64
                && (py as i64) < my as i64 + mh as i64
        })
    }
}

fn load(state: Option<&Path>) -> Option<Geometry> {
    Geometry::parse(&std::fs::read_to_string(state?).ok()?)
}

// Scrittura su un file temporaneo e rinomina: mai un file a metà
fn save(state: Option<&Path>, g: &Geometry) {
    let Some(path) = state else { return };
    let tmp = path.with_extension("tmp");
    let r = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&tmp, g.format()))
        .and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = r {
        let _ = std::fs::remove_file(&tmp);
        eprintln!(
            "kelbo: posizione della finestra non salvata ({}): {e}",
            path.display()
        );
    }
}

// La geometria di adesso; da ingrandita si tiene quella di prima (per quando torna normale)
fn current(window: &Window, normal: Option<Geometry>) -> Option<Geometry> {
    let maximized = window.is_maximized();
    if maximized {
        return normal.map(|g| Geometry {
            maximized: true,
            ..g
        });
    }
    let pos = window.outer_position().ok()?;
    let size = window.inner_size();
    Some(Geometry {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        maximized: false,
    })
}

/// Apre la finestra su `url` e non torna: alla chiusura chiama `on_close` ed esce. `state`: il
/// file in cui la finestra ricorda posizione e dimensione (nessuno: sempre quelle di base).
pub fn run(url: &str, state: Option<PathBuf>, on_close: impl FnOnce() + 'static) {
    let event_loop = EventLoop::new();
    open(event_loop, url, state, on_close);
}

/// Come `run`, ma la finestra si chiude anche alla fine dello stdin (il processo `kelbo` che
/// l'ha avviata è uscito): per `kelbo-window`
pub fn run_until_stdin_closes(url: &str, state: Option<PathBuf>) {
    let event_loop = EventLoopBuilder::<()>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = proxy.send_event(());
    });
    open(event_loop, url, state, || {});
}

fn open(
    event_loop: EventLoop<()>,
    url: &str,
    state: Option<PathBuf>,
    on_close: impl FnOnce() + 'static,
) {
    let saved = load(state.as_deref());
    let monitors: Vec<(i32, i32, u32, u32)> = event_loop
        .available_monitors()
        .map(|m| {
            let (p, s) = (m.position(), m.size());
            (p.x, p.y, s.width, s.height)
        })
        .collect();
    let mut builder = WindowBuilder::new()
        .with_title("Kelbo")
        .with_inner_size(LogicalSize::new(1400.0, 900.0))
        .with_min_inner_size(LogicalSize::new(640.0, 400.0))
        .with_window_icon(icon());
    if let Some(g) = saved {
        builder = builder
            .with_inner_size(PhysicalSize::new(g.width, g.height))
            .with_maximized(g.maximized);
        if g.visible_on(&monitors) {
            builder = builder.with_position(PhysicalPosition::new(g.x, g.y));
        }
    }
    let window = builder.build(&event_loop).expect("finestra");
    // l'ultima geometria non ingrandita (quella da salvare insieme a "ingrandita")
    let mut normal = saved
        .filter(|g| g.maximized)
        .or_else(|| current(&window, None));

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

    // testi dei pulsanti di alert/confirm/prompt dalla pagina (solo macOS li usa)
    let builder = builder.with_ipc_handler(|req| dialog_labels(req.body()));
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
    #[cfg(target_os = "macos")]
    {
        use wry::WebViewExtMacOS;
        dialogs_macos::install(&webview.webview());
    }

    let mut on_close = Some(on_close);
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        let _keep = &webview;
        match event {
            Event::WindowEvent {
                event: WindowEvent::Moved(_) | WindowEvent::Resized(_),
                ..
            } => {
                if !window.is_maximized() {
                    normal = current(&window, None).or(normal);
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(g) = current(&window, normal) {
                    save(state.as_deref(), &g);
                }
                if let Some(f) = on_close.take() {
                    f();
                }
                *flow = ControlFlow::Exit;
            }
            // kelbo è uscito: la finestra non ha più niente da mostrare
            Event::UserEvent(()) => {
                if let Some(g) = current(&window, normal) {
                    save(state.as_deref(), &g);
                }
                *flow = ControlFlow::Exit
            }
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

// "kelbo-dialog" e poi, una per riga, i testi di conferma, annulla e chiudi
fn parse_labels(body: &str) -> Option<[String; 3]> {
    let mut lines = body.strip_prefix("kelbo-dialog\n")?.split('\n');
    let mut next = || {
        lines
            .next()
            .map(|l| l.chars().take(40).collect::<String>())
            .filter(|l| !l.trim().is_empty())
    };
    Some([next()?, next()?, next()?])
}

fn dialog_labels(body: &str) {
    let Some(_labels) = parse_labels(body) else {
        return;
    };
    #[cfg(target_os = "macos")]
    if let Ok(mut l) = dialogs_macos::LABELS.lock() {
        *l = Some(_labels);
    }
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
    #[test]
    fn testi_dei_dialoghi() {
        assert_eq!(
            super::parse_labels("kelbo-dialog\nConferma\nAnnulla\nChiudi"),
            Some(["Conferma".into(), "Annulla".into(), "Chiudi".into()])
        );
        assert_eq!(super::parse_labels("altro\na\nb\nc"), None);
        assert_eq!(super::parse_labels("kelbo-dialog\na\n\nc"), None);
    }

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
    fn geometria_salvata() {
        let g = Geometry {
            x: -1200,
            y: 30,
            width: 1280,
            height: 800,
            maximized: true,
        };
        assert_eq!(Geometry::parse(&g.format()), Some(g));
        // file rotti o assurdi: niente
        for t in [
            "",
            "x=1\ny=2\nwidth=800",
            "x=a\ny=2\nwidth=800\nheight=600",
            "x=1\ny=2\nwidth=10\nheight=600",
        ] {
            assert_eq!(Geometry::parse(t), None, "{t:?}");
        }
        // uno schermo a sinistra del principale
        let monitors = [(0, 0, 1920, 1080), (-1280, 0, 1280, 1024)];
        assert!(g.visible_on(&monitors));
        assert!(!g.visible_on(&monitors[..1]));
        let far = Geometry { x: 5000, ..g };
        assert!(!far.visible_on(&monitors));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sub").join("window-state");
        save(Some(&file), &g);
        assert_eq!(load(Some(&file)), Some(g));
        assert_eq!(load(None), None);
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
