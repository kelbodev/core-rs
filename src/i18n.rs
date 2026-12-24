//! Lingue dell'interfaccia, come `lib/i18n.js` di Kelbo 2: una lingua esiste quando esiste il suo
//! catalogo (`core/i18n/<tag>.json` del frontend, nessun elenco nel codice); l'italiano è la sorgente.
//! Le estensioni attive aggiungono i loro cataloghi (`<estensione>/i18n/<tag>.json`).

use crate::errors::SOURCE_LANG;
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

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

const PLURALS: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

fn key_ok(k: &str) -> bool {
    let mut parts = k.split('.');
    let first = parts.next().unwrap_or("");
    let w = |c: char| c.is_ascii_alphanumeric() || c == '_';
    !first.is_empty()
        && first.chars().all(w)
        && parts.all(|p| !p.is_empty() && p.chars().all(|c| w(c) || c == '-'))
}

/// Metadati di un catalogo: `{ name, nativeName, dir }`
#[derive(Clone, Debug)]
pub struct Meta {
    pub name: String,
    pub native_name: String,
    pub dir: String,
}

/// Valida un catalogo come `parseCatalog` di Kelbo 2 (stessi messaggi): `{ _meta?, "<chiave>":
/// "testo" | { one, other, … } }`. Restituisce i metadati (se ci sono) e le chiavi.
pub fn parse_catalog(
    data: &Value,
    name: &str,
    meta_required: bool,
) -> Result<(Option<Meta>, Vec<String>), String> {
    let fail = |m: String| Err(format!("{name}: {m}"));
    let Some(obj) = data.as_object() else {
        return fail("deve essere un oggetto JSON".into());
    };
    let mut meta = None;
    if obj.contains_key("_meta") || meta_required {
        let Some(m) = obj.get("_meta").filter(|m| m.is_object()) else {
            return fail("\"_meta\" mancante".into());
        };
        for k in ["name", "nativeName"] {
            if !m
                .get(k)
                .and_then(Value::as_str)
                .is_some_and(|s| !crate::js::trim(s).is_empty())
            {
                return fail(format!("\"_meta.{k}\" obbligatorio"));
            }
        }
        let dir = match m.get("dir") {
            None => "ltr".to_string(),
            Some(Value::String(d)) if d == "ltr" || d == "rtl" => d.clone(),
            Some(_) => return fail("\"_meta.dir\" deve essere \"ltr\" o \"rtl\"".into()),
        };
        meta = Some(Meta {
            name: m["name"].as_str().unwrap_or_default().to_string(),
            native_name: m["nativeName"].as_str().unwrap_or_default().to_string(),
            dir,
        });
    }
    let mut keys = Vec::new();
    for (key, value) in obj.iter().filter(|(k, _)| *k != "_meta") {
        if !key_ok(key) {
            return fail(format!("chiave non valida: \"{key}\""));
        }
        keys.push(key.clone());
        if value.is_string() {
            continue;
        }
        let Some(forms) = value.as_object() else {
            return fail(format!(
                "\"{key}\": il valore deve essere un testo o un oggetto di plurali"
            ));
        };
        let bad: Vec<&str> = forms
            .keys()
            .map(String::as_str)
            .filter(|c| !PLURALS.contains(c))
            .collect();
        if !bad.is_empty() {
            return fail(format!(
                "\"{key}\": categorie di plurale non valide: {}",
                bad.join(", ")
            ));
        }
        if !forms.get("other").is_some_and(Value::is_string) {
            return fail(format!("\"{key}\": il plurale deve avere \"other\""));
        }
        if forms.values().any(|v| !v.is_string()) {
            return fail(format!(
                "\"{key}\": ogni forma del plurale deve essere un testo"
            ));
        }
    }
    Ok((meta, keys))
}

/// Legge e valida un catalogo dal disco (messaggio di errore come `readCatalog` di Kelbo 2)
pub fn read_catalog(
    file: &Path,
    meta_required: bool,
) -> Result<(Option<Meta>, Vec<String>), String> {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let text = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
    let data: Value = serde_json::from_str(&text).map_err(|e| format!("{e} in JSON"))?;
    parse_catalog(&data, &name, meta_required)
}

/// Tag con un catalogo nella cartella (nomi file `<tag>.json`), in ordine
pub fn dir_tags(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut tags: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".json")
                .map(str::to_string)
        })
        .filter(|t| valid_tag(t))
        .collect();
    tags.sort();
    tags
}

/// Nomi (inglese, nella lingua stessa) delle lingue più diffuse, per una lingua che solo
/// un'estensione fornisce senza `_meta` (Kelbo 2 li prende da `Intl.DisplayNames`)
const NAMES: &[(&str, &str, &str)] = &[
    ("af", "Afrikaans", "Afrikaans"),
    ("am", "Amharic", "አማርኛ"),
    ("ar", "Arabic", "العربية"),
    ("az", "Azerbaijani", "azərbaycan"),
    ("be", "Belarusian", "беларуская"),
    ("bg", "Bulgarian", "български"),
    ("bn", "Bangla", "বাংলা"),
    ("bs", "Bosnian", "bosanski"),
    ("ca", "Catalan", "català"),
    ("cs", "Czech", "čeština"),
    ("cy", "Welsh", "Cymraeg"),
    ("da", "Danish", "dansk"),
    ("de", "German", "Deutsch"),
    ("el", "Greek", "Ελληνικά"),
    ("en", "English", "English"),
    ("eo", "Esperanto", "Esperanto"),
    ("es", "Spanish", "español"),
    ("et", "Estonian", "eesti"),
    ("eu", "Basque", "euskara"),
    ("fa", "Persian", "فارسی"),
    ("fi", "Finnish", "suomi"),
    ("fil", "Filipino", "Filipino"),
    ("fr", "French", "français"),
    ("ga", "Irish", "Gaeilge"),
    ("gl", "Galician", "galego"),
    ("gu", "Gujarati", "ગુજરાતી"),
    ("he", "Hebrew", "עברית"),
    ("hi", "Hindi", "हिन्दी"),
    ("hr", "Croatian", "hrvatski"),
    ("hu", "Hungarian", "magyar"),
    ("hy", "Armenian", "հայերեն"),
    ("id", "Indonesian", "Indonesia"),
    ("is", "Icelandic", "íslenska"),
    ("it", "Italian", "italiano"),
    ("ja", "Japanese", "日本語"),
    ("ka", "Georgian", "ქართული"),
    ("kk", "Kazakh", "қазақ тілі"),
    ("km", "Khmer", "ខ្មែរ"),
    ("kn", "Kannada", "ಕನ್ನಡ"),
    ("ko", "Korean", "한국어"),
    ("lt", "Lithuanian", "lietuvių"),
    ("lv", "Latvian", "latviešu"),
    ("mk", "Macedonian", "македонски"),
    ("ml", "Malayalam", "മലയാളം"),
    ("mn", "Mongolian", "монгол"),
    ("mr", "Marathi", "मराठी"),
    ("ms", "Malay", "Melayu"),
    ("mt", "Maltese", "Malti"),
    ("my", "Burmese", "မြန်မာ"),
    ("nb", "Norwegian Bokmål", "norsk bokmål"),
    ("ne", "Nepali", "नेपाली"),
    ("nl", "Dutch", "Nederlands"),
    ("no", "Norwegian", "norsk"),
    ("pa", "Punjabi", "ਪੰਜਾਬੀ"),
    ("pl", "Polish", "polski"),
    ("ps", "Pashto", "پښتو"),
    ("pt", "Portuguese", "português"),
    ("ro", "Romanian", "română"),
    ("ru", "Russian", "русский"),
    ("si", "Sinhala", "සිංහල"),
    ("sk", "Slovak", "slovenčina"),
    ("sl", "Slovenian", "slovenščina"),
    ("sq", "Albanian", "shqip"),
    ("sr", "Serbian", "српски"),
    ("sv", "Swedish", "svenska"),
    ("sw", "Swahili", "Kiswahili"),
    ("ta", "Tamil", "தமிழ்"),
    ("te", "Telugu", "తెలుగు"),
    ("th", "Thai", "ไทย"),
    ("tr", "Turkish", "Türkçe"),
    ("uk", "Ukrainian", "українська"),
    ("ur", "Urdu", "اردو"),
    ("uz", "Uzbek", "o‘zbek"),
    ("vi", "Vietnamese", "Tiếng Việt"),
    ("yi", "Yiddish", "ייִדיש"),
    ("zh", "Chinese", "中文"),
    ("zu", "Zulu", "isiZulu"),
];

/// Lingue e scritture da destra a sinistra
const RTL_LANGS: &[&str] = &[
    "ar", "arc", "ckb", "dv", "fa", "he", "ks", "ps", "sd", "syr", "ug", "ur", "yi",
];
const RTL_SCRIPTS: &[&str] = &["Adlm", "Arab", "Hebr", "Nkoo", "Rohg", "Syrc", "Thaa"];

/// Nomi e direzione di una lingua senza `_meta` (come `metaFromIntl` di Kelbo 2, con la tabella
/// qui sopra: un tag che non c'è vale come nome)
pub fn meta_from_tag(tag: &str) -> Meta {
    let mut parts = tag.split('-');
    let lang = parts.next().unwrap_or("");
    let script = parts.find(|p| p.len() == 4);
    let dir = match script {
        Some(sc) => {
            if RTL_SCRIPTS.contains(&sc) {
                "rtl"
            } else {
                "ltr"
            }
        }
        None => {
            if RTL_LANGS.contains(&lang) {
                "rtl"
            } else {
                "ltr"
            }
        }
    };
    let found = NAMES.iter().find(|(t, _, _)| *t == tag);
    let (name, native) = match found {
        Some((_, n, nn)) => (n.to_string(), nn.to_string()),
        None => (tag.to_string(), tag.to_string()),
    };
    Meta {
        name,
        native_name: native,
        dir: dir.into(),
    }
}

/// Cataloghi di un'estensione attiva: codice e cartella `i18n`
pub struct ExtCatalogs {
    pub code: String,
    pub dir: PathBuf,
}

/// Lingue dei cataloghi del core (core: true) e quelle che solo qualche estensione fornisce
/// (core: false). completeness: % delle chiavi della lingua sorgente tradotte, core ed estensioni
/// insieme. Un catalogo del core senza `_meta` valido è saltato, come in Kelbo 2.
pub fn languages(ext: &[ExtCatalogs]) -> Vec<Language> {
    let core_entry = |tag: &str| -> Option<(Option<Meta>, Vec<String>)> {
        let data: Value =
            serde_json::from_slice(&crate::assets::file(&format!("{CORE_DIR}/{tag}.json"))?)
                .ok()?;
        parse_catalog(&data, &format!("{tag}.json"), false).ok()
    };
    let ext_entry =
        |dir: &Path, tag: &str| read_catalog(&dir.join(format!("{tag}.json")), false).ok();
    let keys = |tag: &str| -> HashSet<String> {
        let mut set: HashSet<String> = core_entry(tag)
            .map(|(_, k)| k.into_iter().collect())
            .unwrap_or_default();
        for e in ext {
            if let Some((_, k)) = ext_entry(&e.dir, tag) {
                set.extend(k.into_iter().map(|k| format!("{}.{k}", e.code)));
            }
        }
        set
    };
    let source = keys(SOURCE_LANG);
    let percent = |tag: &str| -> u32 {
        if source.is_empty() {
            return 100;
        }
        let have = keys(tag);
        ((source.iter().filter(|k| have.contains(*k)).count() * 100) / source.len()) as u32
    };
    let mut out: Vec<Language> = Vec::new();
    for tag in catalog_tags() {
        let Some(data) = read(&tag) else { continue };
        let Ok((Some(meta), _)) = parse_catalog(&Value::Object(data), &format!("{tag}.json"), true)
        else {
            continue;
        };
        out.push(Language {
            name: meta.name,
            native_name: meta.native_name,
            dir: meta.dir,
            core: true,
            completeness: 0,
            tag,
        });
    }
    for e in ext {
        for tag in dir_tags(&e.dir) {
            if out.iter().any(|l| l.tag == tag) {
                continue;
            }
            let Some((meta, _)) = ext_entry(&e.dir, &tag) else {
                continue;
            };
            let meta = meta.unwrap_or_else(|| meta_from_tag(&tag));
            out.push(Language {
                name: meta.name,
                native_name: meta.native_name,
                dir: meta.dir,
                core: false,
                completeness: 0,
                tag,
            });
        }
    }
    for l in &mut out {
        l.completeness = percent(&l.tag);
    }
    out.sort_by(|a, b| a.tag.cmp(&b.tag));
    out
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
