//! Disposizione della shell scelta dall'utente, sezione "layout" (del core), come
//! `lib/layout.js` di Kelbo 2: ordine delle tab e della barra a destra, posizioni spostate
//! rispetto al manifest, tema.

use crate::config::{Section, Store};
use crate::errors::ApiError;
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const MAX_TABS: usize = 100;
pub const POSITIONS: [&str; 4] = ["tab", "tab-icon", "header", "sidebar"];

/// Codice di un'estensione: `[a-z0-9][a-z0-9-]{0,39}`
pub fn valid_code(c: &str) -> bool {
    let b = c.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || *x == b'-')
}

// "" oppure "<codice>/<id>"
fn valid_theme_key(k: &str) -> bool {
    k.is_empty()
        || k.split_once('/')
            .is_some_and(|(a, b)| valid_code(a) && valid_code(b))
}

fn valid_theme(t: &Value) -> bool {
    let Value::Object(o) = t else { return false };
    matches!(
        o.get("system"),
        None | Some(Value::Null) | Some(Value::Bool(_))
    ) && ["id", "light", "dark"].iter().all(|k| match o.get(*k) {
        None => true,
        Some(Value::String(s)) => valid_theme_key(s),
        _ => false,
    })
}

fn text_or_empty(v: Option<&Value>) -> Value {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Value::String(s.clone()),
        _ => Value::String(String::new()),
    }
}

fn norm_theme(t: &Value) -> Value {
    json!({ "id": text_or_empty(t.get("id")), "system": t.get("system") == Some(&Value::Bool(true)), "light": text_or_empty(t.get("light")), "dark": text_or_empty(t.get("dark")) })
}

fn code_list(v: &Value) -> bool {
    matches!(v, Value::Array(l) if l.len() <= MAX_TABS && l.iter().all(|c| c.as_str().is_some_and(valid_code)) && l.iter().collect::<HashSet<_>>().len() == l.len())
}

pub fn section() -> Section {
    Section::core()
        .empty(json!({}))
        .validate(|v, _, ctx| {
            let err = |n: &str| ctx.errors.config(n, Map::new());
            let Value::Object(o) = v else { return Err(err("layout_invalid")) };
            if o.get("tabs").is_some_and(|t| !code_list(t)) {
                return Err(err("layout_tabs"));
            }
            if o.get("rail").is_some_and(|t| !code_list(t)) {
                return Err(err("layout_rail"));
            }
            if let Some(p) = o.get("positions") {
                let ok = matches!(p, Value::Object(m) if m.iter().all(|(k, x)| valid_code(k) && x.as_str().is_some_and(|s| POSITIONS.contains(&s))));
                if !ok {
                    return Err(err("layout_positions"));
                }
            }
            if o.get("theme").is_some_and(|t| !valid_theme(t)) {
                return Err(err("layout_theme"));
            }
            Ok(())
        })
        // solo i campi noti
        .normalize(|v| {
            let Value::Object(o) = &v else { return v };
            let mut out = Map::new();
            for k in ["tabs", "rail"] {
                if let Some(l @ Value::Array(_)) = o.get(k) {
                    out.insert(k.into(), l.clone());
                }
            }
            if let Some(p @ (Value::Object(_) | Value::Array(_))) = o.get("positions") {
                out.insert("positions".into(), p.clone());
            }
            if let Some(t @ (Value::Object(_) | Value::Array(_))) = o.get("theme") {
                out.insert("theme".into(), norm_theme(t));
            }
            Value::Object(out)
        })
}

fn layout_of(cfg: &Map<String, Value>) -> Value {
    let l = cfg.get("layout").cloned().unwrap_or(json!({}));
    let list = |k: &str| {
        l.get(k)
            .filter(|v| v.is_array())
            .cloned()
            .unwrap_or(json!([]))
    };
    let positions = l
        .get("positions")
        .filter(|v| crate::js::truthy(Some(v)))
        .cloned()
        .unwrap_or(json!({}));
    let theme = l
        .get("theme")
        .filter(|v| crate::js::truthy(Some(v)))
        .map(norm_theme)
        .unwrap_or_else(|| norm_theme(&json!({})));
    json!({ "tabs": list("tabs"), "rail": list("rail"), "positions": positions, "theme": theme })
}

pub fn get(store: &Store) -> Result<Value, ApiError> {
    Ok(layout_of(&store.load()?))
}

fn layout_mut(cfg: &mut Map<String, Value>) -> &mut Map<String, Value> {
    if !cfg.get("layout").is_some_and(Value::is_object) {
        cfg.insert("layout".into(), json!({}));
    }
    cfg.get_mut("layout")
        .and_then(Value::as_object_mut)
        .expect("layout")
}

/// Tema `{ id, system, light?, dark?, scheme? }`: "id" diventa anche l'ultimo tema scelto per il
/// suo schema ("dark" se non indicato)
pub fn set_theme(store: &Store, body: &Value) -> Result<Value, ApiError> {
    let empty = json!({});
    let b = if body.is_object() { body } else { &empty };
    let scheme = b.get("scheme");
    if !valid_theme(b) || scheme.is_some_and(|s| !matches!(s.as_str(), Some("dark" | "light"))) {
        return Err(store.errors.simple(StatusCode::BAD_REQUEST, "layout_theme"));
    }
    store.update(|cfg| {
        let current = layout_of(cfg)["theme"].clone();
        let mut merged = crate::js::spread(
            Some(&json!({ "id": "", "system": false, "light": "", "dark": "" })),
            Some(&current),
        );
        if let Value::Object(o) = b {
            merged.extend(o.clone());
        }
        let mut theme = norm_theme(&Value::Object(merged));
        if b.get("id").is_some() {
            let id = theme["id"].clone();
            theme[scheme.and_then(Value::as_str).unwrap_or("dark")] = id;
        }
        layout_mut(cfg).insert("theme".into(), theme);
        Ok(layout_of(cfg))
    })
}

/// Posizione scelta per un'estensione; null o quella del manifest tolgono l'override.
/// `manifest_position`: quella del manifest (None: l'estensione non ha interfaccia)
pub fn set_position(
    store: &Store,
    code: &str,
    position: Option<&str>,
    manifest_position: Option<&str>,
) -> Result<Value, ApiError> {
    let Some(manifest_position) = manifest_position else {
        let mut p = Map::new();
        p.insert("code".into(), Value::String(code.into()));
        return Err(store.errors.error(StatusCode::NOT_FOUND, "layout_no_ui", p));
    };
    if position.is_some_and(|p| !POSITIONS.contains(&p)) {
        return Err(store
            .errors
            .simple(StatusCode::BAD_REQUEST, "layout_positions"));
    }
    store.update(|cfg| {
        let layout = layout_mut(cfg);
        let mut positions = layout
            .get("positions")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        match position {
            Some(p) if p != manifest_position => {
                positions.insert(code.into(), Value::String(p.into()));
            }
            _ => {
                positions.shift_remove(code);
            }
        }
        layout.shift_remove("positions");
        if !positions.is_empty() {
            layout.insert("positions".into(), Value::Object(positions));
        }
        Ok(layout_of(cfg))
    })
}

/// Ordine delle tab ("tabs") o della barra a destra ("rail"); `known`: i codici delle estensioni
/// in quella posizione (gli altri sono scartati)
pub fn set_order(
    store: &Store,
    key: &str,
    list: Option<&Value>,
    known: &[String],
) -> Result<Value, ApiError> {
    let error = if key == "rail" {
        "layout_rail"
    } else {
        "layout_tabs"
    };
    let Some(Value::Array(list)) = list else {
        return Err(store.errors.simple(StatusCode::BAD_REQUEST, error));
    };
    if !list.iter().all(Value::is_string) {
        return Err(store.errors.simple(StatusCode::BAD_REQUEST, error));
    }
    let mut seen = HashSet::new();
    let order: Vec<Value> = list
        .iter()
        .filter_map(Value::as_str)
        .filter(|c| seen.insert(*c) && known.iter().any(|k| k == c))
        .map(|c| Value::String(c.into()))
        .collect();
    store.update(|cfg| {
        layout_mut(cfg).insert(key.into(), Value::Array(order));
        Ok(layout_of(cfg))
    })
}

/// Ordine dei manifest
pub fn reset_order(store: &Store, key: &str) -> Result<Value, ApiError> {
    store.update(|cfg| {
        layout_mut(cfg).shift_remove(key);
        Ok(layout_of(cfg))
    })
}
