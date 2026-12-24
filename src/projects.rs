//! Progetti (cartelle sul disco usate da npm, git, env…) e cartelle della sidebar che li
//! raggruppano, sezioni "projects" e "projectFolders" (del core), come `lib/projects.js` di
//! Kelbo 2. Un solo livello: le cartelle contengono solo progetti, un progetto senza cartella
//! sta nella radice. I tratti dichiarati dalle estensioni si aggiungono con M3.

use crate::config::{Section, Store, pick};
use crate::errors::ApiError;
use crate::js;
use axum::http::StatusCode;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PROJECT_FIELDS: [&str; 5] = ["id", "label", "path", "folder", "traits"];
const FOLDER_FIELDS: [&str; 2] = ["id", "label"];
const MAX_TRAITS: usize = 30;
const MAX_SCAN: usize = 500;
const DETECT_TTL: Duration = Duration::from_secs(3);

fn params(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

/// Id di un progetto o di una cartella: `[A-Za-z0-9_-]{1,64}`
fn valid_key(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::String(s)) if !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
}

/// Tratto: `[a-z][a-z0-9-]{0,39}`
pub fn valid_trait(t: &str) -> bool {
    let b = t.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || *x == b'-')
}

fn valid_overrides(t: &Value) -> bool {
    let Value::Object(o) = t else { return false };
    o.keys().all(|k| k == "add" || k == "remove")
        && ["add", "remove"].iter().all(|k| match o.get(*k) {
            None => true,
            Some(Value::Array(l)) => {
                l.len() <= MAX_TRAITS && l.iter().all(|x| x.as_str().is_some_and(valid_trait))
            }
            _ => false,
        })
}

/// `path.isAbsolute()` del sistema (su Windows anche `\x` e `/x`, come Node)
pub fn is_absolute(p: &str) -> bool {
    if cfg!(windows) {
        let b = p.as_bytes();
        p.starts_with('/')
            || p.starts_with('\\')
            || (b.len() >= 3
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && (b[2] == b'\\' || b[2] == b'/'))
    } else {
        p.starts_with('/')
    }
}

/// `path.resolve()` di un percorso assoluto: `.` e `..` risolti, niente separatori in fondo
pub fn resolve(p: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in Path::new(p).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_dir(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_dir())
}

fn exists(p: &Path) -> bool {
    std::fs::metadata(p).is_ok()
}

fn unique_ids(list: &[Value], error: &str, ctx: &crate::config::Ctx) -> Result<(), ApiError> {
    let mut seen = Vec::new();
    for x in list {
        let id = x.get("id");
        if seen.contains(&id) {
            return Err(ctx
                .errors
                .config(error, params(&[("id", Value::String(js::string(id)))])));
        }
        seen.push(id);
    }
    Ok(())
}

fn normalize_list(fields: &'static [&'static str]) -> impl Fn(Value) -> Value + Send + Sync {
    move |v| match v {
        Value::Array(l) => Value::Array(
            l.iter()
                .map(|x| Value::Object(pick(if x.is_null() { &Value::Null } else { x }, fields)))
                .collect(),
        ),
        other => other,
    }
}

pub fn folders_section() -> Section {
    Section::core()
        .empty(json!([]))
        .id_field("id")
        .normalize(normalize_list(&FOLDER_FIELDS))
        .validate(|v, _, ctx| {
            let Value::Array(list) = v else {
                return Err(ctx.errors.config(
                    "not_a_list",
                    params(&[("section", json!("projectFolders"))]),
                ));
            };
            for f in list {
                if !f.is_object() || !valid_key(f.get("id")) {
                    return Err(ctx.errors.config(
                        "folder_id",
                        params(&[(
                            "id",
                            Value::String(
                                f.get("id")
                                    .filter(|v| !v.is_null())
                                    .map(js::string_of)
                                    .unwrap_or_default(),
                            ),
                        )]),
                    ));
                }
                if !js::is_text(f.get("label"), 100) {
                    return Err(ctx
                        .errors
                        .config("folder_label", params(&[("id", f["id"].clone())])));
                }
            }
            unique_ids(list, "duplicate_folder", ctx)
        })
}

pub fn projects_section() -> Section {
    Section::core()
        .empty(json!([]))
        .id_field("id")
        .normalize(normalize_list(&PROJECT_FIELDS))
        .validate(|v, cfg, ctx| {
            let Value::Array(list) = v else {
                return Err(ctx
                    .errors
                    .config("not_a_list", params(&[("section", json!("projects"))])));
            };
            let folders: Vec<Option<&Value>> = cfg
                .get("projectFolders")
                .and_then(Value::as_array)
                .map(|l| l.iter().map(|f| f.get("id")).collect())
                .unwrap_or_default();
            for p in list {
                if !p.is_object() {
                    return Err(ctx.errors.config("project_invalid", Map::new()));
                }
                let id = Value::String(
                    p.get("id")
                        .filter(|v| !v.is_null())
                        .map(js::string_of)
                        .unwrap_or_default(),
                );
                let bad = |n: &str| ctx.errors.config(n, params(&[("id", id.clone())]));
                if !valid_key(p.get("id")) {
                    return Err(bad("project_id"));
                }
                if !js::is_text(p.get("label"), 200) {
                    return Err(bad("project_label"));
                }
                if !js::is_text(p.get("path"), 1024) || !p["path"].as_str().is_some_and(is_absolute)
                {
                    return Err(bad("project_path"));
                }
                if let Some(folder) = p.get("folder")
                    && !folders.contains(&Some(folder))
                {
                    return Err(ctx.errors.config(
                        "project_folder",
                        params(&[
                            ("id", p["id"].clone()),
                            ("folder", Value::String(js::string_of(folder))),
                        ]),
                    ));
                }
                if p.get("traits").is_some_and(|t| !valid_overrides(t)) {
                    return Err(bad("project_traits"));
                }
            }
            unique_ids(list, "duplicate_project", ctx)
        })
}

// ---- tratti: caratteristiche rilevate nella cartella del progetto ----

// .git qui o in una cartella superiore (un progetto dentro un monorepo)
fn inside_git(dir: &Path) -> bool {
    resolve(&dir.to_string_lossy())
        .ancestors()
        .any(|d| exists(&d.join(".git")))
}

fn has_env(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|rd| {
        rd.filter_map(|e| e.ok()).any(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n == ".env" || n.strip_prefix(".env.").is_some_and(|r| !r.is_empty())
        })
    })
}

const CORE_TRAITS: [(&str, &str); 3] = [("git", "Git"), ("node", "Node.js"), ("env", ".env")];

/// Rilevatore di un tratto fornito dal backend dell'estensione
pub type DetectFn = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// Tratto portato da un'estensione attiva (manifest "projectTraits")
#[derive(Clone)]
pub struct ExtTrait {
    pub id: String,
    pub label: Value,
    pub source: String,
    pub files: Vec<String>,
    pub dependencies: Vec<String>,
    /// "detect": l'ultima parola al backend (`detectTrait(id, cartella)`)
    pub detect: Option<DetectFn>,
}

type TraitSource = Arc<dyn Fn() -> Vec<ExtTrait> + Send + Sync>;

/// Rilevamento dei tratti, in cache qualche secondo (le liste si chiedono spesso)
#[derive(Default)]
pub struct Traits {
    cache: Mutex<HashMap<PathBuf, (Instant, Vec<String>)>>,
    source: std::sync::RwLock<Option<TraitSource>>,
}

fn package_deps(dir: &Path) -> HashSet<String> {
    let Ok(text) = std::fs::read_to_string(dir.join("package.json")) else {
        return HashSet::new();
    };
    let Ok(pkg) = serde_json::from_str::<Value>(&text) else {
        return HashSet::new();
    };
    ["dependencies", "devDependencies", "peerDependencies"]
        .iter()
        .filter_map(|k| pkg.get(*k)?.as_object())
        .flat_map(|o| o.keys().cloned())
        .collect()
}

impl Traits {
    /// Chi fornisce i tratti delle estensioni attive (letti a ogni rilevamento)
    pub fn set_source(&self, f: TraitSource) {
        *self.source.write().expect("tratti") = Some(f);
    }

    fn ext_traits(&self) -> Vec<ExtTrait> {
        let src = self.source.read().expect("tratti").clone();
        let mut out: Vec<ExtTrait> = Vec::new();
        for t in src.map(|f| f()).unwrap_or_default() {
            // a parità di id vince chi c'era prima (i tratti del core per primi)
            if CORE_TRAITS.iter().any(|(id, _)| *id == t.id) || out.iter().any(|x| x.id == t.id) {
                continue;
            }
            out.push(t);
        }
        out
    }

    /// Tratti conosciuti `[{ id, label, source }]`
    pub fn known(&self) -> Value {
        let mut list: Vec<Value> = CORE_TRAITS
            .iter()
            .map(|(id, label)| json!({ "id": id, "label": label, "source": "core" }))
            .collect();
        for t in self.ext_traits() {
            list.push(json!({ "id": t.id, "label": t.label, "source": t.source }));
        }
        Value::Array(list)
    }

    pub fn forget(&self, dir: &Path) {
        self.cache.lock().expect("cache").remove(dir);
    }

    pub fn detect(&self, dir: &Path) -> Vec<String> {
        if let Some((at, t)) = self.cache.lock().expect("cache").get(dir)
            && at.elapsed() < DETECT_TTL
        {
            return t.clone();
        }
        let mut traits = Vec::new();
        if is_dir(dir) {
            if inside_git(dir) {
                traits.push("git".to_string());
            }
            if exists(&dir.join("package.json")) {
                traits.push("node".to_string());
            }
            if has_env(dir) {
                traits.push("env".to_string());
            }
            let mut deps: Option<HashSet<String>> = None;
            for t in self.ext_traits() {
                if traits.contains(&t.id) {
                    continue;
                }
                let hints = !t.files.is_empty() || !t.dependencies.is_empty();
                let by_file = t.files.iter().any(|f| exists(&dir.join(f)));
                let by_dep = !by_file
                    && !t.dependencies.is_empty()
                    && t.dependencies
                        .iter()
                        .any(|d| deps.get_or_insert_with(|| package_deps(dir)).contains(d));
                // file e dipendenze, se dichiarati, sono il filtro veloce; detect (backend) conferma
                if hints && !by_file && !by_dep {
                    continue;
                }
                match &t.detect {
                    Some(f) => {
                        if !f(dir) {
                            continue;
                        }
                    }
                    None if !hints => continue,
                    None => {}
                }
                traits.push(t.id);
            }
        }
        self.cache
            .lock()
            .expect("cache")
            .insert(dir.to_path_buf(), (Instant::now(), traits.clone()));
        traits
    }

    /// Effettivi: rilevati, più quelli forzati, meno quelli tolti
    pub fn active(&self, p: &Value) -> Vec<String> {
        let found = self.detect(Path::new(p["path"].as_str().unwrap_or("")));
        let list = |k: &str| -> Vec<String> {
            p.get("traits")
                .and_then(|t| t.get(k))
                .and_then(Value::as_array)
                .map(|l| {
                    l.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        let remove: HashSet<String> = list("remove").into_iter().collect();
        let mut out: Vec<String> = Vec::new();
        for t in found.into_iter().chain(list("add")) {
            if !out.contains(&t) {
                out.push(t);
            }
        }
        out.retain(|t| !remove.contains(t));
        out
    }

    /// Progetto con i dati calcolati per l'interfaccia
    pub fn describe(&self, p: &Value) -> Value {
        let mut out = p.as_object().cloned().unwrap_or_default();
        let path = Path::new(p["path"].as_str().unwrap_or(""));
        out.insert("traitsFound".into(), json!(self.detect(path)));
        out.insert("traitsActive".into(), json!(self.active(p)));
        out.insert("missing".into(), json!(!is_dir(path)));
        Value::Object(out)
    }
}

// ---- lettura ----

fn list_of(cfg: &Map<String, Value>, key: &str) -> Vec<Value> {
    cfg.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub fn list(store: &Store) -> Result<Vec<Value>, ApiError> {
    Ok(list_of(&store.load()?, "projects"))
}

pub fn get(store: &Store, id: &str) -> Result<Option<Value>, ApiError> {
    Ok(list(store)?
        .into_iter()
        .find(|p| p.get("id").and_then(Value::as_str) == Some(id)))
}

pub fn folders(store: &Store) -> Result<Vec<Value>, ApiError> {
    Ok(list_of(&store.load()?, "projectFolders"))
}

// ---- modifica ----

enum Folder {
    Unchanged,
    Root,
    Id(Value),
}

// folder: id di una cartella, oppure ''/null per la radice
fn folder_field(
    store: &Store,
    cfg: &Map<String, Value>,
    folder: Option<&Value>,
) -> Result<Folder, ApiError> {
    match folder {
        None => Ok(Folder::Unchanged),
        Some(Value::Null) => Ok(Folder::Root),
        Some(Value::String(s)) if s.is_empty() => Ok(Folder::Root),
        Some(f) => {
            if list_of(cfg, "projectFolders")
                .iter()
                .any(|x| x.get("id") == Some(f))
            {
                Ok(Folder::Id(f.clone()))
            } else {
                Err(store.errors.error(
                    StatusCode::BAD_REQUEST,
                    "folder_unknown",
                    params(&[("folder", Value::String(js::string_of(f)))]),
                ))
            }
        }
    }
}

// Tratti forzati: { add, remove } senza doppioni né tratti in entrambe; vuoto → None
fn traits_field(store: &Store, traits: Option<&Value>) -> Result<Option<Value>, ApiError> {
    let t = match traits {
        None | Some(Value::Null) => return Ok(None),
        Some(t) => t,
    };
    if !valid_overrides(t) {
        return Err(store
            .errors
            .simple(StatusCode::BAD_REQUEST, "project_traits_invalid"));
    }
    let uniq = |k: &str| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for x in t
            .get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !out.iter().any(|y| y == x) {
                out.push(x.to_string());
            }
        }
        out
    };
    let add = uniq("add");
    let remove: Vec<String> = uniq("remove")
        .into_iter()
        .filter(|r| !add.contains(r))
        .collect();
    if add.is_empty() && remove.is_empty() {
        return Ok(None);
    }
    let mut out = Map::new();
    if !add.is_empty() {
        out.insert("add".into(), json!(add));
    }
    if !remove.is_empty() {
        out.insert("remove".into(), json!(remove));
    }
    Ok(Some(Value::Object(out)))
}

fn check_path(store: &Store, p: Option<&Value>) -> Result<(), ApiError> {
    let Some(Value::String(s)) = p.filter(|v| v.as_str().is_some_and(is_absolute)) else {
        return Err(store
            .errors
            .simple(StatusCode::BAD_REQUEST, "path_absolute"));
    };
    if !exists(Path::new(s)) {
        return Err(store.errors.error(
            StatusCode::BAD_REQUEST,
            "path_not_found",
            params(&[("path", json!(s))]),
        ));
    }
    Ok(())
}

pub fn create_project(store: &Store, body: &Value) -> Result<Value, ApiError> {
    let (id, label, path) = (body.get("id"), body.get("label"), body.get("path"));
    if !js::truthy(id) || !js::truthy(label) || !js::truthy(path) {
        return Err(store
            .errors
            .simple(StatusCode::BAD_REQUEST, "project_fields"));
    }
    store.update(|cfg| {
        if list_of(cfg, "projects").iter().any(|p| p.get("id") == id) {
            return Err(store.errors.error(
                StatusCode::CONFLICT,
                "project_exists",
                params(&[("id", Value::String(js::string(id)))]),
            ));
        }
        check_path(store, path)?;
        let folder = folder_field(store, cfg, body.get("folder"))?;
        let traits = traits_field(store, body.get("traits"))?;
        let mut p = Map::new();
        p.insert("id".into(), id.cloned().unwrap_or_default());
        p.insert("label".into(), label.cloned().unwrap_or_default());
        p.insert("path".into(), path.cloned().unwrap_or_default());
        if let Folder::Id(f) = folder {
            p.insert("folder".into(), f);
        }
        if let Some(t) = traits {
            p.insert("traits".into(), t);
        }
        let p = Value::Object(p);
        push(cfg, "projects", p.clone());
        Ok(p)
    })
}

fn push(cfg: &mut Map<String, Value>, key: &str, v: Value) {
    let mut l = list_of(cfg, key);
    l.push(v);
    cfg.insert(key.into(), Value::Array(l));
}

/// Solo nome, percorso, tratti e cartella: l'id non cambia
pub fn update_project(store: &Store, id: &str, body: &Value) -> Result<Value, ApiError> {
    store.update(|cfg| {
        let folder = folder_field(store, cfg, body.get("folder"));
        let mut list = list_of(cfg, "projects");
        let Some(p) = list
            .iter_mut()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(id))
            .and_then(Value::as_object_mut)
        else {
            return Err(store.errors.error(
                StatusCode::NOT_FOUND,
                "project_not_found",
                params(&[("id", json!(id))]),
            ));
        };
        if body.get("path").is_some() {
            check_path(store, body.get("path"))?;
        }
        p.extend(pick(body, &["label", "path"]));
        if body.get("traits").is_some() {
            match traits_field(store, body.get("traits"))? {
                Some(t) => {
                    p.insert("traits".into(), t);
                }
                None => {
                    p.shift_remove("traits");
                }
            }
        }
        match folder? {
            Folder::Root => {
                p.shift_remove("folder");
            }
            Folder::Id(f) => {
                p.insert("folder".into(), f);
            }
            Folder::Unchanged => {}
        }
        let out = Value::Object(p.clone());
        cfg.insert("projects".into(), Value::Array(list));
        Ok(out)
    })
}

pub fn delete_project(store: &Store, id: &str) -> Result<(), ApiError> {
    store.update(|cfg| {
        let list: Vec<Value> = list_of(cfg, "projects")
            .into_iter()
            .filter(|p| p.get("id").and_then(Value::as_str) != Some(id))
            .collect();
        cfg.insert("projects".into(), Value::Array(list));
        Ok(())
    })
}

fn folder_label(store: &Store, body: &Value) -> Result<String, ApiError> {
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .map(|s| js::trim(s).to_string())
        .unwrap_or_default();
    if !js::is_text(Some(&Value::String(label.clone())), 100) {
        return Err(store
            .errors
            .simple(StatusCode::BAD_REQUEST, "folder_label_required"));
    }
    Ok(label)
}

pub fn create_folder(store: &Store, body: &Value) -> Result<Value, ApiError> {
    let id = format!("f{:08x}", rand::random::<u32>());
    let label = folder_label(store, body)?;
    store.update(|cfg| {
        let f = json!({ "id": id, "label": label });
        push(cfg, "projectFolders", f.clone());
        Ok(f)
    })
}

pub fn update_folder(store: &Store, id: &str, body: &Value) -> Result<Value, ApiError> {
    store.update(|cfg| {
        let mut list = list_of(cfg, "projectFolders");
        let Some(f) = list
            .iter_mut()
            .find(|f| f.get("id").and_then(Value::as_str) == Some(id))
        else {
            return Err(store.errors.error(
                StatusCode::NOT_FOUND,
                "folder_unknown",
                params(&[("folder", json!(id))]),
            ));
        };
        f["label"] = Value::String(folder_label(store, body)?);
        let out = f.clone();
        cfg.insert("projectFolders".into(), Value::Array(list));
        Ok(out)
    })
}

/// I progetti della cartella tornano nella radice (stessa scrittura)
pub fn delete_folder(store: &Store, id: &str) -> Result<(), ApiError> {
    store.update(|cfg| {
        let folders: Vec<Value> = list_of(cfg, "projectFolders")
            .into_iter()
            .filter(|f| f.get("id").and_then(Value::as_str) != Some(id))
            .collect();
        let projects: Vec<Value> = list_of(cfg, "projects")
            .into_iter()
            .map(|mut p| {
                if p.get("folder").and_then(Value::as_str) == Some(id)
                    && let Some(o) = p.as_object_mut()
                {
                    o.shift_remove("folder");
                }
                p
            })
            .collect();
        cfg.insert("projectFolders".into(), Value::Array(folders));
        cfg.insert("projects".into(), Value::Array(projects));
        Ok(())
    })
}

// ---- import da una cartella ----

/// Nome proposto: "name" di package.json, altrimenti il nome della cartella
fn label_for(dir: &Path) -> String {
    if let Ok(t) = std::fs::read_to_string(dir.join("package.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&t)
        && let Some(name) = v.get("name").and_then(Value::as_str)
        && !js::trim(name).is_empty()
        && js::len(name) <= 100
    {
        return js::trim(name).to_string();
    }
    base_name(dir)
}

fn base_name(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// Id libero ricavato dal nome della cartella (come freeId di Kelbo 2)
fn free_id(base: &str, taken: &mut HashSet<String>) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut slug = String::new();
    let mut in_bad = false;
    for c in base.nfkd() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            slug.push(c);
            in_bad = false;
        } else if !in_bad {
            slug.push('-');
            in_bad = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    // solo ASCII a questo punto: 50 caratteri = 50 unità UTF-16, come slice(0, 50)
    let mut slug: String = trimmed.chars().take(50).collect();
    if slug.is_empty() {
        slug = "project".into();
    }
    let mut id = slug.clone();
    let mut n = 2;
    while taken.contains(&id) {
        id = format!("{slug}-{n}");
        n += 1;
    }
    taken.insert(id.clone());
    id
}

/// La cartella e le sue sottocartelle (un livello, non nascoste, senza node_modules) con almeno un
/// tratto conosciuto: `{ path, candidates: [{ path, name, label, traits, added }] }`
pub fn scan(store: &Store, traits: &Traits, dir: Option<&Value>) -> Result<Value, ApiError> {
    let Some(dir) = dir.and_then(Value::as_str).filter(|d| is_absolute(d)) else {
        return Err(store
            .errors
            .simple(StatusCode::BAD_REQUEST, "path_absolute"));
    };
    let root = Path::new(dir);
    if !is_dir(root) {
        return Err(store.errors.error(
            StatusCode::BAD_REQUEST,
            "path_not_found",
            params(&[("path", json!(dir))]),
        ));
    }
    let entries = std::fs::read_dir(root).map_err(|e| {
        store.errors.error(
            StatusCode::BAD_REQUEST,
            "path_unreadable",
            params(&[("path", json!(dir)), ("error", json!(e.to_string()))]),
        )
    })?;
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && n != "node_modules")
        .collect();
    // come localeCompare: senza distinguere le maiuscole, a parità l'ordine dei caratteri
    names.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    let existing: HashSet<PathBuf> = list(store)?
        .iter()
        .filter_map(|p| p["path"].as_str().map(resolve))
        .collect();
    let mut candidates = Vec::new();
    let dirs = std::iter::once(root.to_path_buf())
        .chain(names.iter().take(MAX_SCAN).map(|n| root.join(n)));
    for d in dirs {
        traits.forget(&d);
        let found = traits.detect(&d);
        // la cartella stessa solo se è un progetto di suo (non basta essere dentro un repository)
        if found.is_empty()
            || (d == root && found.iter().all(|t| t == "git") && !exists(&d.join(".git")))
        {
            continue;
        }
        let added = existing.contains(&resolve(&d.to_string_lossy()));
        candidates.push(json!({ "path": d.to_string_lossy(), "name": base_name(&d), "label": label_for(&d), "traits": found, "added": added }));
    }
    Ok(json!({ "path": dir, "candidates": candidates }))
}

/// `{ paths: [...], folder? }` → `{ added: [progetti], skipped: [{ path, reason }] }`, in una scrittura
pub fn import(store: &Store, body: &Value) -> Result<Value, ApiError> {
    let paths = match body.get("paths") {
        Some(Value::Array(p)) if !p.is_empty() && p.len() <= MAX_SCAN => p.clone(),
        _ => return Err(store.errors.simple(StatusCode::BAD_REQUEST, "import_paths")),
    };
    store.update(|cfg| {
        let target = folder_field(store, cfg, body.get("folder"))?;
        let projects = list_of(cfg, "projects");
        let mut taken: HashSet<String> = projects
            .iter()
            .filter_map(|p| p["id"].as_str().map(str::to_string))
            .collect();
        let mut existing: HashSet<PathBuf> = projects
            .iter()
            .filter_map(|p| p["path"].as_str().map(resolve))
            .collect();
        let (mut added, mut skipped) = (Vec::new(), Vec::new());
        for raw in &paths {
            let Some(s) = raw
                .as_str()
                .filter(|s| is_absolute(s) && is_dir(Path::new(s)))
            else {
                skipped.push(json!({ "path": js::string_of(raw), "reason": "not_found" }));
                continue;
            };
            let dir = resolve(s);
            let shown = dir.to_string_lossy().into_owned();
            if !existing.insert(dir.clone()) {
                skipped.push(json!({ "path": shown, "reason": "exists" }));
                continue;
            }
            let mut p = Map::new();
            p.insert("id".into(), json!(free_id(&base_name(&dir), &mut taken)));
            p.insert("label".into(), json!(label_for(&dir)));
            p.insert("path".into(), json!(shown));
            if let Folder::Id(f) = &target {
                p.insert("folder".into(), f.clone());
            }
            added.push(Value::Object(p));
        }
        if !added.is_empty() {
            let mut all = projects;
            all.extend(added.iter().cloned());
            cfg.insert("projects".into(), Value::Array(all));
        }
        Ok(json!({ "added": added, "skipped": skipped }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_dal_nome() {
        let mut taken = HashSet::new();
        assert_eq!(free_id("Città Nuova", &mut taken), "Citta-Nuova");
        assert_eq!(free_id("Città Nuova", &mut taken), "Citta-Nuova-2");
        assert_eq!(free_id("日本", &mut taken), "project");
        assert_eq!(free_id("--a__b--", &mut taken), "a__b");
    }

    #[test]
    fn percorsi() {
        assert_eq!(resolve("/a/b/../c/./"), PathBuf::from("/a/c"));
        assert!(is_absolute("/x") && !is_absolute("x/y"));
        assert!(valid_trait("node") && !valid_trait("Node") && !valid_trait("1a"));
    }
}
