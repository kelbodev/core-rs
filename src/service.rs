//! `kelbo service install|uninstall|status|print`: Kelbo avviato all'accesso dell'utente, senza
//! PM2 e senza permessi di amministratore. Linux: unità systemd dell'utente; macOS: LaunchAgent;
//! Windows: voce `Run` dell'utente. Il servizio avvia `kelbo --service` (solo il server); systemd e
//! launchd lo fanno ripartire quando esce, ed è così che il riavvio dall'interfaccia e
//! l'aggiornamento lo riavviano. Testi della riga di comando in italiano, come in Kelbo 2.

use std::path::{Path, PathBuf};
use std::process::Command;

const HELP: &str = "Uso: kelbo service <comando>

  install     avvia Kelbo all'accesso (e adesso), come servizio dell'utente
  uninstall   toglie il servizio
  status      dice se il servizio è installato e attivo
  print       mostra il file del servizio senza installarlo

Il servizio usa questo eseguibile e le variabili KELBO_PORT, KELBO_CONFIG, KELBO_HOME,
KELBO_NODE e KELBO_EXTENSIONS_DIR di adesso, se ci sono; su Linux e macOS anche PATH, SHELL
e LANG del terminale (dopo aver cambiato il PATH, reinstalla il servizio).";

const LABEL: &str = "dev.kelbo";
const CARRIED: &[&str] = &["PORT", "CONFIG", "HOME", "NODE", "EXTENSIONS_DIR"];
const SYSTEM: &[&str] = &["PATH", "SHELL", "LANG"];

/// Le variabili di adesso che il servizio deve avere (con il nome `KELBO_*`)
fn carried() -> Result<Vec<(String, String)>, String> {
    let mut out = vec![];
    for n in CARRIED {
        if let Some(v) = crate::env::var(n) {
            if v.chars().any(char::is_control) {
                return Err(format!("KELBO_{n} contiene caratteri non ammessi"));
            }
            out.push((format!("KELBO_{n}"), v));
        }
    }
    // systemd e launchd partono con un PATH minimo (niente Homebrew, nvm, ~/.local/bin) e senza la
    // shell dell'utente (fish, zsh…): quelli del terminale da cui si installa il servizio
    if !cfg!(windows) {
        for n in SYSTEM {
            if let Some(v) = std::env::var(n).ok().filter(|v| !v.is_empty()) {
                if v.chars().any(char::is_control) {
                    return Err(format!("{n} contiene caratteri non ammessi"));
                }
                out.push((n.to_string(), v));
            }
        }
    }
    Ok(out)
}

fn exe() -> Result<PathBuf, String> {
    let p = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| format!("eseguibile non trovato: {e}"))?;
    if p.to_string_lossy().chars().any(char::is_control) {
        return Err("il percorso dell'eseguibile contiene caratteri non ammessi".into());
    }
    Ok(p)
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .ok_or_else(|| "cartella dell'utente sconosciuta".to_string())
}

/// Un argomento di ExecStart/Environment di systemd: tra virgolette, con `\`, `"` e `%` protetti
fn systemd_quote(s: &str) -> String {
    let escaped = s
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{escaped}\"")
}

pub fn systemd_unit(exe: &Path, env: &[(String, String)]) -> String {
    let mut s = String::from(
        "# Creato da `kelbo service install`\n[Unit]\nDescription=Kelbo\nAfter=default.target\n\n[Service]\n",
    );
    s.push_str(&format!(
        "ExecStart={} --service\n",
        systemd_quote(&exe.to_string_lossy())
    ));
    for (k, v) in env {
        s.push_str(&format!(
            "Environment={}\n",
            systemd_quote(&format!("{k}={v}"))
        ));
    }
    s.push_str("Restart=always\nRestartSec=2\n\n[Install]\nWantedBy=default.target\n");
    s
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn launchd_plist(exe: &Path, env: &[(String, String)], log: &Path) -> String {
    let mut vars = String::new();
    for (k, v) in env {
        vars.push_str(&format!(
            "    <key>{}</key><string>{}</string>\n",
            xml(k),
            xml(v)
        ));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Creato da `kelbo service install` -->
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{}</string><string>--service</string></array>
  <key>EnvironmentVariables</key>
  <dict>
{vars}  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ThrottleInterval</key><integer>2</integer>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
</dict>
</plist>
"#,
        xml(&exe.to_string_lossy()),
        xml(&log.to_string_lossy()),
        xml(&log.to_string_lossy())
    )
}

/// Comando della voce Run di Windows
pub fn windows_command(exe: &Path) -> String {
    format!("\"{}\" --service", exe.to_string_lossy())
}

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!("{cmd} {}: {}", args.join(" "), text.trim()))
    }
}

fn port_free() -> bool {
    let port = crate::env::Settings::from_env().port;
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok()
}

enum Os {
    Linux(PathBuf),
    Mac(PathBuf),
    Windows,
}

fn os() -> Result<Os, String> {
    if cfg!(windows) {
        return Ok(Os::Windows);
    }
    if cfg!(target_os = "macos") {
        return Ok(Os::Mac(
            home()?
                .join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist")),
        ));
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map_or_else(|| home().map(|h| h.join(".config")), Ok)?;
    Ok(Os::Linux(config.join("systemd/user/kelbo.service")))
}

fn uid() -> Result<String, String> {
    let id = run("id", &["-u"])?.trim().to_string();
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("id -u: {id}"));
    }
    Ok(id)
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn content(os: &Os) -> Result<String, String> {
    let (exe, env) = (exe()?, carried()?);
    Ok(match os {
        Os::Linux(_) => systemd_unit(&exe, &env),
        Os::Mac(_) => launchd_plist(
            &exe,
            &env,
            &crate::env::Settings::from_env()
                .home_dir()
                .join("logs/service.log"),
        ),
        Os::Windows => windows_command(&exe),
    })
}

fn install() -> Result<(), String> {
    let os = os()?;
    let text = content(&os)?;
    let free = port_free();
    match &os {
        Os::Linux(file) => {
            write(file, &text)?;
            run("systemctl", &["--user", "daemon-reload"])?;
            if free {
                run("systemctl", &["--user", "enable", "--now", "kelbo.service"])?;
            } else {
                run("systemctl", &["--user", "enable", "kelbo.service"])?;
            }
            println!("Servizio installato: {}", file.display());
        }
        Os::Mac(file) => {
            let log = crate::env::Settings::from_env().home_dir().join("logs");
            std::fs::create_dir_all(&log).map_err(|e| e.to_string())?;
            write(file, &text)?;
            let domain = format!("gui/{}", uid()?);
            let _ = run("launchctl", &["bootout", &format!("{domain}/{LABEL}")]);
            if free {
                run(
                    "launchctl",
                    &["bootstrap", &domain, &file.to_string_lossy()],
                )?;
            }
            println!("Servizio installato: {}", file.display());
        }
        Os::Windows => {
            if crate::env::var("PORT").is_some() || crate::env::var("CONFIG").is_some() {
                println!(
                    "Nota: KELBO_PORT e KELBO_CONFIG valgono all'accesso solo se sono variabili d'ambiente dell'utente"
                );
            }
            run(
                "reg",
                &[
                    "add", RUN_KEY, "/v", "Kelbo", "/t", "REG_SZ", "/d", &text, "/f",
                ],
            )?;
            if free {
                start_detached()?;
            }
            println!("Kelbo si avvia all'accesso ({RUN_KEY}\\Kelbo)");
        }
    }
    if free {
        println!("Kelbo è attivo: apri la finestra con `kelbo`");
    } else {
        println!(
            "Kelbo è già attivo sulla porta: il servizio parte al prossimo accesso (o fermalo e reinstalla il servizio)"
        );
    }
    Ok(())
}

#[cfg(windows)]
fn start_detached() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    Command::new(exe()?)
        .arg("--service")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
        .creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn start_detached() -> Result<(), String> {
    Ok(())
}

fn write(file: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(file, text).map_err(|e| format!("{}: {e}", file.display()))
}

fn uninstall() -> Result<(), String> {
    match os()? {
        Os::Linux(file) => {
            let _ = run(
                "systemctl",
                &["--user", "disable", "--now", "kelbo.service"],
            );
            if file.exists() {
                std::fs::remove_file(&file).map_err(|e| e.to_string())?;
            }
            let _ = run("systemctl", &["--user", "daemon-reload"]);
        }
        Os::Mac(file) => {
            let _ = run(
                "launchctl",
                &["bootout", &format!("gui/{}/{LABEL}", uid()?)],
            );
            if file.exists() {
                std::fs::remove_file(&file).map_err(|e| e.to_string())?;
            }
        }
        Os::Windows => {
            let _ = run("reg", &["delete", RUN_KEY, "/v", "Kelbo", "/f"]);
            println!("Il Kelbo già avviato resta attivo fino alla chiusura della sessione");
        }
    }
    println!("Servizio tolto");
    Ok(())
}

fn status() -> Result<bool, String> {
    let (installed, active) = match os()? {
        Os::Linux(file) => (
            file.is_file(),
            run("systemctl", &["--user", "is-active", "kelbo.service"]).is_ok(),
        ),
        Os::Mac(file) => (
            file.is_file(),
            run("launchctl", &["print", &format!("gui/{}/{LABEL}", uid()?)]).is_ok(),
        ),
        Os::Windows => (
            run("reg", &["query", RUN_KEY, "/v", "Kelbo"]).is_ok(),
            !port_free(),
        ),
    };
    println!(
        "Servizio: {}{}",
        if installed {
            "installato"
        } else {
            "non installato"
        },
        if installed {
            if active { ", attivo" } else { ", fermo" }
        } else {
            ""
        }
    );
    Ok(installed)
}

/// `kelbo service …` → codice di uscita
pub fn main(args: &[String]) -> i32 {
    let r = match args.first().map(String::as_str) {
        Some("install") => install(),
        Some("uninstall") => uninstall(),
        Some("status") => status().map(|_| ()),
        Some("print") => os().and_then(|o| content(&o)).map(|t| println!("{t}")),
        Some("--help" | "-h") | None => {
            println!("{HELP}");
            return if args.is_empty() { 2 } else { 0 };
        }
        Some(other) => Err(format!(
            "comando sconosciuto: {other} (kelbo service --help)"
        )),
    };
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("kelbo service: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unita_systemd() {
        let env = vec![("KELBO_PORT".to_string(), "3600".to_string())];
        let u = systemd_unit(Path::new("/home/a b/kelbo"), &env);
        assert!(u.contains("ExecStart=\"/home/a b/kelbo\" --service\n"));
        assert!(u.contains("Environment=\"KELBO_PORT=3600\"\n"));
        assert_eq!(systemd_quote("a\"b%c$d\\"), "\"a\\\"b%%c$$d\\\\\"");
    }

    #[test]
    fn plist() {
        let p = launchd_plist(
            Path::new("/Users/x/<k>/kelbo"),
            &[("KELBO_CONFIG".into(), "/a&b.json".into())],
            Path::new("/Users/x/.kelbo3/logs/service.log"),
        );
        assert!(p.contains("<string>/Users/x/&lt;k&gt;/kelbo</string><string>--service</string>"));
        assert!(p.contains("<key>KELBO_CONFIG</key><string>/a&amp;b.json</string>"));
    }
}
