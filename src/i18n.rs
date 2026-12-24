//! Lingue dell'interfaccia, come `lib/i18n.js` di Kelbo 2: una lingua esiste quando esiste il suo
//! catalogo (`core/i18n/<tag>.json` del frontend, nessun elenco nel codice); l'italiano è la sorgente.
//! I cataloghi delle estensioni si aggiungono con M3.

use crate::errors::SOURCE_LANG;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashSet;

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Language {
    pub tag: String,
    pub name: String,
    pub native_name: String,
    pub dir: String,
    pub core: bool,
    pub completeness: u32,
}

/// Tag BCP 47 nella forma semplificata di Kelbo 2: `[a-z]{2,3}(-[A-Za-z0-9]{2,8})*`.
pub fn valid_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let first = parts.next().unwrap_or("");
    (2..=3).contains(&first.len())
        && first.chars().all(|c| c.is_ascii_lowercase())
        && parts.all(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

const CORE_DIR: &str = "core/i18n";

/// Tag con un catalogo del core (incorporato nell'eseguibile), in ordine.
pub fn catalog_tags() -> Vec<String> {
    crate::assets::list(CORE_DIR)
        .into_iter()
        .filter_map(|f| f.strip_suffix(".json").map(str::to_string))
        .filter(|t| valid_tag(t))
        .collect()
}

fn read(tag: &str) -> Option<Map<String, Value>> {
    serde_json::from_slice(&crate::assets::file(&format!("{CORE_DIR}/{tag}.json"))?).ok()
}

fn meta_text(meta: &Map<String, Value>, key: &str) -> Option<String> {
    meta.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Lingue del core con la completezza: % delle chiavi della lingua sorgente tradotte.
/// Un catalogo del core senza `_meta.name` e `_meta.nativeName` validi è saltato, come in Kelbo 2.
pub fn languages() -> Vec<Language> {
    let keys = |tag: &str| -> HashSet<String> {
        read(tag)
            .map(|m| {
                m.into_iter()
                    .map(|(k, _)| k)
                    .filter(|k| k != "_meta")
                    .collect()
            })
            .unwrap_or_default()
    };
    let source = keys(SOURCE_LANG);
    let percent = |tag: &str| -> u32 {
        if source.is_empty() {
            return 100;
        }
        let have = keys(tag);
        ((source.iter().filter(|k| have.contains(*k)).count() * 100) / source.len()) as u32
    };
    catalog_tags()
        .into_iter()
        .filter_map(|tag| {
            let cat = read(&tag)?;
            let meta = cat.get("_meta")?.as_object()?;
            let dir = match meta.get("dir") {
                None => "ltr".to_string(),
                Some(Value::String(d)) if d == "ltr" || d == "rtl" => d.clone(),
                Some(_) => return None,
            };
            Some(Language {
                name: meta_text(meta, "name")?,
                native_name: meta_text(meta, "nativeName")?,
                dir,
                core: true,
                completeness: percent(&tag),
                tag,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag() {
        for ok in ["it", "en", "pt-BR", "zh-Hant", "sr-Latn-RS"] {
            assert!(valid_tag(ok), "{ok}");
        }
        for bad in ["", "IT", "i", "english", "pt_BR", "pt-B", "../it"] {
            assert!(!valid_tag(bad), "{bad}");
        }
    }
}
