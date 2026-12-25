//! Impostazioni da ambiente, come Kelbo 2 (`lib/env.js`): variabili `KELBO_*`, con le `DEVDOCK_*`
//! di prima della 2.13 ancora valide (`KELBO_*` ha la precedenza).

use std::path::PathBuf;

pub const DEFAULT_PORT: u16 = 3500;

/// `KELBO_<name>=1` (o `DEVDOCK_<name>=1`).
pub fn flag(name: &str) -> bool {
    var_from(name, |k| std::env::var(k).ok()).is_some_and(|v| v == "1")
}

/// `KELBO_<name>` (o `DEVDOCK_<name>`), se c'è e non è vuota.
pub fn var(name: &str) -> Option<String> {
    var_from(name, |k| std::env::var(k).ok()).filter(|v| !v.is_empty())
}

/// Valore di `KELBO_<name>`, o di `DEVDOCK_<name>` se manca.
fn var_from(name: &str, get: impl Fn(&str) -> Option<String>) -> Option<String> {
    get(&format!("KELBO_{name}")).or_else(|| get(&format!("DEVDOCK_{name}")))
}

/// Cartella di Kelbo 3 nella home dell'utente: sua, separata da ~/.kelbo di Kelbo 2
pub const HOME_NAME: &str = ".kelbo3";
/// Cosa di ~/.kelbo non si porta in ~/.kelbo3: le estensioni installate (sono quelle del catalogo di
/// Kelbo 2: Kelbo 3 installa le sue dal proprio), il loro lock file e i backup, l'installazione
/// di Kelbo 3 delle versioni precedenti (`app`, che resta dov'è e si aggiorna lì), i log e i file
/// di `node-host` (ogni versione scrive i suoi)
const NOT_ADOPTED: [&str; 6] = [
    "extensions",
    "extensions.lock.json",
    "backups",
    "app",
    "logs",
    "node-host",
];

/// Segno, in ~/.kelbo3, che la copia da ~/.kelbo è già stata fatta (con la cartella d'origine)
const ADOPTED_MARK: &str = ".from-kelbo2";

/// Primo avvio di Kelbo 3 con la sua cartella (~/.kelbo3): se lì non c'è ancora `config.json` (né il
/// segno di una copia già fatta), si parte da una copia di ~/.kelbo (o ~/.devdock), quella di
/// Kelbo 2 e delle versioni di Kelbo 3 fino alla 3.0.0-alpha.5: configurazione, vault, dati delle
/// estensioni, token MCP. Non si copiano le estensioni installate, il loro lock file e i backup
/// (`NOT_ADOPTED`). Una copia, mai uno spostamento: ~/.kelbo resta com'era. Prima in una cartella
/// temporanea, verificata, poi in ~/.kelbo3 voce per voce senza toccare quelle che ci sono già
/// (l'installazione mette `app` prima del primo avvio), `config.json` per ultimo; a un errore
/// resta quello che è già passato e il resto si riprova all'avvio dopo. Con `KELBO_HOME` (o
/// `DEVDOCK_HOME`) niente.
pub fn adopt_kelbo2_home(settings: &Settings) {
    if settings.home.is_some() {
        return;
    }
    let Some(user) =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
    else {
        return;
    };
    let next = user.join(HOME_NAME);
    if next.join("config.json").exists() || next.join(ADOPTED_MARK).exists() {
        return;
    }
    let Some(old) = [".kelbo", ".devdock"]
        .iter()
        .map(|d| user.join(d))
        .find(|d| d.is_dir())
    else {
        return;
    };
    let tmp = PathBuf::from(format!("{}.tmp-{}", next.display(), std::process::id()));
    let r = (|| -> Result<(), String> {
        let err = |e: std::io::Error| e.to_string();
        std::fs::create_dir_all(&tmp).map_err(err)?;
        for entry in std::fs::read_dir(&old).map_err(err)? {
            let entry = entry.map_err(err)?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // file temporanei di un Kelbo al lavoro (scritture, staging)
            if NOT_ADOPTED.contains(&name.as_ref())
                || name == ADOPTED_MARK
                || name.starts_with(".staging")
                || name.starts_with(".kelbo-write-")
                || name.contains(".tmp-")
            {
                continue;
            }
            let (src, dst) = (entry.path(), tmp.join(entry.file_name()));
            let ft = entry.file_type().map_err(err)?;
            if ft.is_symlink() {
                copy_link(&src, &dst).map_err(err)?;
            } else if ft.is_dir() {
                copy_tree(&src, &dst).map_err(err)?;
                if inventory(&src).map_err(err)? != inventory(&dst).map_err(err)? {
                    return Err(format!("la copia di {} non corrisponde", src.display()));
                }
            } else {
                std::fs::copy(&src, &dst).map_err(err)?;
            }
        }
        std::fs::create_dir_all(&next).map_err(err)?;
        let mut names: Vec<_> = std::fs::read_dir(&tmp)
            .map_err(err)?
            .filter_map(|e| e.ok().map(|e| e.file_name()))
            .collect();
        // config.json per ultimo: finché non c'è, l'avvio dopo riprova
        names.sort_by_key(|n| n == "config.json");
        for n in names {
            if std::fs::symlink_metadata(next.join(&n)).is_err() {
                std::fs::rename(tmp.join(&n), next.join(&n)).map_err(err)?;
            }
        }
        std::fs::write(next.join(ADOPTED_MARK), format!("{}\n", old.display())).map_err(err)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    match r {
        Ok(()) => eprintln!(
            "[kelbo] cartella di Kelbo 2 copiata: {} → {} (senza le estensioni installate: quelle di Kelbo 3 si installano dal suo catalogo; {} resta com'era)",
            old.display(),
            next.display(),
            old.display()
        ),
        Err(e) => eprintln!(
            "[kelbo] cartella di Kelbo 2 non copiata ({}): {e}",
            old.display()
        ),
    }
}

/// Primo avvio di Kelbo 3 accanto a Kelbo 2: senza `KELBO_CONFIG` e senza `config.json` nella
/// cartella di Kelbo (dopo `adopt_kelbo2_home`, che porta quello di ~/.kelbo), si parte da una
/// copia di quello di Kelbo 2 (`~/kelbo`, la cartella dello
/// script di installazione, o `~/devdock`), così progetti, tunnel, connessioni e master password
/// ci sono già. Una copia, mai uno spostamento: Kelbo 2 resta com'era. → il file copiato
pub fn adopt_kelbo2_config(settings: &Settings) -> Option<PathBuf> {
    if settings.config.is_some() {
        return None;
    }
    let target = settings.config_path();
    if target.exists() {
        return None;
    }
    let user =
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)?;
    let from = ["kelbo", "devdock"]
        .iter()
        .map(|d| user.join(d).join("config.json"))
        .find(|p| {
            std::fs::read_to_string(p)
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .is_some_and(|v| v.is_object())
        })?;
    let tmp = target.with_extension("json.tmp");
    let r = std::fs::create_dir_all(target.parent()?)
        .and_then(|_| std::fs::copy(&from, &tmp))
        .and_then(|_| std::fs::rename(&tmp, &target));
    match r {
        Ok(()) => {
            eprintln!(
                "[kelbo] configurazione di Kelbo 2 copiata: {} → {} (Kelbo 2 continua a usare la sua)",
                from.display(),
                target.display()
            );
            Some(from)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            eprintln!(
                "[kelbo] configurazione di Kelbo 2 non copiata ({}): {e}",
                from.display()
            );
            None
        }
    }
}

/// Copia ricorsiva con i link simbolici com'erano
fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            copy_link(&src, &dst)?;
        } else if ft.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Un link simbolico com'era
fn copy_link(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    let target = std::fs::read_link(src)?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, dst)?;
    #[cfg(windows)]
    if src.is_dir() {
        std::os::windows::fs::symlink_dir(&target, dst)?;
    } else {
        std::os::windows::fs::symlink_file(&target, dst)?;
    }
    Ok(())
}

/// File e link con la loro dimensione (per verificare una copia)
fn inventory(
    dir: &std::path::Path,
) -> std::io::Result<std::collections::BTreeMap<PathBuf, String>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        for e in std::fs::read_dir(dir.join(&rel))? {
            let e = e?;
            let r = rel.join(e.file_name());
            let ft = e.file_type()?;
            if ft.is_symlink() {
                out.insert(
                    r.clone(),
                    format!("link:{}", std::fs::read_link(dir.join(&r))?.display()),
                );
            } else if ft.is_dir() {
                out.insert(r.clone(), "dir".into());
                stack.push(r);
            } else {
                out.insert(
                    r.clone(),
                    std::fs::metadata(dir.join(&r))?.len().to_string(),
                );
            }
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub port: u16,
    /// `KELBO_CONFIG`; senza, `config.json` nella cartella di Kelbo (`~/.kelbo3`)
    pub config: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// `KELBO_EXTENSIONS_DIR`: estensioni incluse
    pub extensions_dir: Option<PathBuf>,
}

impl Settings {
    /// Cartella di Kelbo 3: `KELBO_HOME`, altrimenti ~/.kelbo3 (sua: ~/.kelbo resta di Kelbo 2)
    pub fn home_dir(&self) -> PathBuf {
        if let Some(h) = &self.home {
            return h.clone();
        }
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(HOME_NAME)
    }

    /// `KELBO_CONFIG`, altrimenti `config.json` nella cartella di Kelbo (Kelbo 2 lo tiene nella sua
    /// cartella d'installazione: l'installazione di Kelbo 3 lo sposta, M5)
    pub fn config_path(&self) -> PathBuf {
        self.config
            .clone()
            .unwrap_or_else(|| self.home_dir().join("config.json"))
    }

    /// Estensioni incluse: `KELBO_EXTENSIONS_DIR`, altrimenti `extensions` accanto all'eseguibile
    pub fn builtin_dir(&self) -> PathBuf {
        self.extensions_dir.clone().unwrap_or_else(|| {
            // il percorso vero (su macOS current_exe può essere il link in ~/.local/bin)
            std::env::current_exe()
                .ok()
                .map(|e| e.canonicalize().unwrap_or(e))
                .and_then(|e| e.parent().map(|p| p.join("extensions")))
                .unwrap_or_else(|| PathBuf::from("extensions"))
        })
    }

    /// Cartelle delle estensioni: incluse, poi installate (`<home>/extensions`)
    pub fn extension_dirs(&self) -> Vec<(PathBuf, String)> {
        vec![
            (self.builtin_dir(), "builtin".into()),
            (self.home_dir().join("extensions"), "installed".into()),
        ]
    }

    pub fn from_env() -> Self {
        Self::from(|k| std::env::var(k).ok())
    }

    fn from(get: impl Fn(&str) -> Option<String> + Copy) -> Self {
        // come parseInt() di Kelbo 2: un valore non valido vale la porta predefinita
        let port = var_from("PORT", get)
            .and_then(|v| v.trim().parse::<u16>().ok())
            .filter(|p| *p > 0)
            .unwrap_or(DEFAULT_PORT);
        Settings {
            port,
            config: var_from("CONFIG", get).map(PathBuf::from),
            home: var_from("HOME", get).map(PathBuf::from),
            extensions_dir: var_from("EXTENSIONS_DIR", get)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn settings(vars: &[(&str, &str)]) -> Settings {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Settings::from(|k| map.get(k).cloned())
    }

    #[test]
    fn kelbo_prima_di_devdock() {
        let s = settings(&[
            ("KELBO_PORT", "3600"),
            ("DEVDOCK_PORT", "3700"),
            ("DEVDOCK_CONFIG", "/tmp/c.json"),
        ]);
        assert_eq!(s.port, 3600);
        assert_eq!(s.config, Some(PathBuf::from("/tmp/c.json")));
        assert_eq!(s.home, None);
    }

    #[test]
    fn porta_non_valida_predefinita() {
        assert_eq!(settings(&[]).port, DEFAULT_PORT);
        assert_eq!(settings(&[("KELBO_PORT", "abc")]).port, DEFAULT_PORT);
        assert_eq!(settings(&[("KELBO_PORT", "0")]).port, DEFAULT_PORT);
        assert_eq!(settings(&[("KELBO_PORT", "70000")]).port, DEFAULT_PORT);
    }
}
