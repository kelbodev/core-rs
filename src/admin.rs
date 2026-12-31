//! Pannello Estensioni: elenco con il lock file, cataloghi, anteprima, installazione,
//! aggiornamento, ritorno alla versione precedente, rimozione (le rotte `/extensions-admin` di
//! `routes/core.js` di Kelbo 2, sopra `crate::install`).

use crate::app::AppState;
use crate::body::JsonBody;
use crate::errors::ApiError;
use crate::install::{Installer, Progress, Source};
use axum::Router;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use serde_json::{Map, Value, json};
use std::sync::Arc;

type S = State<Arc<AppState>>;
type Res = Result<axum::Json<Value>, ApiError>;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/extensions-admin", get(panel))
        .route("/extensions-admin/catalog", get(catalog))
        .route("/extensions-admin/catalogs", put(set_catalogs))
        .route("/extensions-admin/preview", post(preview))
        .route("/extensions-admin/install", post(install))
        .route("/extensions-admin/updates", post(check_updates))
        .route("/extensions-admin/{code}/update", post(update))
        .route("/extensions-admin/{code}/restore", post(restore))
        .route("/extensions-admin/{code}", delete(remove))
        // ---- aggiornamento di Kelbo stesso (release di GitHub) ----
        .route("/update", get(|State(s): S| async move { blocking(&s, |s| Ok(axum::Json(s.updater.info()))).await }).post(self_update))
        .route(
            "/update/check",
            post(|State(s): S| async move {
                blocking(&s, |s| {
                    s.updater.check();
                    emit_updates(&s);
                    Ok(axum::Json(s.updater.info()))
                })
                .await
            }),
        )
        .route(
            "/update/changelog",
            get(|State(s): S, RawQuery(q): RawQuery| async move {
                let tag = crate::routes::query(&q, "tag");
                blocking(&s, move |s| s.updater.changelog(&s.errors, tag.as_deref()).map(axum::Json)).await
            }),
        )
        .route("/update/rollback", post(self_rollback))
        .route(
            "/update/restart",
            post(|| async {
                // la risposta parte prima che Kelbo si fermi
                tokio::spawn(async {
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    crate::update::request_restart();
                });
                axum::Json(json!({ "restarting": true, "name": "kelbo" }))
            }),
        )
        // cosa si fermerebbe riavviando Kelbo (`running()` delle estensioni)
        .route(
            "/update/running",
            get(|State(s): S| async move {
                blocking(&s, |s| {
                    Ok(axum::Json(
                        json!({ "running": s.ext_call("running", json!([])) }),
                    ))
                })
                .await
            }),
        )
}

/// Il lavoro (git, file, node-host) fuori dai thread di tokio
async fn blocking<T: Send + 'static>(
    s: &Arc<AppState>,
    f: impl FnOnce(Arc<AppState>) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let st = s.clone();
    tokio::task::spawn_blocking(move || f(st))
        .await
        .map_err(|e| s.errors.internal(&e.to_string()))?
}

fn installer(s: &AppState) -> &Installer {
    &s.installer
}

fn settings(s: &AppState) -> Value {
    s.store
        .load()
        .ok()
        .and_then(|c| c.get("extensions").cloned())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn catalog_urls(s: &AppState) -> Vec<String> {
    crate::install::catalog_urls(settings(s).get("catalogs"))
}

/// Estensioni presenti (non i doppioni): codice → { version, source }
fn known(s: &AppState) -> Map<String, Value> {
    s.extensions
        .list()
        .into_iter()
        .filter(|e| e["duplicate"] != true)
        .map(|e| {
            (
                crate::js::string(e.get("code")),
                json!({ "version": e["version"], "source": e["source"] }),
            )
        })
        .collect()
}

/// Elenco delle installate (sorgente e tag, niente codice) in config.json, per l'export
pub fn sync_installed_list(s: &AppState) -> Result<(), ApiError> {
    let list: Vec<Value> = installer(s)
        .locked()
        .into_iter()
        .map(|(code, e)| {
            let mut o = Map::new();
            o.insert("code".into(), json!(code));
            o.insert("repo".into(), e["repo"].clone());
            if crate::js::truthy(e.get("path")) {
                o.insert("path".into(), e["path"].clone());
            }
            if crate::js::truthy(e.get("tag")) {
                o.insert("tag".into(), e["tag"].clone());
            }
            Value::Object(o)
        })
        .collect();
    s.store.update(|cfg| {
        let mut ext = cfg
            .get("extensions")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        ext.insert("installed".into(), Value::Array(list));
        cfg.insert("extensions".into(), Value::Object(ext));
        Ok(())
    })
}

/// All'avvio: indirizzi del repository ufficiale di prima riscritti, nel lock file e
/// nell'elenco delle installate di config.json
pub fn migrate_legacy(s: &AppState) {
    if let Err(e) = installer(s).migrate_legacy_repos() {
        eprintln!("[estensioni] indirizzi dei repository: {e}");
    }
    let list = settings(s)["installed"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let renamed = |x: &Value| {
        x.get("repo")
            .and_then(Value::as_str)
            .map(crate::install::renamed_repo)
    };
    if list
        .iter()
        .any(|x| renamed(x).is_some_and(|r| Some(r.as_str()) != x["repo"].as_str()))
    {
        let r = s.store.update(|cfg| {
            if let Some(items) = cfg
                .get_mut("extensions")
                .and_then(|e| e.get_mut("installed"))
                .and_then(Value::as_array_mut)
            {
                for x in items.iter_mut() {
                    if let Some(r) = renamed(x) {
                        x["repo"] = json!(r);
                    }
                }
            }
            Ok(())
        });
        if let Err(e) = r {
            eprintln!("[estensioni] indirizzi dei repository: {}", e.message);
        }
    }
}

/// Controllo degli aggiornamenti di tutte le installate; le pagine aperte aggiornano il numero
/// sul pulsante
pub fn run_check(s: &AppState) -> Value {
    let fresh = installer(s).check_updates(&s.errors, None);
    *installer(s).updates.lock().expect("aggiornamenti") = fresh.clone();
    // anche Kelbo stesso, come Kelbo 2 (un evento solo, con lo stato di tutti e due)
    s.updater.check();
    emit_updates(s);
    fresh
}

/// Dopo un'installazione, un aggiornamento o un ripristino: di nuovo solo quella, così il pannello
/// e il numero sul pulsante non propongono l'aggiornamento appena fatto
fn recheck(s: &AppState, code: &str) {
    let fresh = installer(s).check_updates(&s.errors, Some(&[code.to_string()]));
    let mut u = installer(s).updates.lock().expect("aggiornamenti");
    if !u["extensions"].is_object() {
        u["extensions"] = json!({});
    }
    let exts = u["extensions"].as_object_mut().expect("oggetto");
    match fresh["extensions"].get(code) {
        Some(v) => {
            exts.insert(code.to_string(), v.clone());
        }
        None => {
            exts.remove(code);
        }
    }
}

/// L'ultimo controllo confrontato con la versione installata adesso: se nel frattempo è cambiata
/// (aggiornata a mano, ripristinata) "disponibile" vale rispetto a questa
fn update_of(s: &AppState, code: &str, lock: Option<&Value>) -> Value {
    let u = installer(s).updates.lock().expect("aggiornamenti")["extensions"]
        .get(code)
        .cloned();
    let Some(u) = u else { return Value::Null };
    let Some(lock) = lock else { return u };
    if u["current"] == lock["version"] || crate::js::truthy(u.get("error")) {
        return u;
    }
    let (latest, version) = (
        crate::js::string(u.get("latest")),
        crate::js::string(lock.get("version")),
    );
    let newer = crate::js::truthy(u.get("latest"))
        && crate::semver::valid(&latest)
        && crate::semver::valid(&version)
        && crate::semver::compare_str(&latest, &version) == Some(std::cmp::Ordering::Greater);
    let mut o = u.as_object().cloned().unwrap_or_default();
    o.insert("current".into(), lock["version"].clone());
    o.insert("available".into(), json!(u["untagged"] != true && newer));
    o.insert("moved".into(), json!(false));
    o.insert("missing".into(), json!(false));
    Value::Object(o)
}

fn code_of(s: &AppState, code: &str) -> Result<(), ApiError> {
    if crate::install::code_ok(code) {
        Ok(())
    } else {
        Err(s.errors.simple(StatusCode::BAD_REQUEST, "ext_code_invalid"))
    }
}

fn param(k: &str, v: Value) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert(k.into(), v);
    m
}

// Tutto quello che serve al pannello Estensioni
async fn panel(State(s): S) -> Res {
    blocking(&s, |s| Ok(axum::Json(panel_data(&s)))).await
}

/// `core:updates` con lo stato: le pagine aggiornano il numero sul pulsante senza richieste
pub fn emit_updates(s: &AppState) {
    let data = json!({ "panel": panel_data(s), "update": s.updater.info() });
    let _ = s.events.emit("core", "updates", data);
}

/// Il corpo di `GET /extensions-admin`
fn panel_data(s: &AppState) -> Value {
    {
        let lock = installer(s).locked();
        let list = s.extensions.list();
        let present: Vec<String> = list
            .iter()
            .map(|e| crate::js::string(e.get("code")))
            .collect();
        let exts: Vec<Value> = list
            .into_iter()
            .map(|e| {
                let code = crate::js::string(e.get("code"));
                let installed = e["source"] == "installed";
                let mut o = e.as_object().cloned().unwrap_or_default();
                o.remove("dir");
                if installed && let Some(l) = lock.get(&code) {
                    o.insert(
                        "lock".into(),
                        json!({
                            "repo": l["repo"], "path": if crate::js::truthy(l.get("path")) { l["path"].clone() } else { Value::Null },
                            "tag": l.get("tag").cloned().unwrap_or(Value::Null), "commit": l.get("commit").cloned().unwrap_or(Value::Null),
                            "installedAt": l.get("installedAt").cloned().unwrap_or(Value::Null),
                            "previous": l.get("previous").and_then(|p| p.get("version")).filter(|v| crate::js::truthy(Some(v))).cloned().unwrap_or(Value::Null),
                        }),
                    );
                }
                o.insert("hasBackup".into(), json!(installed && installer(s).has_backup(&code)));
                o.insert(
                    "update".into(),
                    if installed { update_of(s, &code, lock.get(&code)) } else { Value::Null },
                );
                Value::Object(o)
            })
            .collect();
        // nell'elenco importato (export di un'altra macchina) ma non installate qui
        let pending: Vec<Value> = settings(s)["installed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|x| !present.contains(&crate::js::string(x.get("code"))))
            .cloned()
            .collect();
        json!({
            "coreVersion": crate::extensions::contract_version(),
            "extensions": exts,
            "pending": pending,
            "catalogs": catalog_urls(s),
            "updatesCheckedAt": installer(s).updates.lock().expect("aggiornamenti")["checkedAt"].clone(),
        })
    }
}

async fn catalog(State(s): S, RawQuery(q): RawQuery) -> Res {
    let refresh = crate::routes::query(&q, "refresh").is_some_and(|v| !v.is_empty());
    blocking(&s, move |s| {
        let data = installer(&s).catalogs(&catalog_urls(&s), refresh);
        let present = known(&s);
        let newer = |e: &Value| {
            let code = crate::js::string(e.get("code"));
            let Some(p) = present.get(&code) else {
                return false;
            };
            let (v, pv) = (
                crate::js::string(e.get("version")),
                crate::js::string(p.get("version")),
            );
            p["source"] == "installed"
                && crate::semver::valid(&v)
                && crate::semver::valid(&pv)
                && crate::semver::compare_str(&v, &pv) == Some(std::cmp::Ordering::Greater)
        };
        // il catalogo ha una versione più nuova di quella installata ma il controllo dei tag (una
        // volta al giorno) non la conosce ancora: lo si rifà subito, al massimo una volta al minuto
        let list = data["extensions"].as_array().cloned().unwrap_or_default();
        let stale = list.iter().any(|e| {
            newer(e)
                && installer(&s).updates.lock().expect("aggiornamenti")["extensions"]
                    [crate::js::string(e.get("code"))]["available"]
                    != true
        });
        if stale {
            let checked = installer(&s).updates.lock().expect("aggiornamenti")["checkedAt"].clone();
            let recent = checked.as_str().and_then(parse_iso).is_some_and(|t| {
                std::time::SystemTime::now()
                    .duration_since(t)
                    .is_ok_and(|d| d.as_secs() <= 60)
            });
            if !recent {
                run_check(&s);
            }
        }
        let updates = installer(&s).updates.lock().expect("aggiornamenti").clone();
        let exts: Vec<Value> = list
            .iter()
            .map(|e| {
                let code = crate::js::string(e.get("code"));
                let mut o = e.as_object().cloned().unwrap_or_default();
                o.insert(
                    "installed".into(),
                    present.get(&code).cloned().unwrap_or(Value::Null),
                );
                o.insert(
                    "update".into(),
                    if newer(e) {
                        updates["extensions"]
                            .get(&code)
                            .cloned()
                            .unwrap_or(Value::Null)
                    } else {
                        Value::Null
                    },
                );
                Value::Object(o)
            })
            .collect();
        let mut out = data.as_object().cloned().unwrap_or_default();
        out.insert("updatesCheckedAt".into(), updates["checkedAt"].clone());
        out.insert("extensions".into(), Value::Array(exts));
        Ok(axum::Json(Value::Object(out)))
    })
    .await
}

/// `2025-01-02T03:04:05.678Z` → istante (solo il formato di `toISOString()`)
fn parse_iso(s: &str) -> Option<std::time::SystemTime> {
    let b = s.as_bytes();
    if b.len() < 20 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (
        n(0..4)?,
        n(5..7)?,
        n(8..10)?,
        n(11..13)?,
        n(14..16)?,
        n(17..19)?,
    );
    // giorni dal 1970 (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86400 + h * 3600 + mi * 60 + se;
    u64::try_from(secs)
        .ok()
        .map(|s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s))
}

async fn set_catalogs(State(s): S, JsonBody(b): JsonBody) -> Res {
    blocking(&s, move |s| {
        let list = b.get("catalogs").cloned();
        let value = match &list {
            Some(Value::Array(a)) => Value::Array(
                a.iter()
                    .map(|u| crate::js::trim(&crate::js::string_of(u)).to_string())
                    .filter(|u| !u.is_empty())
                    .map(Value::String)
                    .collect(),
            ),
            other => other.clone().unwrap_or(Value::Null),
        };
        s.store.update(|cfg| {
            let mut ext = cfg
                .get("extensions")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            // `catalogs: undefined` (nessun campo) toglie la lista: torna quello ufficiale
            if list.is_some() {
                ext.insert("catalogs".into(), value);
            } else {
                ext.remove("catalogs");
            }
            cfg.insert("extensions".into(), Value::Object(ext));
            Ok(())
        })?;
        Ok(axum::Json(json!({ "catalogs": catalog_urls(&s) })))
    })
    .await
}

fn catalog_list(s: &AppState) -> Vec<Value> {
    installer(s).catalogs(&catalog_urls(s), false)["extensions"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

// { source, folder?, tag?, code? } oppure { code } di un catalogo → anteprima (staging)
async fn preview(State(s): S, JsonBody(b): JsonBody) -> Res {
    blocking(&s, move |s| {
        let text = |k: &str| {
            b.get(k)
                .filter(|v| crate::js::truthy(Some(v)))
                .map(crate::js::string_of)
        };
        let code = text("code");
        let src = match (
            b.get("source").filter(|v| crate::js::truthy(Some(v))),
            &code,
        ) {
            (None, Some(c)) => {
                let entry = catalog_list(&s)
                    .into_iter()
                    .find(|e| e["code"] == json!(c))
                    .ok_or_else(|| {
                        s.errors.error(
                            StatusCode::NOT_FOUND,
                            "ext_not_in_catalog",
                            param("code", json!(c)),
                        )
                    })?;
                Source::saved(
                    &crate::js::string(entry.get("repo")),
                    entry.get("path").and_then(Value::as_str),
                )
            }
            (src, _) => crate::install::parse_source(
                &s.errors,
                &src.map(crate::js::string_of).unwrap_or_default(),
                b.get("folder")
                    .filter(|v| !v.is_null())
                    .map(crate::js::string_of)
                    .as_deref(),
            )?,
        };
        let catalog = catalog_list(&s);
        installer(&s)
            .preview(
                &s.errors,
                src,
                text("tag").as_deref(),
                code.as_deref(),
                &known(&s),
                &catalog,
            )
            .map(axum::Json)
    })
    .await
}

// Aggiornamento: anteprima della versione più recente (o del tag indicato) dalla stessa sorgente
async fn update(State(s): S, Path(code): Path<String>, JsonBody(b): JsonBody) -> Res {
    code_of(&s, &code)?;
    blocking(&s, move |s| {
        let Some(lock) = installer(&s).locked().get(&code).cloned() else {
            return Err(s.errors.error(
                StatusCode::NOT_FOUND,
                "ext_not_installed",
                param("code", json!(code)),
            ));
        };
        let src = crate::install::update_source(&code, &lock);
        let tag = b
            .get("tag")
            .filter(|v| crate::js::truthy(Some(v)))
            .map(crate::js::string_of);
        installer(&s)
            .preview(&s.errors, src, tag.as_deref(), Some(&code), &known(&s), &[])
            .map(axum::Json)
    })
    .await
}

struct Sse(tokio::sync::mpsc::Sender<axum::body::Bytes>);

impl Sse {
    fn send(&self, name: &str, data: Value) {
        let _ = self.0.blocking_send(crate::events::sse_line(name, &data));
    }
}

impl Progress for Sse {
    fn step(&self, key: &str) {
        self.send("step", json!({ "key": key }));
    }
    fn log(&self, text: String) {
        self.send("log", json!(text));
    }
}

fn error_event(e: &ApiError) -> Value {
    if e.code.is_empty() {
        json!({ "error": e.message })
    } else {
        json!({ "error": e.message, "code": e.code, "params": e.params })
    }
}

/// Aggiornamento (o ritorno indietro) di Kelbo con l'avanzamento in streaming, come Kelbo 2
fn self_stream(s: Arc<AppState>, rollback: bool, tag: Option<String>) -> Response {
    let (tx, rx) = tokio::sync::mpsc::channel(256);
    tokio::task::spawn_blocking(move || {
        let sse = Sse(tx);
        let step =
            |key: &str, params: Value| sse.send("step", json!({ "key": key, "params": params }));
        let r = if rollback {
            s.updater.rollback(&s.errors, &step)
        } else {
            s.updater.update(&s.errors, tag.as_deref(), &step, &|t| {
                sse.send("log", json!(t))
            })
        };
        match r {
            Ok(done) => {
                emit_updates(&s);
                sse.send("done", done)
            }
            Err(e) => sse.send("error", error_event(&e)),
        }
    });
    let mut res = crate::events::sse_response(rx);
    *res.status_mut() = StatusCode::OK;
    res.into_response()
}

async fn self_update(State(s): S, JsonBody(b): JsonBody) -> Response {
    let tag = b
        .get("tag")
        .filter(|v| crate::js::truthy(Some(v)))
        .map(crate::js::string_of);
    self_stream(s, false, tag)
}

async fn self_rollback(State(s): S) -> Response {
    self_stream(s, true, None)
}

// Installazione dell'anteprima { id }, con l'avanzamento in streaming; poi caricata a caldo
async fn install(State(s): S, JsonBody(b): JsonBody) -> Response {
    let (tx, rx) = tokio::sync::mpsc::channel(256);
    let id = b
        .get("id")
        .filter(|v| crate::js::truthy(Some(v)))
        .map(crate::js::string_of)
        .unwrap_or_default();
    let st = s.clone();
    tokio::task::spawn_blocking(move || {
        let sse = Sse(tx);
        let r = (|| {
            let builtin = |code: &str| -> Result<(), ApiError> {
                if known(&st)
                    .get(code)
                    .is_some_and(|k| k["source"] == "builtin")
                {
                    return Err(st.errors.error(
                        StatusCode::CONFLICT,
                        "ext_builtin_exists",
                        param("code", json!(code)),
                    ));
                }
                Ok(())
            };
            let result = installer(&st).install(&st.errors, &id, &sse, &builtin)?;
            sync_installed_list(&st)?;
            sse.step("load");
            let code = crate::js::string(result.get("code"));
            st.ensure_host();
            let loaded = crate::routes::reload_result(st.extensions.reload(&code));
            recheck(&st, &code);
            let e = st.extensions.get(&code);
            let mut done = result.as_object().cloned().unwrap_or_default();
            done.extend(loaded.as_object().cloned().unwrap_or_default());
            done.insert(
                "state".into(),
                e.as_ref().map(|e| json!(e.state)).unwrap_or(Value::Null),
            );
            done.insert(
                "error".into(),
                e.and_then(|e| e.error)
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            );
            Ok::<_, ApiError>(Value::Object(done))
        })();
        match r {
            Ok(done) => sse.send("done", done),
            Err(e) => sse.send("error", error_event(&e)),
        }
    });
    let mut res = crate::events::sse_response(rx);
    *res.status_mut() = StatusCode::OK;
    res.into_response()
}

async fn restore(State(s): S, Path(code): Path<String>) -> Res {
    code_of(&s, &code)?;
    blocking(&s, move |s| {
        installer(&s).restore(&s.errors, &code)?;
        sync_installed_list(&s)?;
        s.ensure_host();
        let r = crate::routes::reload_result(s.extensions.reload(&code));
        recheck(&s, &code);
        Ok(axum::Json(r))
    })
    .await
}

async fn remove(State(s): S, Path(code): Path<String>) -> Res {
    code_of(&s, &code)?;
    blocking(&s, move |s| {
        let list = s.extensions.list();
        let ext = list
            .iter()
            .find(|e| e["code"] == json!(code) && e["source"] == "installed");
        let Some(ext) = ext else {
            let exists = s.extensions.get(&code).is_some();
            return Err(s.errors.error(
                if exists {
                    StatusCode::BAD_REQUEST
                } else {
                    StatusCode::NOT_FOUND
                },
                if exists {
                    "ext_builtin"
                } else {
                    "ext_not_installed"
                },
                param("code", json!(code)),
            ));
        };
        if ext["reloadable"] == false {
            return Err(s.errors.error(
                StatusCode::CONFLICT,
                "ext_restart_required",
                param("code", json!(code)),
            ));
        }
        installer(&s).remove(&s.errors, &code)?;
        sync_installed_list(&s)?;
        Ok(axum::Json(crate::routes::reload_result(
            s.extensions.reload(&code),
        )))
    })
    .await
}

async fn check_updates(State(s): S) -> Res {
    blocking(&s, |s| Ok(axum::Json(run_check(&s)))).await
}
