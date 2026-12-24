//! Impostazioni da ambiente, come Kelbo 2 (`lib/env.js`): variabili `KELBO_*`, con le `DEVDOCK_*`
//! di prima della 2.13 ancora valide (`KELBO_*` ha la precedenza).

use std::path::PathBuf;

pub const DEFAULT_PORT: u16 = 3500;

/// `KELBO_<name>=1` (o `DEVDOCK_<name>=1`).
pub fn flag(name: &str) -> bool {
    var_from(name, |k| std::env::var(k).ok()).is_some_and(|v| v == "1")
}

/// Valore di `KELBO_<name>`, o di `DEVDOCK_<name>` se manca.
fn var_from(name: &str, get: impl Fn(&str) -> Option<String>) -> Option<String> {
    get(&format!("KELBO_{name}")).or_else(|| get(&format!("DEVDOCK_{name}")))
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub port: u16,
    /// `KELBO_CONFIG`; senza, `config.json` nella cartella di Kelbo (decisa in M2 con `~/.kelbo`)
    pub config: Option<PathBuf>,
    pub home: Option<PathBuf>,
    /// `KELBO_EXTENSIONS_DIR`: estensioni incluse
    pub extensions_dir: Option<PathBuf>,
}

impl Settings {
    /// Cartella di Kelbo: `KELBO_HOME`, poi ~/.kelbo (o ~/.devdock se c'è solo quella), come Kelbo 2
    pub fn home_dir(&self) -> PathBuf {
        if let Some(h) = &self.home {
            return h.clone();
        }
        let user = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let (next, old) = (user.join(".kelbo"), user.join(".devdock"));
        if next.is_dir() || !old.is_dir() {
            next
        } else {
            old
        }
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
            std::env::current_exe()
                .ok()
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
