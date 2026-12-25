//! Errori delle API con codice traducibile, come `lib/errors.js` di Kelbo 2:
//! `{ "error": "<messaggio nella lingua sorgente>", "code": "<ns>.<nome>", "params"?: {…} }`.
//! Il messaggio viene dal catalogo della lingua sorgente (`core/i18n/it.json` del frontend, chiave
//! `core.errors.<nome>`): il server non contiene le frasi, il frontend traduce `code`.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value};
use std::collections::HashMap;

pub const SOURCE_LANG: &str = "it";

/// Voci di un catalogo: testo o oggetto di plurali (`{ "one": …, "other": … }`).
/// Condiviso: si clona con l'estensione avviata a ogni chiamata, senza copiare le voci.
#[derive(Debug, Default, Clone)]
pub struct Catalog(std::sync::Arc<HashMap<String, Value>>);

impl Catalog {
    /// Catalogo da JSON; non valido → vuoto (i messaggi diventano il codice).
    pub fn parse(bytes: &[u8]) -> Self {
        let entries = serde_json::from_slice::<Map<String, Value>>(bytes)
            .ok()
            .map(|m| m.into_iter().filter(|(k, _)| k != "_meta").collect())
            .unwrap_or_default();
        Catalog(std::sync::Arc::new(entries))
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
                    Some(v) => out.push_str(&crate::js::string_of(v)),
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

/// Errore del core pronto da rispondere.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    pub params: Map<String, Value>,
    /// campi aggiunti alla risposta (es. retryAfter)
    pub extra: Map<String, Value>,
}

impl ApiError {
    /// Il corpo della risposta `{ error, code, params, … }` (errorBody di Kelbo 2)
    pub fn body(&self) -> Value {
        let mut body = Map::new();
        body.insert("error".into(), Value::String(self.message.clone()));
        if !self.code.is_empty() {
            body.insert("code".into(), Value::String(self.code.clone()));
        }
        if !self.params.is_empty() {
            body.insert("params".into(), Value::Object(self.params.clone()));
        }
        body.extend(self.extra.clone());
        Value::Object(body)
    }

    pub fn with_extra(mut self, key: &str, value: Value) -> Self {
        self.extra.insert(key.into(), value);
        self
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = Map::new();
        body.insert("error".into(), Value::String(self.message));
        if !self.code.is_empty() {
            body.insert("code".into(), Value::String(self.code));
        }
        if !self.params.is_empty() {
            body.insert("params".into(), Value::Object(self.params));
        }
        // Retry-After dopo troppi tentativi (vault), come vaultCall di Kelbo 2
        let retry: Option<String> = self.extra.get("retryAfter").map(crate::js::string_of);
        body.extend(self.extra);
        let mut res = (self.status, Json(Value::Object(body))).into_response();
        if let Some(r) = retry.and_then(|r| axum::http::HeaderValue::from_str(&r).ok()) {
            res.headers_mut().insert(axum::http::header::RETRY_AFTER, r);
        }
        res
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
    pub fn core() -> Self {
        let file =
            crate::assets::file(&format!("core/i18n/{SOURCE_LANG}.json")).unwrap_or_default();
        Errors {
            ns: "core".into(),
            prefix: "core.errors.".into(),
            catalog: Catalog::parse(&file),
        }
    }

    /// Errori di un'estensione: catalogo `<cartella>/i18n/it.json`, chiavi `errors.<nome>`, codici
    /// `<estensione>.<nome>` (`ctx.error()` di Kelbo 2)
    pub fn extension(code: &str, dir: &std::path::Path) -> Self {
        let file =
            std::fs::read(dir.join("i18n").join(format!("{SOURCE_LANG}.json"))).unwrap_or_default();
        Errors {
            ns: code.into(),
            prefix: "errors.".into(),
            catalog: Catalog::parse(&file),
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
            extra: Map::new(),
        }
    }

    /// Configurazione non valida (400), come `error.config()` di Kelbo 2
    pub fn config(&self, name: &str, params: Map<String, Value>) -> ApiError {
        self.error(StatusCode::BAD_REQUEST, name, params)
    }

    /// 500 con il messaggio dell'errore (`core.internal`)
    pub fn internal(&self, error: &str) -> ApiError {
        let mut p = Map::new();
        p.insert("error".into(), Value::String(error.into()));
        self.error(StatusCode::INTERNAL_SERVER_ERROR, "internal", p)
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
