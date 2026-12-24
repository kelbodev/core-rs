//! Impostazioni da ambiente, come Kelbo 2 (`lib/env.js`): variabili `KELBO_*`, con le `DEVDOCK_*`
//! di prima della 2.13 ancora valide (`KELBO_*` ha la precedenza).

use std::path::PathBuf;

pub const DEFAULT_PORT: u16 = 3500;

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
    /// `KELBO_ROOT`: cartella con `public/` (in Kelbo 2 la cartella di server.js)
    pub root: Option<PathBuf>,
}

impl Settings {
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
            root: var_from("ROOT", get).map(PathBuf::from),
        }
    }

    /// Cartella di Kelbo (quella con `public/index.html`): `KELBO_ROOT`, altrimenti quella
    /// dell'eseguibile o una sopra (`target/debug` durante lo sviluppo), altrimenti quella del
    /// sorgente con cui è stato compilato.
    pub fn find_root(&self) -> Option<PathBuf> {
        let has_public = |d: &std::path::Path| d.join("public").join("index.html").is_file();
        if let Some(r) = &self.root {
            return has_public(r).then(|| r.clone());
        }
        let exe = std::env::current_exe()
            .ok()
            .and_then(|e| e.canonicalize().ok());
        if let Some(found) = exe
            .as_deref()
            .and_then(|e| e.ancestors().skip(1).find(|d| has_public(d)))
        {
            return Some(found.to_path_buf());
        }
        let built = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        has_public(&built).then_some(built)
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
