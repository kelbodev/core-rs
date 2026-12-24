//! Errori delle API con codice traducibile, come `lib/errors.js` di Kelbo 2:
//! `{ "error": "<messaggio nella lingua sorgente>", "code": "<ns>.<nome>", "params"?: {…} }`.
//! Il messaggio viene dal catalogo della lingua sorgente (`public/core/i18n/it.json`, chiave
//! `core.errors.<nome>`): il server non contiene le frasi, il frontend traduce `code`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::Path;

pub const SOURCE_LANG: &str = "it";

/// Voci di un catalogo: testo o oggetto di plurali (`{ "one": …, "other": … }`).
#[derive(Debug, Default, Clone)]
pub struct Catalog(HashMap<String, Value>);

impl Catalog {
    /// Catalogo letto da file; illeggibile o non valido → vuoto (i messaggi diventano il codice).
    pub fn load(file: &Path) -> Self {
        let entries = std::fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str::<Map<String, Value>>(&t).ok())
            .map(|m| m.into_iter().filter(|(k, _)| k != "_meta").collect())
            .unwrap_or_default();
        Catalog(entries)
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }
}

/// Categoria di plurale dell'italiano (la lingua sorgente): "one" solo per 1.
fn plural_it(n: f64) -> &'static str {
    if n == 1.0 { "one" } else { "other" }
}

/// Testo del catalogo con `{param}` e plurali su `params.count`, come `format()` di Kelbo 2.
pub fn format(template: &Value, params: &Map<String, Value>) -> String {
    let text = match template {
        Value::String(s) => s.clone(),
        Value::Object(forms) => {
            let n = params.get("count").and_then(number_of);
            let cat = n.map(plural_it).unwrap_or("other");
            forms
                .get(cat)
                .or_else(|| forms.get("other"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        }
        other => other.to_string(),
    };
    replace_params(&text, params)
}

fn number_of(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

// {nome} → valore come String(valore) di JavaScript; i nomi senza parametro restano come sono
fn replace_params(text: &str, params: &Map<String, Value>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('}') {
            Some(end)
                if !after[..end].is_empty()
                    && after[..end]
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                let name = &after[..end];
                match params.get(name) {
                    Some(v) => out.push_str(&js_string(v)),
                    None => out.push_str(&rest[start..start + end + 2]),
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Array(a) => a.iter().map(js_string).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
        other => other.to_string(),
    }
}

/// Errore del core pronto da rispondere.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    pub params: Map<String, Value>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = Map::new();
        body.insert("error".into(), Value::String(self.message));
        body.insert("code".into(), Value::String(self.code));
        if !self.params.is_empty() {
            body.insert("params".into(), Value::Object(self.params));
        }
        (self.status, Json(Value::Object(body))).into_response()
    }
}

/// Fabbrica degli errori di un namespace ("core" o il codice di un'estensione).
#[derive(Debug, Clone)]
pub struct Errors {
    ns: String,
    prefix: String,
    catalog: Catalog,
}

impl Errors {
    /// Errori del core: catalogo `public/core/i18n/it.json`, chiavi `core.errors.<nome>`.
    pub fn core(public: &Path) -> Self {
        Errors {
            ns: "core".into(),
            prefix: "core.errors.".into(),
            catalog: Catalog::load(&public.join("core/i18n").join(format!("{SOURCE_LANG}.json"))),
        }
    }

    pub fn message(&self, name: &str, params: &Map<String, Value>) -> String {
        match self.catalog.get(&format!("{}{}", self.prefix, name)) {
            Some(t) => format(t, params),
            None => format!("{}.{}", self.ns, name),
        }
    }

    pub fn error(&self, status: StatusCode, name: &str, params: Map<String, Value>) -> ApiError {
        ApiError {
            status,
            code: format!("{}.{}", self.ns, name),
            message: self.message(name, &params),
            params,
        }
    }

    pub fn simple(&self, status: StatusCode, name: &str) -> ApiError {
        self.error(status, name, Map::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn params(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn parametri_e_plurali_come_kelbo2() {
        let p = params(json!({ "count": 3, "name": "x", "n": 1.5, "b": true }));
        assert_eq!(
            format(&json!("a {name} {missing} {} {n} {b}"), &p),
            "a x {missing} {} 1.5 true"
        );
        let plural = json!({ "one": "{count} file", "other": "{count} file diversi" });
        assert_eq!(format(&plural, &params(json!({ "count": 1 }))), "1 file");
        assert_eq!(
            format(&plural, &params(json!({ "count": "2" }))),
            "2 file diversi"
        );
        assert_eq!(format(&plural, &Map::new()), "{count} file diversi");
    }
}
