//! API del core (`/api/core`), come `routes/core.js` di Kelbo 2: per ora configurazione,
//! progetti, layout, vault, sistema, eventi. Estensioni, MCP e aggiornamenti arrivano con M3–M4.

use crate::app::AppState;
use crate::body::JsonBody;
use crate::errors::ApiError;
use crate::{layout, projects};
use axum::Router;
use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use serde_json::{Value, json};
use std::sync::Arc;

type S = State<Arc<AppState>>;
type Res = Result<axum::Json<Value>, ApiError>;

fn ok(v: Value) -> Res {
    Ok(axum::Json(v))
}

fn field<'a>(b: &'a Value, k: &str) -> Option<&'a Value> {
    b.get(k)
}

/// Query come `req.query` di Express (qs): `+` è uno spazio, una chiave ripetuta è una lista
/// (qui unita con "," come fa `String(lista)`)
pub(crate) fn query(raw: &Option<String>, key: &str) -> Option<String> {
    let raw = raw.as_deref()?;
    let decode = |s: &str| {
        let s = s.replace('+', " ");
        let b = s.as_bytes();
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%'
                && i + 2 < b.len()
                && let Some(x) = std::str::from_utf8(&b[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(x);
                i += 3;
                continue;
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    let values: Vec<String> = raw
        .split('&')
        .filter_map(|p| p.split_once('=').or(Some((p, ""))))
        .filter(|(k, _)| decode(k) == key)
        .map(|(_, v)| decode(v))
        .collect();
    (!values.is_empty()).then(|| values.join(","))
}

// Data UTC "AAAA-MM-GG" (come new Date().toISOString().slice(0, 10))
fn today() -> String {
    let days = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
        / 86400) as i64;
    // algoritmo di H. Hinnant (civil_from_days)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .merge(crate::admin::router())
        // gli stream delle estensioni di una pagina su una sola connessione (mux.rs)
        .route("/mux", get(crate::mux::open_mux))
        .route("/mux/{id}/open", post(crate::mux::open_sub))
        .route("/mux/{id}/close", post(crate::mux::close_sub))
        // una sola connessione WebSocket per pagina, per le estensioni che la dichiarano (ws.rs)
        .route("/ws", get(crate::ws::open))
        .route("/extensions", get(|State(s): S| async move { axum::Json(Value::Array(s.extensions.list())) }))
        .route("/mcp", get(|State(s): S| async move { crate::mcp::panel(&s).map(axum::Json) }))
        .route(
            "/mcp/token",
            post(|State(s): S| async move {
                crate::mcp::regenerate_token(s.store.path())
                    .map(|t| axum::Json(json!({ "token": t })))
                    .map_err(|e| s.errors.internal(&e.to_string()))
            }),
        )
        .route("/i18n/languages", get(|State(s): S| async move { axum::Json(json!({ "source": crate::errors::SOURCE_LANG, "languages": crate::i18n::languages(&s.extensions.catalogs()) })) }))
        // progetti e cartelle della sidebar
        .route("/projects", get(list_projects).post(|State(s): S, JsonBody(b): JsonBody| async move { ok(projects::create_project(&s.store, &b)?) }))
        .route(
            "/projects/{id}",
            put(|State(s): S, Path(id): Path<String>, JsonBody(b): JsonBody| async move { ok(projects::update_project(&s.store, &id, &b)?) })
                .delete(|State(s): S, Path(id): Path<String>| async move {
                    projects::delete_project(&s.store, &id)?;
                    ok(json!({ "ok": true }))
                }),
        )
        .route("/projects/{id}/links", get(project_links))
        .route("/extensions-admin/{code}/enabled", post(ext_enabled))
        .route("/extensions-admin/{code}/reload", post(ext_reload))
        .route("/projects/scan", post(|State(s): S, JsonBody(b): JsonBody| async move { ok(projects::scan(&s.store, &s.traits, field(&b, "path"))?) }))
        .route("/projects/import", post(|State(s): S, JsonBody(b): JsonBody| async move { ok(projects::import(&s.store, &b)?) }))
        .route("/folders", post(|State(s): S, JsonBody(b): JsonBody| async move { ok(projects::create_folder(&s.store, &b)?) }))
        .route(
            "/folders/{id}",
            put(|State(s): S, Path(id): Path<String>, JsonBody(b): JsonBody| async move { ok(projects::update_folder(&s.store, &id, &b)?) })
                .delete(|State(s): S, Path(id): Path<String>| async move {
                    projects::delete_folder(&s.store, &id)?;
                    ok(json!({ "ok": true }))
                }),
        )
        .route("/layout", get(|State(s): S| async move { ok(layout::get(&s.store)?) }))
        .route(
            "/layout/tabs",
            put(|State(s): S, JsonBody(b): JsonBody| async move { ok(layout::set_order(&s.store, "tabs", field(&b, "tabs"), &s.extensions.codes_at(&["tab", "tab-icon"]))?) })
                .delete(|State(s): S| async move { ok(layout::reset_order(&s.store, "tabs")?) }),
        )
        .route(
            "/layout/rail",
            put(|State(s): S, JsonBody(b): JsonBody| async move { ok(layout::set_order(&s.store, "rail", field(&b, "rail"), &s.extensions.codes_at(&["sidebar"]))?) })
                .delete(|State(s): S| async move { ok(layout::reset_order(&s.store, "rail")?) }),
        )
        .route(
            "/layout/positions/{code}",
            put(|State(s): S, Path(code): Path<String>, JsonBody(b): JsonBody| async move {
                // `position ?? null`; un valore che non è un testo non è una posizione valida
                let position = field(&b, "position").filter(|p| !p.is_null()).map(|p| p.as_str().unwrap_or(""));
                let ext = s.extensions.list().into_iter().find(|e| e["code"] == code.as_str() && e["duplicate"] != true);
                let manifest_position = ext.filter(|e| crate::js::truthy(e.pointer("/frontend/js"))).and_then(|e| e["manifestPosition"].as_str().map(str::to_string));
                ok(layout::set_position(&s.store, &code, position, manifest_position.as_deref())?)
            }),
        )
        .route("/layout/theme", put(|State(s): S, JsonBody(b): JsonBody| async move { ok(layout::set_theme(&s.store, &b)?) }))
        // vault della master password
        .route("/vault", get(|State(s): S| async move { ok(s.vault.status()?) }))
        .route("/vault/init", post(|State(s): S, JsonBody(b): JsonBody| async move { ok(s.vault.init(b.get("password").cloned()).await?) }))
        .route("/vault/unlock", post(|State(s): S, JsonBody(b): JsonBody| async move { ok(s.vault.unlock(b.get("password").cloned()).await?) }))
        .route(
            "/vault/lock",
            post(|State(s): S, JsonBody(_): JsonBody| async move {
                s.vault.lock();
                ok(json!({ "ok": true, "state": s.vault.state()? }))
            }),
        )
        .route("/vault/change", post(|State(s): S, JsonBody(b): JsonBody| async move { ok(s.vault.change(b.get("oldPassword").cloned(), b.get("newPassword").cloned()).await?) }))
        .route("/vault/reset", post(|State(s): S, JsonBody(b): JsonBody| async move { ok(s.vault.reset(b.get("confirm"))?) }))
        .route("/vault/settings", post(|State(s): S, JsonBody(b): JsonBody| async move { ok(s.vault.settings(b.get("lockAfterMinutes"))?) }))
        // ?refresh=1 ricontrolla gli strumenti; version: per il riavvio
        .route(
            "/system",
            get(|State(s): S, RawQuery(q): RawQuery| async move {
                let refresh = query(&q, "refresh").is_some_and(|r| !r.is_empty());
                axum::Json(json!({ "platform": crate::system::platform(), "version": crate::VERSION, "tools": s.tools.get(refresh) }))
            }),
        )
        // configurazione per sezioni
        .route("/config/sections", get(|State(s): S| async move { axum::Json(s.store.list()) }))
        .route("/config/export", get(export))
        .route("/config/import", post(|State(s): S, JsonBody(b): JsonBody| async move {
            let mut out = s.store.import(b.get("config"), b.get("mode"))?;
            if let Value::Object(o) = &mut out {
                o.shift_insert(0, "ok".into(), json!(true));
            }
            ok(out)
        }))
        .route("/events", get(|State(s): S| async move { s.events.stream() }))
        // nessun 405: come Express, un metodo senza rotta finisce sui file (404)
        .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND })
}

// traitsFound: rilevati nella cartella, traitsActive: con quelli forzati; traits: quelli conosciuti
async fn list_projects(State(s): S) -> Res {
    let list: Vec<Value> = projects::list(&s.store)?
        .iter()
        .map(|p| s.traits.describe(p))
        .collect();
    ok(
        json!({ "folders": projects::folders(&s.store)?, "projects": list, "traits": s.traits.known() }),
    )
}

fn ext_code(s: &AppState, code: &str) -> Result<(), ApiError> {
    if crate::manifest::code_ok(code) {
        Ok(())
    } else {
        Err(s.errors.simple(StatusCode::BAD_REQUEST, "ext_code_invalid"))
    }
}

pub(crate) fn reload_result(r: Result<(), String>) -> Value {
    match r {
        Ok(()) => json!({ "restartRequired": false }),
        Err(code) => json!({ "restartRequired": true, "extension": code }),
    }
}

// Spegne / riaccende un'estensione senza riavviare Kelbo ({ enabled: false } la spegne)
async fn ext_enabled(State(s): S, Path(code): Path<String>, JsonBody(b): JsonBody) -> Res {
    ext_code(&s, &code)?;
    if !s.extensions.known(&code) {
        let mut p = serde_json::Map::new();
        p.insert("code".into(), json!(code));
        return Err(s.errors.error(StatusCode::NOT_FOUND, "ext_not_found", p));
    }
    let enabled = field(&b, "enabled") != Some(&Value::Bool(false));
    let st = s.clone();
    let r = tokio::task::spawn_blocking(move || {
        st.ensure_host();
        st.extensions.set_enabled(&code, enabled)
    })
    .await
    .map_err(|e| s.errors.internal(&e.to_string()))??;
    ok(reload_result(r))
}

// Rilegge dal disco l'estensione (anche nuova o rimossa) e quelle che dipendono da lei
async fn ext_reload(State(s): S, Path(code): Path<String>) -> Res {
    ext_code(&s, &code)?;
    let st = s.clone();
    let r = tokio::task::spawn_blocking(move || {
        st.ensure_host();
        st.extensions.reload(&code)
    })
    .await
    .map_err(|e| s.errors.internal(&e.to_string()))?;
    ok(reload_result(r))
}

// Cosa le estensioni attive collegano al progetto (`projectLinks(progetto)`)
async fn project_links(State(s): S, Path(id): Path<String>) -> Res {
    let Some(project) = projects::get(&s.store, &id)? else {
        let mut p = serde_json::Map::new();
        p.insert("id".into(), json!(id));
        return Err(s
            .store
            .errors
            .error(StatusCode::NOT_FOUND, "project_not_found", p));
    };
    let st = s.clone();
    let links = tokio::task::spawn_blocking(move || st.ext_call("projectLinks", json!([project])))
        .await
        .unwrap_or_default();
    ok(json!({ "links": links }))
}

// Export come download: ?sections=a,b limita le sezioni, ?name= per il nome del file
async fn export(State(s): S, RawQuery(q): RawQuery) -> Result<Response, ApiError> {
    let keys = query(&q, "sections").filter(|v| !v.is_empty()).map(|v| {
        v.split(',')
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .collect()
    });
    let name = query(&q, "name")
        .filter(|n| {
            !n.is_empty()
                && n.len() <= 40
                && n.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        .unwrap_or_else(|| "all".into());
    let body = crate::js::stringify_pretty(&Value::Object(s.store.export(keys)?));
    let mut res = body.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!(
        "attachment; filename=\"kelbo-config-{name}-{}.json\"",
        today()
    )) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_come_express() {
        let q = Some("sections=a%2Cb&name=x+y&sections=c&flag".to_string());
        assert_eq!(query(&q, "sections").as_deref(), Some("a,b,c"));
        assert_eq!(query(&q, "name").as_deref(), Some("x y"));
        assert_eq!(query(&q, "flag").as_deref(), Some(""));
        assert_eq!(query(&q, "none"), None);
        assert_eq!(today().len(), 10);
    }
}
