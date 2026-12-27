//! La finestra di Kelbo (crate `kelbo-window`, wry/tao). Su macOS e Windows gira nello stesso
//! processo; su Linux è l'eseguibile `kelbo-window` accanto a `kelbo`, avviato come processo a
//! parte: `kelbo` non è collegato a WebKitGTK e senza parte lo stesso, come server.

/// C'è uno schermo su cui aprire la finestra? (su Linux e BSD serve X11 o Wayland)
pub fn available() -> bool {
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        return true;
    }
    ["DISPLAY", "WAYLAND_DISPLAY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}

/// Apre la finestra su `url`; alla chiusura chiama `on_close`. Su macOS e Windows non torna
/// (Kelbo esce con la finestra); su Linux torna quando `kelbo-window` è uscito: `true` se l'ha
/// chiusa l'utente, `false` se la finestra non si è potuta aprire (e `on_close` non è chiamata)
#[cfg(any(windows, target_os = "macos"))]
pub fn run(url: &str, on_close: impl FnOnce() + 'static) -> bool {
    kelbo_window::run(url, Some(state_file()), on_close);
    true
}

/// Il file in cui la finestra ricorda posizione e dimensione, nella cartella di Kelbo
fn state_file() -> std::path::PathBuf {
    crate::env::Settings::from_env()
        .home_dir()
        .join("window-state")
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn run(url: &str, on_close: impl FnOnce() + 'static) -> bool {
    use std::process::{Command, Stdio};
    let Some(exe) = helper() else {
        eprintln!("kelbo: kelbo-window non trovato accanto a kelbo");
        return false;
    };
    // stdin: il tubo resta aperto finché questo processo vive; quando kelbo esce (anche ucciso)
    // si chiude e kelbo-window chiude la finestra
    let child = Command::new(&exe)
        .arg(url)
        .arg(state_file())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("kelbo: {}: {e}", exe.display());
            return false;
        }
    };
    let stdin = child.stdin.take();
    let status = child.wait();
    drop(stdin);
    match status {
        Ok(s) if s.success() => {
            on_close();
            true
        }
        // 127: kelbo-window non si carica (di solito manca libwebkit2gtk-4.1)
        Ok(s) => {
            if s.code() == Some(127) {
                eprintln!(
                    "kelbo: per la finestra serve WebKitGTK (Debian/Ubuntu: sudo apt install libwebkit2gtk-4.1-0)"
                );
            }
            false
        }
        Err(e) => {
            eprintln!("kelbo: kelbo-window: {e}");
            false
        }
    }
}

// kelbo-window accanto all'eseguibile vero (non al link in ~/.local/bin)
#[cfg(not(any(windows, target_os = "macos")))]
fn helper() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let p = exe.parent()?.join("kelbo-window");
    p.is_file().then_some(p)
}
