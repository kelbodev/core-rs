//! Estensioni: lettura dei manifest dalle cartelle (incluse e installate), dipendenze, add-on,
//! stati e avvio in ordine, come `loadExtensions` di `lib/extensions.js` di Kelbo 2. I backend
//! JavaScript li avvia `node-host` (vedi `Backend`); qui restano le regole, uguali per tutte.

use crate::config::{Section, Store};
use crate::errors::Errors;
use crate::{i18n, js, manifest, semver};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// Versione del contratto delle estensioni: quella di Kelbo 2 di cui Kelbo 3 implementa
/// `docs/EXTENSIONS.md` (`KELBO2_SOURCE`). Il campo "kelbo" dei manifest si controlla con questa.
pub fn contract_version() -> &'static str {
    static V: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        include_str!("../KELBO2_SOURCE")
            .lines()
            .find_map(|l| l.strip_prefix("version: "))
            .unwrap_or("2.0.0")
            .trim()
            .to_string()
    })
}

/// Il range e la versione con cui si controlla un manifest: `kelbo3` (le estensioni solo per
/// Kelbo 3, eseguibili in Rust) rispetto alla versione di Kelbo 3; altrimenti `kelbo` rispetto al
/// contratto (le estensioni scritte per 2.x). Kelbo 2 legge solo `kelbo`, che per quelle solo per
/// Kelbo 3 è un range che non soddisfa (`>=3`), e resta all'ultima versione JavaScript.
pub fn requirement(manifest: &Value) -> (String, &'static str) {
    match manifest.get("kelbo3").and_then(Value::as_str) {
        Some(r) => (r.to_string(), env!("CARGO_PKG_VERSION")),
        None => (js::string(manifest.get("kelbo")), contract_version()),
    }
}

/// Il manifest va bene per questo Kelbo (`requirement`)
pub fn compatible(manifest: &Value) -> bool {
    let (range, version) = requirement(manifest);
    semver::satisfies(version, &range)
}

/// Chi avvia i backend (node-host per quelli JavaScript)
pub trait Backend: Send + Sync {
    /// Avvia il backend; `Ok` con quello che ha dichiarato (sezioni di config con le loro regole)
    fn start(&self, ext: &Ext) -> Result<Started, String>;
    fn stop(&self, code: &str);
    /// l'estensione avviata è ancora accesa (servizi e provider solo di quelle attive)
    fn state(&self, _code: &str, _ok: bool) {}
}

/// Quello che un backend avviato ha portato
#[derive(Clone, Default)]
pub struct Started {
    /// regole delle sezioni di config (`instance.config[key]`)
    pub sections: HashMap<String, Section>,
    /// ha `projectLinks()`, `running()`, `detectTrait()`
    pub has: HashSet<String>,
}

#[derive(Clone)]
pub struct Ext {
    pub dir: PathBuf,
    pub source: String,
    pub manifest: Value,
    pub state: String,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub duplicate: bool,
    pub incompatible: bool,
    pub started: bool,
    pub load_id: u64,
    pub i18n: Vec<String>,
    pub backend: Option<Started>,
}

impl Ext {
    pub fn code(&self) -> &str {
        self.manifest["code"].as_str().unwrap_or_default()
    }
    fn deps(&self) -> Vec<(String, bool)> {
        self.manifest["dependencies"]
            .as_array()
            .map(|l| {
                l.iter()
                    .map(|d| (js::string(d.get("code")), d["required"] == true))
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn config_keys(&self) -> Vec<String> {
        self.manifest["config"]
            .as_array()
            .map(|l| l.iter().map(js::string_of).collect())
            .unwrap_or_default()
    }
    /// accesa e avviata
    pub fn usable(&self) -> bool {
        self.started && self.state != "disabled" && self.state != "off"
    }
}

/// Avvisi ed errori di stato: il testo nella lingua sorgente e, per testo, codice e parametri
/// con cui il browser lo traduce
#[derive(Default)]
struct Notes(Mutex<HashMap<String, Note>>);

/// codice traducibile e parametri di una nota
type Note = (String, Map<String, Value>);

pub struct Extensions {
    pub dirs: Vec<(PathBuf, String)>,
    store: Arc<Store>,
    errors: Errors,
    notes: Notes,
    backend: RwLock<Option<Arc<dyn Backend>>>,
    /// perché i backend non possono partire (Node.js mancante…)
    unavailable: RwLock<String>,
    inner: Mutex<Inner>,
    /// copia dell'elenco per chi legge mentre un'estensione si avvia (tratti, rotte)
    snapshot: RwLock<Arc<Vec<Ext>>>,
    /// backend in Rust avviati, per codice (`crate::native`)
    native: RwLock<HashMap<String, crate::native::Running>>,
    /// lo stato dell'applicazione, per il ctx delle estensioni native
    app: std::sync::OnceLock<std::sync::Weak<crate::app::AppState>>,
}

#[derive(Default)]
struct Inner {
    all: Vec<Ext>,
    /// codice → indice in `all` dell'estensione in uso (la prima trovata)
    by_code: HashMap<String, usize>,
    config_owner: HashMap<String, String>,
}

fn params(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// Cartelle (o link a cartelle) con un setting.json; le nascoste sono di servizio
fn scan_dir(dir: &Path) -> Vec<(PathBuf, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| !n.starts_with('.'))
        .filter(|n| dir.join(n).is_dir())
        .collect();
    names.sort();
    names
        .into_iter()
        .filter(|n| dir.join(n).join("setting.json").is_file())
        .map(|n| (dir.join(&n), n))
        .collect()
}

/// Ordine topologico (dipendenze prima). Le estensioni in un ciclo restano fuori.
fn topo_sort(exts: &[&Ext]) -> (Vec<String>, HashSet<String>) {
    let by_code: HashMap<&str, &Ext> = exts.iter().map(|e| (e.code(), *e)).collect();
    let mut state: HashMap<String, bool> = HashMap::new(); // false = visiting, true = done
    let mut order = Vec::new();
    let mut cyclic = HashSet::new();
    fn visit(
        e: &Ext,
        stack: &mut Vec<String>,
        by_code: &HashMap<&str, &Ext>,
        state: &mut HashMap<String, bool>,
        order: &mut Vec<String>,
        cyclic: &mut HashSet<String>,
    ) {
        let code = e.code().to_string();
        match state.get(&code) {
            Some(true) => return,
            Some(false) => {
                if let Some(i) = stack.iter().position(|c| *c == code) {
                    cyclic.extend(stack[i..].iter().cloned());
                }
                return;
            }
            None => {}
        }
        state.insert(code.clone(), false);
        stack.push(code.clone());
        for (d, _) in e.deps() {
            if let Some(dep) = by_code.get(d.as_str()) {
                visit(dep, stack, by_code, state, order, cyclic);
            }
        }
        stack.pop();
        state.insert(code.clone(), true);
        order.push(code);
    }
    let mut sorted: Vec<&Ext> = exts.to_vec();
    sorted.sort_by(|a, b| a.code().cmp(b.code()));
    for e in sorted {
        visit(
            e,
            &mut vec![],
            &by_code,
            &mut state,
            &mut order,
            &mut cyclic,
        );
    }
    order.retain(|c| !cyclic.contains(c));
    (order, cyclic)
}

impl Extensions {
    pub fn new(dirs: Vec<(PathBuf, String)>, store: Arc<Store>) -> Self {
        Extensions {
            dirs,
            store,
            errors: Errors::core(),
            notes: Notes::default(),
            backend: RwLock::new(None),
            unavailable: RwLock::new("node-host non disponibile".into()),
            inner: Mutex::new(Inner::default()),
            snapshot: RwLock::new(Arc::new(vec![])),
            native: RwLock::new(HashMap::new()),
            app: std::sync::OnceLock::new(),
        }
    }

    pub fn set_unavailable(&self, why: &str) {
        *self.unavailable.write().expect("motivo") = why.to_string();
    }

    /// Qualche estensione accesa e valida ha un backend (serve node-host)?
    pub fn wants_backend(&self) -> bool {
        let off = self.disabled_list();
        self.discover().iter().any(|e| {
            e.state != "disabled"
                && !off.contains(&e.code().to_string())
                && js::truthy(e.manifest.get("backend"))
                && !crate::native::wanted(&e.manifest)
        })
    }

    pub fn set_backend(&self, b: Arc<dyn Backend>) {
        *self.backend.write().expect("backend") = Some(b);
    }

    fn note(&self, name: &str, p: Map<String, Value>) -> String {
        let text = self.errors.message(name, &p);
        self.notes
            .0
            .lock()
            .expect("note")
            .insert(text.clone(), (format!("core.{name}"), p));
        text
    }

    fn note_info(&self, text: Option<&str>) -> Value {
        let Some(text) = text else {
            return Value::Null;
        };
        let mut out = Map::new();
        out.insert("error".into(), json!(text));
        if let Some((code, p)) = self.notes.0.lock().expect("note").get(text) {
            out.insert("code".into(), json!(code));
            out.insert("params".into(), Value::Object(p.clone()));
        }
        Value::Object(out)
    }

    fn note_code(&self, text: &str) -> Option<String> {
        self.notes
            .0
            .lock()
            .expect("note")
            .get(text)
            .map(|(c, _)| c.clone())
    }

    /// Cataloghi validi in `<estensione>/i18n`; quelli non validi sono ignorati con un avviso
    fn languages_of(&self, ext: &mut Ext) -> Vec<String> {
        let dir = ext.dir.join("i18n");
        let mut ok = Vec::new();
        for tag in i18n::dir_tags(&dir) {
            match i18n::read_catalog(&dir.join(format!("{tag}.json")), false) {
                Ok(_) => ok.push(tag),
                Err(e) => {
                    let w = self.note(
                        "ext_i18n_ignored",
                        params(json!({ "file": format!("i18n/{tag}.json"), "error": e })),
                    );
                    ext.warnings.push(w);
                }
            }
        }
        ok
    }

    /// Estensione letta dal disco, non ancora avviata
    fn read_extension(&self, dir: &Path, folder: &str, source: &str) -> Ext {
        let mut ext = Ext {
            dir: dir.to_path_buf(),
            source: source.into(),
            manifest: Value::Null,
            state: "ok".into(),
            warnings: vec![],
            error: None,
            duplicate: false,
            incompatible: false,
            started: false,
            load_id: 0,
            i18n: vec![],
            backend: None,
        };
        let file = format!("{folder}/setting.json");
        let parsed = std::fs::read_to_string(dir.join("setting.json"))
            .map_err(|e| format!("{file}: {e}"))
            .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| format!("{file}: {e}")))
            .and_then(|m| manifest::validate(&m, folder))
            .and_then(|m| described(dir, folder, m));
        match parsed {
            Ok(m) => {
                ext.manifest = m;
                let (range, version) = requirement(&ext.manifest);
                if !semver::satisfies(version, &range) {
                    ext.state = "disabled".into();
                    ext.incompatible = true;
                    ext.error = Some(self.note(
                        "ext_requires_core",
                        params(json!({ "file": file, "range": range, "version": version })),
                    ));
                } else {
                    ext.i18n = self.languages_of(&mut ext);
                }
            }
            Err(e) => {
                ext.manifest = json!({ "code": folder, "name": folder, "dependencies": [], "config": [], "export": [], "mcp": { "tools": [] } });
                ext.state = "disabled".into();
                ext.error = Some(e);
            }
        }
        ext
    }

    fn discover(&self) -> Vec<Ext> {
        let mut found = Vec::new();
        for (dir, source) in &self.dirs {
            for (d, folder) in scan_dir(dir) {
                found.push(self.read_extension(&d, &folder, source));
            }
        }
        found
    }

    /// Due estensioni con lo stesso codice: errore su quella che arriva dopo
    fn index(&self, inner: &mut Inner) {
        inner.by_code.clear();
        for i in 0..inner.all.len() {
            let code = inner.all[i].code().to_string();
            if let Some(&first) = inner.by_code.get(&code) {
                let dir = inner.all[first].dir.to_string_lossy().to_string();
                let e = &mut inner.all[i];
                e.state = "disabled".into();
                e.duplicate = true;
                e.error = Some(self.note(
                    "ext_duplicate_code",
                    params(json!({ "code": code, "dir": dir })),
                ));
                continue;
            }
            inner.by_code.insert(code, i);
        }
    }

    fn disabled_list(&self) -> Vec<String> {
        self.store
            .load()
            .ok()
            .and_then(|c| c.get("extensions")?.get("disabled")?.as_array().cloned())
            .map(|l| l.iter().map(js::string_of).collect())
            .unwrap_or_default()
    }

    /// Perché l'host non può accogliere la parte add-on `a` (nota), o None
    fn addon_problem(&self, a: &Value, host: &Value) -> Option<String> {
        let h = js::string(a.get("host"));
        let why = |name: &str, extra: Value| {
            let mut p = params(json!({ "host": h }));
            p.extend(params(extra));
            self.note(name, p)
        };
        let points = host["addonPoints"].as_array().cloned().unwrap_or_default();
        if points.is_empty() {
            return Some(why("ext_addon_not_host", json!({})));
        }
        let range = js::string(a.get("version"));
        let version = js::string(host.get("version"));
        if !semver::satisfies(&version, &range) {
            return Some(why(
                "ext_addon_host_version",
                json!({ "range": range, "version": version }),
            ));
        }
        let missing: Vec<String> = a["points"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| !points.iter().any(|x| &x["id"] == *p))
            .map(js::string_of)
            .collect();
        if !missing.is_empty() {
            return Some(why(
                "ext_addon_points",
                json!({ "points": missing.join(", ") }),
            ));
        }
        None
    }

    fn start(&self, inner: &mut Inner, i: usize) {
        let code = inner.all[i].code().to_string();
        {
            let e = &mut inner.all[i];
            let keep: Vec<String> = e
                .warnings
                .iter()
                .filter(|w| self.note_code(w).as_deref() == Some("core.ext_i18n_ignored"))
                .cloned()
                .collect();
            e.warnings = keep;
        }
        if self.disabled_list().contains(&code) {
            let e = &mut inner.all[i];
            e.state = "off".into();
            e.error = None;
            return;
        }
        if inner.all[i].incompatible
            || inner.all[i].duplicate
            || !js::truthy(inner.all[i].manifest.get("version"))
        {
            return;
        }
        inner.all[i].state = "ok".into();
        inner.all[i].error = None;
        let keys = inner.all[i].config_keys();
        for key in &keys {
            if let Some(owner) = inner.config_owner.get(key)
                && *owner != code
            {
                let err = self.note(
                    "ext_config_owned",
                    params(json!({ "key": key, "owner": owner })),
                );
                let e = &mut inner.all[i];
                e.state = "disabled".into();
                e.error = Some(err);
                return;
            }
        }
        for (d, required) in inner.all[i].deps() {
            let dep = inner.by_code.get(&d).map(|&j| &inner.all[j]);
            let usable = dep.is_some_and(Ext::usable);
            if !usable && required {
                let name = if dep.is_some() {
                    "ext_dep_unavailable"
                } else {
                    "ext_dep_missing"
                };
                let err = self.note(name, params(json!({ "code": d })));
                let e = &mut inner.all[i];
                e.state = "disabled".into();
                e.error = Some(err);
                return;
            }
            if !usable {
                let w = self.note("ext_dep_optional", params(json!({ "code": d })));
                inner.all[i].warnings.push(w);
            }
        }
        let addons = inner.all[i].manifest["addons"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for a in addons.iter().filter(|a| a["optional"] != true) {
            let host_code = js::string(a.get("host"));
            let host = inner
                .by_code
                .get(&host_code)
                .map(|&j| inner.all[j].manifest.clone())
                .unwrap_or(Value::Null);
            if let Some(problem) = self.addon_problem(a, &host) {
                let e = &mut inner.all[i];
                e.state = "disabled".into();
                e.error = Some(problem);
                return;
            }
        }
        if !inner.all[i].warnings.is_empty() {
            inner.all[i].state = "warning".into();
        }
        for key in &keys {
            inner.config_owner.insert(key.clone(), code.clone());
        }
        inner.all[i].load_id += 1;
        let has_backend = js::truthy(inner.all[i].manifest.get("backend"));
        if !has_backend {
            self.claim_config(&inner.all[i], &HashMap::new());
            inner.all[i].started = true;
            return;
        }
        // backend in Rust compilato nel core: niente node-host
        if crate::native::wanted(&inner.all[i].manifest) {
            let app = self.app.get().cloned().unwrap_or_default();
            match crate::native::start(&inner.all[i], app) {
                Ok((running, started)) => {
                    self.native
                        .write()
                        .expect("native")
                        .insert(code.clone(), running);
                    self.claim_config(&inner.all[i], &started.sections);
                    inner.all[i].backend = Some(started);
                    inner.all[i].started = true;
                }
                Err(msg) => {
                    self.stop(inner, i);
                    let e = &mut inner.all[i];
                    e.state = "disabled".into();
                    e.error = Some(format!("backend: {msg}"));
                }
            }
            return;
        }
        let backend = self.backend.read().expect("backend").clone();
        let result = match backend {
            Some(b) => {
                self.publish(inner);
                b.start(&inner.all[i])
            }
            None => Err(self.unavailable.read().expect("motivo").clone()),
        };
        match result {
            Ok(started) => {
                self.claim_config(&inner.all[i], &started.sections);
                inner.all[i].backend = Some(started);
                inner.all[i].started = true;
            }
            Err(msg) => {
                self.stop(inner, i);
                let e = &mut inner.all[i];
                e.state = "disabled".into();
                e.error = Some(format!("backend: {msg}"));
            }
        }
    }

    /// Le chiavi di config dichiarate passano all'estensione, con le regole del backend
    fn claim_config(&self, ext: &Ext, specs: &HashMap<String, Section>) {
        for key in ext.config_keys() {
            let mut s = specs.get(&key).cloned().unwrap_or_default();
            s.owner = ext.code().to_string();
            self.store.register(&key, s);
        }
    }

    fn stop(&self, inner: &mut Inner, i: usize) {
        let code = inner.all[i].code().to_string();
        let native = self.native.write().expect("native").remove(&code);
        if let Some(n) = native {
            n.ext.shutdown();
        } else if inner.all[i].backend.is_some()
            && let Some(b) = self.backend.read().expect("backend").clone()
        {
            b.stop(&code);
        }
        for key in inner.all[i].config_keys() {
            if inner.config_owner.get(&key) == Some(&code) {
                inner.config_owner.remove(&key);
                self.store.unregister(&key);
            }
        }
        let e = &mut inner.all[i];
        e.backend = None;
        e.started = false;
    }

    fn publish(&self, inner: &Inner) {
        *self.snapshot.write().expect("snapshot") = Arc::new(inner.all.clone());
    }

    /// Avvio iniziale
    pub fn load(&self) {
        let mut inner = self.inner.lock().expect("estensioni");
        inner.all = self.discover();
        self.index(&mut inner);
        let candidates: Vec<&Ext> = inner
            .by_code
            .values()
            .map(|&i| &inner.all[i])
            .filter(|e| e.state != "disabled")
            .collect();
        let (order, cyclic) = topo_sort(&candidates);
        for code in cyclic {
            let i = inner.by_code[&code];
            let err = self.note("ext_dep_cycle", Map::new());
            let e = &mut inner.all[i];
            e.state = "disabled".into();
            e.error = Some(err);
        }
        for code in order {
            let i = inner.by_code[&code];
            self.start(&mut inner, i);
        }
        for e in &inner.all {
            if e.state == "disabled" {
                eprintln!(
                    "[ext:{}] disattivata: {}",
                    e.code(),
                    e.error.clone().unwrap_or_default()
                );
            }
        }
        self.publish(&inner);
    }

    /// Estensioni che dipendono (anche indirettamente) da `code`, in ordine di dipendenza
    fn dependents_of(&self, inner: &Inner, code: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut todo = vec![code.to_string()];
        while let Some(c) = todo.pop() {
            for &i in inner.by_code.values() {
                let e = &inner.all[i];
                if !out.iter().any(|x| x == e.code()) && e.deps().iter().any(|(d, _)| *d == c) {
                    out.push(e.code().to_string());
                    todo.push(e.code().to_string());
                }
            }
        }
        let exts: Vec<&Ext> = out.iter().map(|c| &inner.all[inner.by_code[c]]).collect();
        topo_sort(&exts).0
    }

    /// (Ri)legge dal disco l'estensione `code` e la riavvia, con quelle che dipendono da lei.
    /// `Err(code)` se una coinvolta dichiara `"reloadable": false` (serve un riavvio di Kelbo)
    pub fn reload(&self, code: &str) -> Result<(), String> {
        self.reload_with(code, false)
    }

    /// `force`: anche con `"reloadable": false` (node-host è caduto: è già tutto fermo)
    fn reload_with(&self, code: &str, force: bool) -> Result<(), String> {
        let mut inner = self.inner.lock().expect("estensioni");
        let mut affected: Vec<String> = Vec::new();
        if inner.by_code.contains_key(code) {
            affected.push(code.to_string());
            affected.extend(self.dependents_of(&inner, code));
        }
        let affected_dirs: Vec<PathBuf> = affected
            .iter()
            .map(|c| inner.all[inner.by_code[c]].dir.clone())
            .collect();
        if let Some(b) = affected
            .iter()
            .map(|c| &inner.all[inner.by_code[c]])
            .find(|e| !force && e.started && e.manifest["reloadable"] == false)
        {
            return Err(b.code().to_string());
        }
        for c in affected.iter().rev() {
            let i = inner.by_code[c];
            if inner.all[i].started {
                self.stop(&mut inner, i);
            }
        }
        let fresh = self.discover();
        let old = std::mem::take(&mut inner.all);
        let mut all = Vec::new();
        for f in fresh {
            let prev = old.iter().find(|e| e.dir == f.dir);
            let touched = f.code() == code || affected_dirs.contains(&f.dir);
            match prev {
                Some(p) if !touched => all.push(p.clone()),
                Some(p) => {
                    let mut f = f;
                    f.load_id = p.load_id;
                    all.push(f);
                }
                None => all.push(f),
            }
        }
        let running: Vec<(String, PathBuf)> = old
            .iter()
            .filter(|e| e.started)
            .map(|e| (e.code().to_string(), e.dir.clone()))
            .collect();
        inner.all = all;
        self.index(&mut inner);
        // un'estensione in uso prima che ora non è più quella del suo codice si ferma
        for (c, dir) in running {
            let now = inner.by_code.get(&c).map(|&i| inner.all[i].dir.clone());
            if now.as_ref() != Some(&dir)
                && let Some(i) = inner.all.iter().position(|e| e.dir == dir && e.started)
            {
                self.stop(&mut inner, i);
            }
        }
        let mut to_start: Vec<String> = Vec::new();
        for c in std::iter::once(code.to_string()).chain(affected) {
            if inner.by_code.contains_key(&c) && !to_start.contains(&c) {
                to_start.push(c);
            }
        }
        let exts: Vec<&Ext> = to_start
            .iter()
            .map(|c| &inner.all[inner.by_code[c]])
            .collect();
        let (order, _) = topo_sort(&exts);
        for c in order {
            let i = inner.by_code[&c];
            self.start(&mut inner, i);
        }
        self.publish(&inner);
        Ok(())
    }

    /// Spegne / riaccende un'estensione (elenco "disabled" della sezione extensions)
    pub fn set_enabled(
        &self,
        code: &str,
        enabled: bool,
    ) -> Result<Result<(), String>, crate::errors::ApiError> {
        self.store.update(|cfg| {
            let mut settings = cfg
                .get("extensions")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut disabled: Vec<Value> = settings
                .get("disabled")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            disabled.retain(|c| c.as_str() != Some(code));
            if !enabled {
                disabled.push(json!(code));
            }
            settings.insert("disabled".into(), Value::Array(disabled));
            cfg.insert("extensions".into(), Value::Object(settings));
            Ok(())
        })?;
        Ok(self.reload(code))
    }

    /// C'è un'estensione con questo codice (anche spenta o non valida, non i doppioni)?
    pub fn known(&self, code: &str) -> bool {
        self.inner
            .lock()
            .expect("estensioni")
            .by_code
            .contains_key(code)
    }

    /// node-host è caduto: le estensioni con un backend (e quelle che dipendono da loro) si
    /// fermano con `why` come errore. Restituisce i loro codici, da riavviare dopo.
    pub fn backends_lost(&self, why: &str) -> Vec<String> {
        *self.backend.write().expect("backend") = None;
        self.set_unavailable(why);
        let codes: Vec<String> = self
            .inner
            .lock()
            .expect("estensioni")
            .all
            .iter()
            .filter(|e| e.started && e.backend.is_some() && !crate::native::wanted(&e.manifest))
            .map(|e| e.code().to_string())
            .collect();
        for c in &codes {
            let _ = self.reload_with(c, true);
        }
        codes
    }

    /// node-host di nuovo attivo: le estensioni fermate da `backends_lost` ripartono
    pub fn backends_back(&self, b: Arc<dyn Backend>, codes: &[String]) {
        self.set_backend(b);
        for c in codes {
            let _ = self.reload_with(c, true);
        }
    }

    /// Lo stato dell'applicazione per le estensioni native (una volta, dopo la creazione)
    pub fn set_app(&self, app: std::sync::Weak<crate::app::AppState>) {
        let _ = self.app.set(app);
    }

    /// Il backend in Rust avviato di un'estensione
    pub fn native(&self, code: &str) -> Option<crate::native::Running> {
        self.native.read().expect("native").get(code).cloned()
    }

    /// Le estensioni in Rust avviate
    pub fn natives(&self) -> Vec<(String, crate::native::Running)> {
        self.native
            .read()
            .expect("native")
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Le estensioni come sono adesso (copia)
    pub fn all(&self) -> Arc<Vec<Ext>> {
        self.snapshot.read().expect("snapshot").clone()
    }

    /// L'estensione in uso con quel codice
    pub fn get(&self, code: &str) -> Option<Ext> {
        self.all()
            .iter()
            .find(|e| e.code() == code && !e.duplicate)
            .cloned()
    }

    /// Ferma tutti i backend, dipendenti prima
    pub fn shutdown(&self) {
        let mut inner = self.inner.lock().expect("estensioni");
        let exts: Vec<&Ext> = inner.all.iter().filter(|e| e.started).collect();
        let (order, _) = topo_sort(&exts);
        for c in order.iter().rev() {
            if let Some(&i) = inner.by_code.get(c) {
                self.stop(&mut inner, i);
            }
        }
        self.publish(&inner);
    }

    fn addon_status(&self, all: &[Ext], e: &Ext, a: &Value) -> Value {
        if a.is_null() {
            return Value::Null;
        }
        if a["optional"] != true {
            return json!({ "active": e.state == "ok" || e.state == "warning", "problem": null });
        }
        let host_code = js::string(a.get("host"));
        let host = all.iter().find(|x| x.code() == host_code && !x.duplicate);
        match host {
            Some(h) if h.usable() => {
                let problem = self.addon_problem(a, &h.manifest);
                json!({ "active": problem.is_none(), "problem": problem })
            }
            _ => {
                let name = if host.is_some() {
                    "ext_addon_host_off"
                } else {
                    "ext_addon_host_missing"
                };
                json!({ "active": false, "problem": self.note(name, params(json!({ "host": host_code }))) })
            }
        }
    }

    /// Dati pubblici per l'interfaccia (`/api/core/extensions`), come `list()` di Kelbo 2
    pub fn list(&self) -> Vec<Value> {
        let positions = self
            .store
            .load()
            .ok()
            .and_then(|c| c.get("layout")?.get("positions")?.as_object().cloned())
            .unwrap_or_default();
        let all = self.all();
        let mut out: Vec<Value> = all
            .iter()
            .map(|e| {
                let m = &e.manifest;
                let off = e.state == "disabled" || e.state == "off";
                let or_null = |k: &str| if js::truthy(m.get(k)) { m[k].clone() } else { Value::Null };
                let fe_js = js::truthy(m.pointer("/frontend/js"));
                let position = match positions.get(e.code()) {
                    Some(p) if fe_js && js::truthy(Some(p)) => p.clone(),
                    _ => or_null("position"),
                };
                let arr = |k: &str| m[k].as_array().cloned().unwrap_or_default();
                let widgets: Vec<Value> = if off {
                    vec![]
                } else {
                    arr("widgets")
                        .iter()
                        .map(|w| {
                            let desc = if js::truthy(w.get("description")) { w["description"].clone() } else { json!("") };
                            {
                                let mut o = json!({ "id": w["id"], "title": w["title"], "description": desc, "scope": w["scope"], "size": w["size"], "js": w["js"] });
                                if w["ui"].is_string() {
                                    o["ui"] = w["ui"].clone();
                                }
                                o
                            }
                        })
                        .collect()
                };
                let themes: Vec<Value> = if off {
                    vec![]
                } else {
                    arr("themes").iter().map(|t| json!({ "id": t["id"], "name": t["name"], "scheme": t["scheme"], "css": t["css"] })).collect()
                };
                let provides: Vec<Value> = arr("provides").iter().map(|p| json!({ "capability": p["capability"], "id": p["id"], "title": p["title"] })).collect();
                let addons: Vec<Value> = arr("addons")
                    .iter()
                    .map(|a| {
                        let st = self.addon_status(&all, e, a);
                        let mut x = a.as_object().cloned().unwrap_or_default();
                        x.insert("active".into(), st["active"].clone());
                        x.insert("problem".into(), self.note_info(st["problem"].as_str()));
                        Value::Object(x)
                    })
                    .collect();
                let first = m.get("addon").cloned().unwrap_or(Value::Null);
                let st = self.addon_status(&all, e, &first);
                let exports: Vec<Value> = arr("export")
                    .iter()
                    .map(|x| {
                        let desc = if js::truthy(x.get("description")) { x["description"].clone() } else { json!("") };
                        json!({ "id": x["id"], "label": x["label"], "description": desc, "sections": x["sections"] })
                    })
                    .collect();
                let order = match m.get("order") {
                    None => json!(100),
                    Some(Value::Null) => json!(100),
                    Some(o) => o.clone(),
                };
                let desc = if js::truthy(m.get("description")) { m["description"].clone() } else { json!("") };
                let kelbo = or_null("kelbo");
                let traits = m.pointer("/projects/traits").filter(|v| js::truthy(Some(v))).cloned().unwrap_or(Value::Null);
                json!({
                    "code": e.code(),
                    "name": m["name"],
                    "description": desc,
                    "version": or_null("version"),
                    "kelbo": kelbo,
                    "devdock": kelbo,
                    "color": or_null("color"),
                    "icon": or_null("icon"),
                    "position": position,
                    "manifestPosition": or_null("position"),
                    "order": order,
                    "dependencies": m["dependencies"],
                    "frontend": or_null("frontend"),
                    // le rotte (metodo e percorso) per la shell nativa, che controlla ui.json
                    "routes": m.pointer("/backend/routes").and_then(Value::as_array).map(|list| {
                        list.iter().map(|r| json!({ "method": r["method"], "path": r["path"] })).collect::<Vec<_>>()
                    }).unwrap_or_default(),
                    "projects": { "traits": traits },
                    "widgets": widgets,
                    "themes": themes,
                    "provides": provides,
                    "addons": addons,
                    "addon": or_null("addon"),
                    "addonActive": if st.is_null() { Value::Null } else { st["active"].clone() },
                    "addonProblem": if st.is_null() { Value::Null } else { self.note_info(st["problem"].as_str()) },
                    "addonPoints": arr("addonPoints"),
                    "kinds": manifest::kinds(m),
                    "i18n": if e.state == "disabled" { vec![] } else { e.i18n.clone() },
                    "export": exports,
                    "source": e.source,
                    "dir": e.dir.to_string_lossy(),
                    "reloadable": m["reloadable"] != false,
                    "duplicate": e.duplicate,
                    "incompatible": e.incompatible,
                    "loadId": e.load_id,
                    "state": e.state,
                    "warnings": e.warnings,
                    "warningInfo": e.warnings.iter().map(|w| self.note_info(Some(w))).collect::<Vec<_>>(),
                    "error": e.error,
                    "errorInfo": self.note_info(e.error.as_deref()),
                })
            })
            .collect();
        let num = |v: &Value| v["order"].as_f64().unwrap_or(0.0);
        out.sort_by(|a, b| {
            num(a)
                .partial_cmp(&num(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| js::string(a.get("code")).cmp(&js::string(b.get("code"))))
        });
        out
    }

    /// Codici delle estensioni con interfaccia nelle posizioni indicate
    pub fn codes_at(&self, positions: &[&str]) -> Vec<String> {
        self.list()
            .into_iter()
            .filter(|e| {
                e["state"] != "disabled"
                    && e["position"]
                        .as_str()
                        .is_some_and(|p| positions.contains(&p))
                    && js::truthy(e.pointer("/frontend/js"))
            })
            .map(|e| js::string(e.get("code")))
            .collect()
    }

    /// Cataloghi delle estensioni attive, per le lingue
    pub fn catalogs(&self) -> Vec<i18n::ExtCatalogs> {
        self.all()
            .iter()
            .filter(|e| e.state != "disabled" && !e.i18n.is_empty())
            .map(|e| i18n::ExtCatalogs {
                code: e.code().to_string(),
                dir: e.dir.join("i18n"),
            })
            .collect()
    }

    /// File del frontend che un'estensione attiva serve: quelli di "frontend", i moduli dei
    /// widget, i fogli dei temi, modulo e foglio degli add-on e i cataloghi validi
    pub fn frontend_file(&self, code: &str, file: &str) -> Option<PathBuf> {
        let ext = self.get(code)?;
        let usable = ext.usable();
        let m = &ext.manifest;
        let allowed = if let Some(tag) = file
            .strip_prefix("i18n/")
            .and_then(|f| f.strip_suffix(".json"))
        {
            ext.i18n.iter().any(|t| t == tag)
        } else {
            let is = |v: &Value| v.as_str() == Some(file);
            let fe = m.get("frontend").and_then(Value::as_object);
            // una cartella di `frontend.web` (`vendor/xterm/`): i file che stanno sotto
            let under = |v: &Value| {
                v.as_str().is_some_and(|d| {
                    d.ends_with('/') && file.starts_with(d) && file.len() > d.len()
                })
            };
            let in_web = m["frontend"]["web"]
                .as_array()
                .is_some_and(|a| a.iter().any(under));
            usable
                && (in_web
                    || fe.is_some_and(|f| {
                        f.values()
                            .any(|v| is(v) || v.as_array().is_some_and(|a| a.iter().any(is)))
                    })
                    || m["widgets"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|w| is(&w["js"]) || is(&w["ui"]))
                    || m["themes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|t| is(&t["css"]))
                    || m["addons"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|a| is(&a["js"]) || is(&a["css"])))
        };
        // percorso già controllato da chi chiama (nessun segmento vuoto, "." o "..")
        allowed.then(|| ext.dir.join(file))
    }
}

/// La sezione descritta (`frontend.ui`): ui.json controllato con il manifest e il catalogo
/// italiano dell'estensione; un ui.json sbagliato rende l'estensione non valida, con i motivi
fn described(dir: &std::path::Path, folder: &str, m: Value) -> Result<Value, String> {
    let it = std::fs::read_to_string(dir.join("i18n/it.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .unwrap_or(Value::Null);
    let ctx = kelbo_ui_model::Context::from_manifest(&m, &it);
    let check = |file: &str| -> Result<kelbo_ui_model::Ui, String> {
        let text =
            std::fs::read_to_string(dir.join(file)).map_err(|e| format!("{folder}/{file}: {e}"))?;
        kelbo_ui_model::load(&text, &ctx).map_err(|problems| {
            let list: Vec<String> = problems
                .iter()
                .take(8)
                .map(|p| format!("{}: {}", p.at, p.what))
                .collect();
            format!("{folder}/{file}: {}", list.join("; "))
        })
    };
    if let Some(file) = m.pointer("/frontend/ui").and_then(Value::as_str) {
        check(file)?;
    }
    // un widget nativo riceve il progetto nel suo stato `project`
    for w in m["widgets"].as_array().into_iter().flatten() {
        if let Some(file) = w["ui"].as_str()
            && !check(file)?.state.contains_key("project")
        {
            return Err(format!("{folder}/{file}: state: \"project\" is missing"));
        }
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, code: &str, m: Value) {
        std::fs::create_dir_all(dir.join(code)).unwrap();
        std::fs::write(dir.join(code).join("setting.json"), m.to_string()).unwrap();
    }

    #[test]
    fn states() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("ext");
        let man = |code: &str, extra: Value| {
            let mut m = json!({ "code": code, "name": code, "color": "#123456", "version": "1.0.0", "kelbo": "^2.0" });
            m.as_object_mut().unwrap().extend(params(extra));
            m
        };
        write(
            &root,
            "a",
            man(
                "a",
                json!({ "position": "tab", "frontend": { "js": "v.js" } }),
            ),
        );
        write(
            &root,
            "b",
            man(
                "b",
                json!({ "dependencies": [{ "code": "a", "required": true }] }),
            ),
        );
        write(
            &root,
            "c",
            man(
                "c",
                json!({ "dependencies": [{ "code": "zz", "required": true }] }),
            ),
        );
        write(
            &root,
            "d",
            man(
                "d",
                json!({ "dependencies": [{ "code": "e", "required": true }] }),
            ),
        );
        write(
            &root,
            "e",
            man(
                "e",
                json!({ "dependencies": [{ "code": "d", "required": true }] }),
            ),
        );
        write(&root, "f", man("f", json!({ "kelbo": "^4.0" })));
        // solo per Kelbo 3: confrontato con la versione di Kelbo 3, non con il contratto 2.x
        write(
            &root,
            "g",
            man("g", json!({ "kelbo": ">=3", "kelbo3": ">=3.0.0-alpha.4" })),
        );
        let store = Arc::new(Store::new(tmp.path().join("c.json"), Errors::core()));
        let x = Extensions::new(vec![(root, "builtin".into())], store);
        x.load();
        let list = x.list();
        let st = |c: &str| list.iter().find(|e| e["code"] == c).unwrap()["state"].clone();
        assert_eq!(st("a"), "ok");
        assert_eq!(st("b"), "ok");
        assert_eq!(st("c"), "disabled");
        assert_eq!(st("d"), "disabled");
        assert_eq!(st("f"), "disabled");
        assert_ne!(st("g"), "disabled");
        let f = list.iter().find(|e| e["code"] == "f").unwrap();
        assert_eq!(f["errorInfo"]["code"], "core.ext_requires_core");
        assert_eq!(x.codes_at(&["tab"]), ["a"]);
        x.set_enabled("a", false).unwrap().unwrap();
        let list = x.list();
        let st = |c: &str| list.iter().find(|e| e["code"] == c).unwrap()["state"].clone();
        assert_eq!(st("a"), "off");
        assert_eq!(st("b"), "disabled");
    }
}
