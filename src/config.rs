//! config.json per sezioni, come `lib/config.js` di Kelbo 2: ogni chiave di primo livello è una
//! sezione con un proprietario (il core o un'estensione) che ne definisce validazione,
//! normalizzazione e unione in import. Il file si rilegge a ogni accesso (si può modificare a
//! mano mentre Kelbo gira) e si scrive in modo atomico; le scritture sono una alla volta.
//! Il formato è quello di `JSON.stringify(cfg, null, 2)`, con le chiavi nell'ordine del file.

use crate::errors::{ApiError, Errors};
use crate::js;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

pub type Cfg = Map<String, Value>;

/// Quello che serve ai validatori oltre al valore: errori, la config sul disco prima della
/// modifica, e se il cambio della master password è in corso (lo permette `vault.change`).
pub struct Ctx<'a> {
    pub errors: &'a Errors,
    pub current: &'a Cfg,
    pub allow_switch: bool,
}

pub type ValidateFn = Arc<dyn Fn(&Value, &Cfg, &Ctx) -> Result<(), ApiError> + Send + Sync>;
pub type NormalizeFn = Arc<dyn Fn(Value) -> Value + Send + Sync>;
pub type MergeFn =
    Arc<dyn Fn(Option<&Value>, Value, &Ctx) -> Result<Value, ApiError> + Send + Sync>;

/// Regole di una sezione. I campi a None, registrando di nuovo la stessa chiave, restano quelli di
/// prima: un'estensione che prende una sezione del core ne eredita le regole.
#[derive(Clone, Default)]
pub struct Section {
    pub owner: String,
    /// valore di una sezione mancante (None: nessuno, la sezione può non esserci)
    pub empty: Option<Value>,
    /// campo che identifica gli elementi di una lista, per l'unione in import
    pub id_field: Option<String>,
    /// dati di questo computer (percorsi…), mai esportati
    pub local: Option<bool>,
    pub validate: Option<ValidateFn>,
    pub normalize: Option<NormalizeFn>,
    pub merge: Option<MergeFn>,
}

impl Section {
    pub fn core() -> Self {
        Section {
            owner: "core".into(),
            ..Default::default()
        }
    }
    pub fn empty(mut self, v: Value) -> Self {
        self.empty = Some(v);
        self
    }
    pub fn id_field(mut self, f: &str) -> Self {
        self.id_field = Some(f.into());
        self
    }
    pub fn validate(
        mut self,
        f: impl Fn(&Value, &Cfg, &Ctx) -> Result<(), ApiError> + Send + Sync + 'static,
    ) -> Self {
        self.validate = Some(Arc::new(f));
        self
    }
    pub fn normalize(mut self, f: impl Fn(Value) -> Value + Send + Sync + 'static) -> Self {
        self.normalize = Some(Arc::new(f));
        self
    }
    pub fn merge(
        mut self,
        f: impl Fn(Option<&Value>, Value, &Ctx) -> Result<Value, ApiError> + Send + Sync + 'static,
    ) -> Self {
        self.merge = Some(Arc::new(f));
        self
    }
}

pub struct Store {
    path: PathBuf,
    sections: RwLock<Vec<(String, Section)>>,
    writing: Mutex<()>,
    pub errors: Errors,
}

impl Store {
    pub fn new(path: PathBuf, errors: Errors) -> Self {
        Store {
            path,
            sections: RwLock::new(Vec::new()),
            writing: Mutex::new(()),
            errors,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn register(&self, key: &str, spec: Section) {
        let mut list = self.sections.write().expect("sezioni");
        match list.iter_mut().find(|(k, _)| k == key) {
            Some((_, old)) => {
                *old = Section {
                    owner: spec.owner,
                    empty: spec.empty.or(old.empty.take()),
                    id_field: spec.id_field.or(old.id_field.take()),
                    local: spec.local.or(old.local),
                    validate: spec.validate.or(old.validate.take()),
                    normalize: spec.normalize.or(old.normalize.take()),
                    merge: spec.merge.or(old.merge.take()),
                }
            }
            None => list.push((key.to_string(), spec)),
        }
    }

    /// Sezione non più gestita (estensione scaricata): i dati restano in config.json
    pub fn unregister(&self, key: &str) {
        self.sections
            .write()
            .expect("sezioni")
            .retain(|(k, _)| k != key);
    }

    fn sections(&self) -> Vec<(String, Section)> {
        self.sections.read().expect("sezioni").clone()
    }

    /// `[{ key, owner }]` nell'ordine di registrazione
    pub fn list(&self) -> Value {
        Value::Array(
            self.sections()
                .into_iter()
                .map(|(key, s)| json!({ "key": key, "owner": s.owner }))
                .collect(),
        )
    }

    fn empty_config(&self) -> Cfg {
        self.sections()
            .into_iter()
            .filter_map(|(k, s)| s.empty.map(|e| (k, e)))
            .collect()
    }

    fn internal(&self, e: impl std::fmt::Display) -> ApiError {
        self.errors.internal(&e.to_string())
    }

    /// La config, con le sezioni mancanti (o di un altro tipo, per file di versioni vecchie) vuote;
    /// il file si crea se non c'è.
    pub fn load(&self) -> Result<Cfg, ApiError> {
        if !self.path.exists() {
            self.write(&self.empty_config())?;
        }
        let text = std::fs::read_to_string(&self.path).map_err(|e| self.internal(e))?;
        let mut cfg: Cfg =
            match serde_json::from_str::<Value>(&text).map_err(|e| self.internal(e))? {
                Value::Object(m) => m,
                _ => return Err(self.internal("config.json: not an object")),
            };
        for (key, s) in self.sections() {
            if let Some(empty) = s.empty
                && cfg
                    .get(&key)
                    .is_none_or(|v| js::type_of(v) != js::type_of(&empty))
            {
                cfg.insert(key, empty);
            }
        }
        Ok(cfg)
    }

    fn validate(&self, cfg: &Cfg, ctx: &Ctx) -> Result<(), ApiError> {
        for (key, s) in self.sections() {
            if let (Some(validate), Some(value)) = (&s.validate, cfg.get(&key)) {
                validate(value, cfg, ctx)?;
            }
        }
        Ok(())
    }

    // Scrittura atomica: un crash a metà non lascia un config.json troncato
    fn write(&self, cfg: &Cfg) -> Result<(), ApiError> {
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| self.internal(e))?;
        }
        let tmp = PathBuf::from(format!(
            "{}.{}.tmp",
            self.path.display(),
            std::process::id()
        ));
        std::fs::write(&tmp, js::stringify_pretty(&Value::Object(cfg.clone())))
            .map_err(|e| self.internal(e))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            self.internal(e)
        })
    }

    /// Modifica: carica, applica `f`, valida tutte le sezioni e salva, una scrittura alla volta.
    pub fn update<T>(
        &self,
        f: impl FnOnce(&mut Cfg) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        self.update_with(false, f)
    }

    /// Come `update`; `allow_switch` permette di sostituire il vault con uno di un'altra password
    /// (cambio della master password e reset, che ri-cifrano o tolgono i segreti nella stessa scrittura)
    pub fn update_with<T>(
        &self,
        allow_switch: bool,
        f: impl FnOnce(&mut Cfg) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let _guard = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let before = self.load()?;
        let mut cfg = before.clone();
        let out = f(&mut cfg)?;
        self.validate(
            &cfg,
            &Ctx {
                errors: &self.errors,
                current: &before,
                allow_switch,
            },
        )?;
        self.write(&cfg)?;
        Ok(out)
    }

    /// Le sezioni indicate (tutta la config senza `keys`), tranne quelle locali
    pub fn export(&self, keys: Option<Vec<String>>) -> Result<Cfg, ApiError> {
        let cfg = self.load()?;
        let sections = self.sections();
        let local = |k: &str| {
            sections
                .iter()
                .any(|(key, s)| key == k && s.local == Some(true))
        };
        let keys = keys.unwrap_or_else(|| cfg.keys().cloned().collect());
        Ok(keys
            .into_iter()
            .filter_map(|k| {
                cfg.get(&k)
                    .filter(|_| !local(&k))
                    .map(|v| (k.clone(), v.clone()))
            })
            .collect())
    }

    /// Le sezioni registrate presenti nel file: `replace` sostituisce quelle attuali, `merge`
    /// aggiunge gli elementi nuovi; le sezioni assenti restano, le chiavi sconosciute sono ignorate.
    pub fn import(
        &self,
        incoming: Option<&Value>,
        mode: Option<&Value>,
    ) -> Result<Value, ApiError> {
        let mode = match mode {
            Some(Value::String(m)) if m == "replace" || m == "merge" => m.clone(),
            _ => return Err(self.errors.config("import_mode", Map::new())),
        };
        let Some(Value::Object(incoming)) = incoming else {
            return Err(self.errors.config("config_invalid", Map::new()));
        };
        let sections = self.sections();
        let known = |k: &str| sections.iter().any(|(key, _)| key == k);
        let keys: Vec<String> = incoming.keys().filter(|k| known(k)).cloned().collect();
        let ignored: Vec<String> = incoming.keys().filter(|k| !known(k)).cloned().collect();
        if keys.is_empty() {
            return Err(self.errors.config("import_no_sections", Map::new()));
        }
        self.update(|cfg| {
            let before = cfg.clone();
            let ctx = Ctx {
                errors: &self.errors,
                current: &before,
                allow_switch: false,
            };
            for key in &keys {
                let s = &sections.iter().find(|(k, _)| k == key).expect("sezione").1;
                let value = match &s.normalize {
                    Some(n) => n(incoming[key].clone()),
                    None => incoming[key].clone(),
                };
                let merged = if mode == "replace" {
                    value
                } else if let Some(merge) = &s.merge {
                    merge(cfg.get(key), value, &ctx)?
                } else {
                    default_merge(cfg.get(key), value, s.id_field.as_deref())
                };
                cfg.insert(key.clone(), merged);
            }
            Ok(())
        })?;
        Ok(json!({ "sections": keys, "ignored": ignored }))
    }
}

/// Unione predefinita: liste con `id_field` → si aggiungono gli elementi nuovi; oggetti → si
/// aggiungono le chiavi nuove; altrimenti resta il valore attuale.
pub fn default_merge(current: Option<&Value>, incoming: Value, id_field: Option<&str>) -> Value {
    match (current, &incoming, id_field) {
        (Some(Value::Array(cur)), Value::Array(inc), Some(id)) => {
            let ids: Vec<Option<&Value>> = cur.iter().map(|x| x.get(id)).collect();
            let mut out = cur.clone();
            out.extend(inc.iter().filter(|x| !ids.contains(&x.get(id))).cloned());
            Value::Array(out)
        }
        (Some(cur @ Value::Object(_)), Value::Object(_), _) => {
            Value::Object(js::spread(Some(&incoming), Some(cur)))
        }
        (Some(cur), _, _) => cur.clone(),
        (None, _, _) => incoming,
    }
}

/// `pick(obj, fields)`: solo i campi indicati che ci sono (null compreso), nel loro ordine
pub fn pick(obj: &Value, fields: &[&str]) -> Map<String, Value> {
    fields
        .iter()
        .filter_map(|f| obj.get(*f).map(|v| (f.to_string(), v.clone())))
        .collect()
}

/// Sezione "extensions" del core: estensioni spente dall'utente, cataloghi, installate
pub fn extensions_section() -> Section {
    let code_ok =
        |v: Option<&Value>| matches!(v, Some(Value::String(c)) if crate::layout::valid_code(c));
    Section::core()
        .empty(json!({}))
        .validate(move |v, _, ctx| {
            let bad = || ctx.errors.config("extensions_invalid", Map::new());
            let Value::Object(o) = v else { return Err(bad()) };
            if let Some(d) = o.get("disabled")
                && !matches!(d, Value::Array(l) if l.iter().all(|c| code_ok(Some(c))))
            {
                return Err(bad());
            }
            if let Some(c) = o.get("catalogs") {
                let url_ok = |u: &Value| matches!(u, Value::String(s) if (s.starts_with("http://") || s.starts_with("https://")) && {
                    let rest = s.split_once("://").map_or("", |x| x.1);
                    !rest.is_empty() && js::len(rest) <= 500 && !rest.chars().any(char::is_whitespace)
                });
                if !matches!(c, Value::Array(l) if l.len() <= 20 && l.iter().all(url_ok)) {
                    return Err(ctx.errors.config("extensions_catalogs", Map::new()));
                }
            }
            if let Some(i) = o.get("installed") {
                let Value::Array(list) = i else { return Err(bad()) };
                if list.len() > 200 {
                    return Err(bad());
                }
                for x in list {
                    let opt_text = |k: &str| matches!(x.get(k), None | Some(Value::Null) | Some(Value::String(_)));
                    let repo_ok = matches!(x.get("repo"), Some(Value::String(r)) if !r.is_empty() && js::len(r) <= 500);
                    if !js::truthy(Some(x)) || !code_ok(x.get("code")) || !repo_ok || !opt_text("path") || !opt_text("tag") {
                        return Err(bad());
                    }
                }
            }
            Ok(())
        })
        // import in unione: le liste si sommano senza doppioni
        .merge(|current, incoming, _| {
            let empty = json!({});
            let cur = current.unwrap_or(&empty);
            let union = |key: &str, id: Option<&str>| -> Option<Value> {
                let a = cur.get(key).and_then(Value::as_array);
                let b = incoming.get(key).and_then(Value::as_array);
                if cur.get(key).is_none_or(|v| !js::truthy(Some(v))) && incoming.get(key).is_none_or(|v| !js::truthy(Some(v))) {
                    return None;
                }
                let k = |x: &Value| id.map_or(Some(x.clone()), |f| x.get(f).cloned());
                let mut out: Vec<Value> = a.cloned().unwrap_or_default();
                for x in b.cloned().unwrap_or_default() {
                    if !out.iter().any(|y| k(y) == k(&x)) {
                        out.push(x);
                    }
                }
                Some(Value::Array(out))
            };
            let mut out = js::spread(Some(&incoming), Some(cur));
            for (key, id) in [("disabled", None), ("catalogs", None), ("installed", Some("code"))] {
                if let Some(v) = union(key, id) {
                    out.insert(key.into(), v);
                }
            }
            Ok(Value::Object(out))
        })
}
