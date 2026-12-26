//! Runtime delle sezioni descritte: stato, sorgenti di dati (rotte GET dell'estensione, ricaricate
//! quando cambiano i loro parametri), slot da riempire (codegen.rs), azioni dei pulsanti e
//! risposte del backend (`ui`: toast, stato, dialoghi, domande). La logica resta nel backend:
//! qui si valutano solo percorsi e condizioni.

pub mod codegen;

use codegen::{Expr, Plan};
use kelbo_ui_model::{Action, Call, Confirm, Context, Reply, Text, Ui};
use serde_json::{Map, Value, json};
use slint::{ModelRc, SharedString, VecModel};
use slint_interpreter::{Struct, Value as SV};
use std::collections::HashMap;

pub const LIB: &str = include_str!("lib.slint");

/// Una sezione descritta, già compilata nel sorgente della shell
/// Titolo, righe (testo, genere) e pulsanti (etichetta, variante) di una domanda
pub type ConfirmParts = (
    String,
    Vec<(String, &'static str)>,
    Vec<(String, &'static str)>,
);

pub struct Section {
    pub code: String,
    /// nome del global e del componente (`S3`)
    pub prefix: String,
    pub ui: Ui,
    pub ctx: Context,
    pub plan: Plan,
    /// catalogo del core e dell'estensione nella lingua scelta
    pub catalog: Map<String, Value>,
    /// http://127.0.0.1:<porta>/api/ext/<codice>
    pub base: String,
    pub lang: String,
    pub state: Map<String, Value>,
    pub data: Map<String, Value>,
    /// l'indirizzo chiesto per ogni sorgente (per non ricaricare uguale e scartare le vecchie)
    pub wanted: HashMap<String, Option<String>>,
    /// variabili delle righe di ogni scope, per gli indici che arrivano dai pulsanti
    pub vars: Vec<HashMap<String, Map<String, Value>>>,
    pub dialog: String,
    /// un widget (`<codice>:<id>`) e non la sezione dell'estensione
    pub widget: Option<String>,
}

/// Un valore come testo: liste unite con `, `, vuoto `—`
pub fn show(v: &Value) -> String {
    match v {
        Value::Null => "—".into(),
        Value::String(s) if s.is_empty() => "—".into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => if *b { "✓" } else { "" }.into(),
        Value::Array(a) => a.iter().map(show).collect::<Vec<_>>().join(", "),
        Value::Object(_) => v.to_string(),
    }
}

/// Testo grezzo (senza `—`), per gli id, le query e i parametri dei percorsi
pub fn raw(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        v => show(v),
    }
}

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(_) => true,
    }
}

fn field(v: &Value, path: &str) -> Value {
    let mut v = v;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        v = match v {
            Value::Array(a) if part == "length" => return json!(a.len()),
            Value::String(s) if part == "length" => return json!(s.chars().count()),
            Value::Array(a) => match part.parse::<usize>().ok().and_then(|i| a.get(i)) {
                Some(x) => x,
                None => return Value::Null,
            },
            _ => match v.get(part) {
                Some(x) => x,
                None => return Value::Null,
            },
        };
    }
    v.clone()
}

/// Il sistema come lo chiama Node (`linux`, `darwin`, `win32`), come le rotte delle estensioni
pub fn platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        o => o,
    }
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::String(s) => s.parse().unwrap_or(0.0),
        Value::Bool(b) => f64::from(u8::from(*b)),
        _ => 0.0,
    }
}

/// Testo del catalogo: chiave mancante → la chiave; forme plurali scelte da `count`; `{nome}`
pub fn resolve(cat: &Map<String, Value>, key: &str, params: &Map<String, Value>) -> String {
    let raw_text = match cat.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(forms)) => {
            let n = params.get("count").map(num).unwrap_or(0.0);
            let form = if n == 1.0 { "one" } else { "other" };
            forms
                .get(form)
                .or_else(|| forms.get("other"))
                .and_then(Value::as_str)
                .unwrap_or(key)
                .to_string()
        }
        _ => key.to_string(),
    };
    let mut out = raw_text;
    for (k, v) in params {
        out = out.replace(&format!("{{{k}}}"), &raw(v));
    }
    out
}

fn model(items: Vec<SV>) -> SV {
    SV::Model(ModelRc::new(VecModel::from(items)))
}

/// Codifica di un segmento di percorso o di un valore di query
pub fn encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

impl Section {
    /// `$state.x`, `$data.<sorgente>.…`, `$<variabile>.…`, operatori; un letterale resta com'è
    pub fn eval(&self, v: &Value, vars: &Map<String, Value>) -> Value {
        match v {
            Value::Object(m) if m.len() == 1 && m.keys().all(|k| k.starts_with('$')) => {
                let (k, x) = m.iter().next().expect("un campo");
                let list = |x: &Value| -> Vec<Value> {
                    x.as_array()
                        .map(|a| a.iter().map(|y| self.eval(y, vars)).collect())
                        .unwrap_or_default()
                };
                match k.as_str() {
                    "$eq" | "$ne" => {
                        let a = list(x);
                        let eq = a.len() == 2 && loose_eq(&a[0], &a[1]);
                        Value::Bool(if k == "$eq" { eq } else { !eq })
                    }
                    "$gt" | "$lt" => {
                        let a = list(x);
                        let (l, r) = (
                            a.first().map(num).unwrap_or(0.0),
                            a.get(1).map(num).unwrap_or(0.0),
                        );
                        Value::Bool(if k == "$gt" { l > r } else { l < r })
                    }
                    "$not" => Value::Bool(!truthy(&self.eval(x, vars))),
                    "$empty" => Value::Bool(!truthy(&self.eval(x, vars))),
                    "$and" => Value::Bool(list(x).iter().all(truthy)),
                    "$or" => Value::Bool(list(x).iter().any(truthy)),
                    "$if" => {
                        let a = x.as_array().cloned().unwrap_or_default();
                        if a.len() == 3 {
                            if truthy(&self.eval(&a[0], vars)) {
                                self.eval(&a[1], vars)
                            } else {
                                self.eval(&a[2], vars)
                            }
                        } else {
                            Value::Null
                        }
                    }
                    _ => Value::Null,
                }
            }
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, x)| (k.clone(), self.eval(x, vars)))
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.eval(x, vars)).collect()),
            Value::String(p) if p.starts_with('$') => {
                let (head, rest) = p.split_once('.').unwrap_or((p.as_str(), ""));
                match head {
                    "$state" => {
                        let (name, sub) = rest.split_once('.').unwrap_or((rest, ""));
                        field(self.state.get(name).unwrap_or(&Value::Null), sub)
                    }
                    "$data" => {
                        let (name, sub) = rest.split_once('.').unwrap_or((rest, ""));
                        field(self.data.get(name).unwrap_or(&Value::Null), sub)
                    }
                    "$platform" => json!(platform()),
                    "$lang" => json!(self.lang),
                    _ => match vars.get(&head[1..]) {
                        Some(x) => field(x, rest),
                        None => Value::Null,
                    },
                }
            }
            _ => v.clone(),
        }
    }

    /// Un testo del catalogo (con i parametri e le forme plurali) o un valore
    pub fn text(&self, t: &Text, vars: &Map<String, Value>) -> String {
        match t {
            Text::Key(k) => resolve(&self.catalog, k, &Map::new()),
            Text::Path(p) => raw(&self.eval(&json!(p), vars)),
            Text::Error(p) => self.error_text(&self.eval(&json!(p), vars)),
            Text::If(cond, a, b) => {
                if truthy(&self.eval(cond, vars)) {
                    self.text(a, vars)
                } else {
                    self.text(b, vars)
                }
            }
            Text::WithParams { key, params } => {
                let params = params
                    .iter()
                    .map(|(k, v)| (k.clone(), self.eval(v, vars)))
                    .collect();
                resolve(&self.catalog, key, &params)
            }
        }
    }

    /// Il messaggio di un errore delle API: `errors.<nome>` del catalogo con i parametri (il
    /// nome è il codice senza l'estensione, `env.file_changed` → `file_changed`), o il suo testo
    pub fn error_text(&self, e: &Value) -> String {
        match e {
            Value::String(s) => s.clone(),
            Value::Object(o) => {
                let name = o
                    .get("code")
                    .and_then(Value::as_str)
                    .map(|c| c.split_once('.').map_or(c, |(_, n)| n));
                let params = o
                    .get("params")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                match name.map(|n| format!("errors.{n}")) {
                    Some(k) if self.catalog.contains_key(&k) => resolve(&self.catalog, &k, &params),
                    _ => raw(o.get("error").unwrap_or(&Value::Null)),
                }
            }
            _ => String::new(),
        }
    }

    /// Le scelte del campo di `fields` della riga: (valore, etichetta)
    pub fn field_options(field: &Value) -> Vec<(Value, String)> {
        field["options"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|o| {
                let label = match &o["label"] {
                    Value::Null => raw(&o["value"]),
                    l => raw(l),
                };
                (o["value"].clone(), label)
            })
            .collect()
    }

    pub fn t(&self, key: &str) -> String {
        resolve(&self.catalog, key, &Map::new())
    }

    /// Un testo del catalogo con i suoi parametri
    pub fn tp(&self, key: &str, params: &Map<String, Value>) -> String {
        resolve(&self.catalog, key, params)
    }

    /// Le scelte di una select: (valore, etichetta)
    fn options(&self, k: usize, vars: &Map<String, Value>) -> Vec<(Value, String)> {
        let o = &self.plan.selects[k].options;
        match o {
            Value::Array(list) => list
                .iter()
                .map(|x| {
                    let label = Text::parse(&x["label"])
                        .map(|t| self.text(&t, vars))
                        .unwrap_or_default();
                    (self.eval(&x["value"], vars), label)
                })
                .collect(),
            Value::String(_) | Value::Object(_) => {
                let (items, vf, lf) = match o {
                    Value::String(p) => (json!(p), "value".to_string(), "label".to_string()),
                    _ => (
                        o["items"].clone(),
                        o["value"].as_str().unwrap_or("value").to_string(),
                        o["label"].as_str().unwrap_or("label").to_string(),
                    ),
                };
                match self.eval(&items, vars) {
                    Value::Array(a) => a
                        .iter()
                        .map(|x| match x {
                            Value::Object(_) => (field(x, &vf), raw(&field(x, &lf))),
                            other => (other.clone(), raw(other)),
                        })
                        .collect(),
                    _ => vec![],
                }
            }
            _ => vec![],
        }
    }

    fn slot_value(
        &mut self,
        expr: &Expr,
        vars: &Map<String, Value>,
        path: &str,
        icons: &dyn Fn(&str) -> slint::Image,
    ) -> SV {
        match expr {
            Expr::Text(t) => SV::String(self.text(t, vars).into()),
            Expr::Show(v, missing) => {
                let x = self.eval(v, vars);
                match missing {
                    Some(m) if !truthy(&x) => SV::String(self.text(m, vars).into()),
                    _ => SV::String(show(&x).into()),
                }
            }
            Expr::Bool(v) => SV::Bool(truthy(&self.eval(v, vars))),
            Expr::Num(v) => SV::Number(num(&self.eval(v, vars))),
            Expr::Raw(v) => SV::String(raw(&self.eval(v, vars)).into()),
            Expr::Icon(v) => SV::Image(icons(&raw(&self.eval(v, vars)))),
            Expr::Labels(k) => model(
                self.options(*k, vars)
                    .into_iter()
                    .map(|(_, l)| SV::String(l.into()))
                    .collect(),
            ),
            Expr::Current(k) => {
                let bind = &self.plan.selects[*k].bind;
                let cur = self.state.get(bind).cloned().unwrap_or(Value::Null);
                let label = self
                    .options(*k, vars)
                    .into_iter()
                    .find(|(v, _)| loose_eq(v, &cur))
                    .map(|(_, l)| l)
                    .unwrap_or_default();
                SV::String(label.into())
            }
            Expr::Items(k) => self.list(*k, vars, path, icons),
            Expr::IsColor(v) => SV::Bool(hex_color(&raw(&self.eval(v, vars))).is_some()),
            Expr::Color(v) => SV::Brush(slint::Brush::SolidColor(
                hex_color(&raw(&self.eval(v, vars))).unwrap_or_default(),
            )),
            Expr::FieldValue(bind) => {
                let f = vars.get("field").cloned().unwrap_or(Value::Null);
                let key = raw(&f["key"]);
                let v = self
                    .state
                    .get(bind)
                    .map(|o| o[key.as_str()].clone())
                    .filter(|v| !v.is_null());
                // una casella non toccata mostra il valore predefinito del campo
                let v = match v {
                    None if f["type"] == "checkbox" => f["default"].clone(),
                    v => v.unwrap_or(Value::Null),
                };
                SV::String(raw(&v).into())
            }
            Expr::FieldOptions => {
                let f = vars.get("field").cloned().unwrap_or(Value::Null);
                model(
                    Section::field_options(&f)
                        .into_iter()
                        .map(|(_, l)| SV::String(l.into()))
                        .collect(),
                )
            }
            Expr::FieldCurrent(bind) => {
                let f = vars.get("field").cloned().unwrap_or(Value::Null);
                let key = raw(&f["key"]);
                let cur = self
                    .state
                    .get(bind)
                    .map(|o| o[key.as_str()].clone())
                    .unwrap_or(Value::Null);
                // un campo non ancora toccato mostra il suo `default`, o la scelta vuota
                let cur = match cur {
                    Value::Null if !f["default"].is_null() => f["default"].clone(),
                    Value::Null => json!(""),
                    v => v,
                };
                let label = Section::field_options(&f)
                    .into_iter()
                    .find(|(v, _)| loose_eq(v, &cur))
                    .map(|(_, l)| l)
                    .unwrap_or_default();
                SV::String(label.into())
            }
        }
    }

    /// Le righe di una lista, con ricerca, filtri e conteggio
    fn list(
        &mut self,
        k: usize,
        vars: &Map<String, Value>,
        path: &str,
        icons: &dyn Fn(&str) -> slint::Image,
    ) -> SV {
        let scope = &self.plan.scopes[k];
        let all = match self.eval(&json!(scope.items), vars) {
            Value::Array(a) => a,
            _ => vec![],
        };
        let q = scope
            .search
            .as_ref()
            .map(|s| raw(&self.eval(&s["query"], vars)).to_lowercase())
            .unwrap_or_default();
        let fields: Vec<String> = scope
            .search
            .as_ref()
            .and_then(|s| s["fields"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let filter = scope.filter.clone();
        let var = scope.var.clone();
        let count = scope.count.clone();
        let rows: Vec<Value> = all
            .into_iter()
            .filter(|r| {
                filter.iter().all(|w| {
                    let active = w.get("when").is_none_or(|c| truthy(&self.eval(c, vars)));
                    let want = w
                        .get("is")
                        .map(|x| self.eval(x, vars))
                        .unwrap_or(json!(true));
                    !active || loose_eq(&field(r, w["field"].as_str().unwrap_or("")), &want)
                })
            })
            .filter(|r| {
                q.is_empty()
                    || fields
                        .iter()
                        .any(|f| raw(&field(r, f)).to_lowercase().contains(&q))
            })
            .collect();
        if let Some(c) = count {
            self.state.insert(c, json!(rows.len()));
        }
        let slots: Vec<(String, usize)> = (0..self.plan.scopes[k].slots.len())
            .map(|i| (self.plan.scopes[k].slots[i].name.clone(), i))
            .collect();
        let mut out = vec![];
        for (i, r) in rows.into_iter().enumerate() {
            let mut v = vars.clone();
            v.insert(var.clone(), r);
            let p = if path.is_empty() {
                i.to_string()
            } else {
                format!("{path}/{i}")
            };
            let mut fields = vec![];
            for (name, si) in &slots {
                // l'espressione si prende in prestito dal piano per il tempo del calcolo
                let expr = std::mem::replace(
                    &mut self.plan.scopes[k].slots[*si].expr,
                    Expr::Bool(Value::Null),
                );
                let val = self.slot_value(&expr, &v, &p, icons);
                self.plan.scopes[k].slots[*si].expr = expr;
                fields.push((name.clone(), val));
            }
            if fields.is_empty() {
                fields.push(("_".to_string(), SV::Number(0.0)));
            }
            self.vars[k].insert(p, v);
            out.push(SV::Struct(Struct::from_iter(fields)));
        }
        model(out)
    }

    /// Tutti gli slot della sezione: (proprietà del global, valore)
    pub fn compute(&mut self, icons: &dyn Fn(&str) -> slint::Image) -> Vec<(String, SV)> {
        for m in &mut self.vars {
            m.clear();
        }
        let vars = Map::new();
        let mut out = vec![];
        // due passate: i conteggi delle liste vanno nello stato prima dei testi che li usano
        for _ in 0..2 {
            out.clear();
            for si in 0..self.plan.scopes[0].slots.len() {
                let expr = std::mem::replace(
                    &mut self.plan.scopes[0].slots[si].expr,
                    Expr::Bool(Value::Null),
                );
                let val = self.slot_value(&expr, &vars, "", icons);
                self.plan.scopes[0].slots[si].expr = expr;
                out.push((self.plan.scopes[0].slots[si].name.clone(), val));
            }
            if !self.plan.scopes.iter().any(|s| s.count.is_some()) {
                break;
            }
        }
        for (name, ty) in &self.plan.binds {
            let v = self.state.get(name).cloned().unwrap_or(Value::Null);
            let sv = if *ty == "bool" {
                SV::Bool(truthy(&v))
            } else if *ty == "float" {
                SV::Number(match &v {
                    Value::Number(n) => n.as_f64().unwrap_or(0.0),
                    v => raw(v).parse().unwrap_or(0.0),
                })
            } else {
                SV::String(raw(&v).into())
            };
            out.push((format!("st-{name}"), sv));
        }
        out.push((
            "dialog".into(),
            SV::String(SharedString::from(self.dialog.as_str())),
        ));
        out
    }

    /// L'indirizzo di una sorgente con lo stato di adesso (None: `when` falso o parametro vuoto)
    pub fn source_url(&self, name: &str) -> Option<String> {
        let s = self.ui.data.get(name)?;
        let vars = Map::new();
        if let Some(w) = &s.when
            && !truthy(&self.eval(w, &vars))
        {
            return None;
        }
        let url = self.url(&s.get, &s.params, &s.query, &vars)?;
        match &s.from {
            // la rotta di un'altra estensione: /api/ext/<questa> → /api/ext/<quella>
            Some(code) => {
                let root = self.base.rsplit_once("/api/ext/")?.0;
                let own = &url[self.base.len()..];
                Some(format!("{root}/api/ext/{code}{own}"))
            }
            None => Some(url),
        }
    }

    pub fn url(
        &self,
        path: &str,
        params: &Map<String, Value>,
        query: &Map<String, Value>,
        vars: &Map<String, Value>,
    ) -> Option<String> {
        let mut out = String::new();
        for seg in path.split('/').filter(|s| !s.is_empty()) {
            out.push('/');
            match seg.strip_prefix(':') {
                Some(p) => {
                    let v = raw(&self.eval(params.get(p).unwrap_or(&Value::Null), vars));
                    if v.is_empty() {
                        return None;
                    }
                    out.push_str(&encode(&v));
                }
                None => out.push_str(seg),
            }
        }
        let q: Vec<String> = query
            .iter()
            .filter_map(|(k, v)| {
                let v = self.eval(v, vars);
                (!v.is_null()).then(|| format!("{}={}", encode(k), encode(&raw(&v))))
            })
            .collect();
        if !q.is_empty() {
            out.push('?');
            out.push_str(&q.join("&"));
        }
        Some(format!("{}{out}", self.base))
    }

    /// Le sorgenti da caricare: quelle il cui indirizzo è cambiato, più quelle del `trigger`
    pub fn due(&mut self, trigger: Option<&str>) -> Vec<(String, Option<String>)> {
        let mut out = vec![];
        let names: Vec<String> = self.ui.data.keys().cloned().collect();
        for name in names {
            let url = self.source_url(&name);
            let changed = self.wanted.get(&name) != Some(&url);
            let fires = trigger.is_some_and(|t| {
                let on = &self.ui.data[&name].reload_on;
                if on.is_empty() {
                    matches!(t, "show" | "refresh")
                } else {
                    on.iter().any(|x| x == t)
                }
            });
            if changed || fires {
                self.wanted.insert(name.clone(), url.clone());
                if url.is_none() {
                    self.data.remove(&name);
                }
                out.push((name, url));
            }
        }
        out
    }

    /// Un campo di `fields` cambiato (`j`: il nodo, `path`: la riga): il valore nell'oggetto dello
    /// stato; con una scelta, i campi che dipendono da lui si svuotano. `true` se è una scelta
    pub fn field_input(&mut self, j: usize, path: &str, value: FieldInput) -> bool {
        let Some((bind, scope)) = self.plan.fields.get(j).cloned() else {
            return false;
        };
        let Some(field) = self.vars[scope]
            .get(path)
            .and_then(|v| v.get("field"))
            .cloned()
        else {
            return false;
        };
        let key = raw(&field["key"]);
        let mut obj = match self.state.get(&bind) {
            Some(Value::Object(o)) => o.clone(),
            _ => Map::new(),
        };
        let picked = matches!(value, FieldInput::Pick(_));
        let v = match value {
            FieldInput::Text(t) if field["type"] == "number" => t
                .trim()
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map_or(Value::Null, Value::Number),
            FieldInput::Text(t) if field["type"] == "checkbox" => Value::Bool(t == "true"),
            FieldInput::Text(t) => Value::String(t),
            FieldInput::Pick(i) => Section::field_options(&field)
                .get(i)
                .map(|(v, _)| v.clone())
                .unwrap_or(Value::Null),
        };
        if v.is_null() || v == "" {
            obj.shift_remove(&key);
        } else {
            obj.insert(key.clone(), v);
        }
        if picked {
            // namespace → risorsa → porta: i campi che dipendono da questo si rileggono
            for f in self.vars[scope].values().filter_map(|x| x.get("field")) {
                let depends = f["dependsOn"]
                    .as_array()
                    .is_some_and(|d| d.iter().any(|x| x == key.as_str()));
                if depends {
                    obj.shift_remove(&raw(&f["key"]));
                }
            }
        }
        self.state.insert(bind, Value::Object(obj));
        picked
    }

    /// I valori di `set` (valutati con le variabili della riga) nello stato
    pub fn set(&mut self, m: &Map<String, Value>, vars: &Map<String, Value>) {
        for (k, v) in m {
            let x = self.eval(v, vars);
            self.state.insert(k.clone(), x);
        }
    }

    /// La chiamata di un'azione: (metodo, indirizzo, corpo)
    pub fn request(
        &self,
        call: &Call,
        vars: &Map<String, Value>,
    ) -> Option<(String, String, Option<Value>)> {
        let url = self.url(&call.path, &call.params, &call.query, vars)?;
        let body =
            (call.method != "GET").then(|| self.eval(&Value::Object(call.body.clone()), vars));
        Some((call.method.clone(), url, body))
    }

    /// Le righe e i pulsanti di una domanda
    pub fn confirm_parts(&self, c: &Confirm, vars: &Map<String, Value>) -> ConfirmParts {
        let mut lines = vec![];
        if let Some(t) = &c.text {
            lines.push((self.text(t, vars), "text"));
        }
        if let Some(v) = &c.code {
            let code = raw(&self.eval(v, vars));
            if !code.is_empty() {
                lines.push((code, "code"));
            }
        }
        for (t, vis) in &c.notes {
            if vis.as_ref().is_none_or(|v| truthy(&self.eval(v, vars))) {
                lines.push((self.text(t, vars), "note"));
            }
        }
        // prima le alternative, ultimo (a destra) il pulsante principale
        let mut buttons: Vec<(String, &'static str)> = c
            .alternatives
            .iter()
            .map(|a| {
                (
                    self.text(&a.label, vars),
                    codegen::variant_of(a.variant.as_deref()),
                )
            })
            .collect();
        let ok = match &c.ok {
            Some(t) => self.text(t, vars),
            None => self.t("core.action.confirm"),
        };
        buttons.push((
            ok,
            codegen::variant_of(Some(c.variant.as_deref().unwrap_or("primary"))),
        ));
        (self.text(&c.title, vars), lines, buttons)
    }

    /// `ui` di una risposta, controllato come ui.json
    pub fn reply(&self, body: &Value) -> Result<Reply, String> {
        match body.get("ui") {
            None | Some(Value::Null) => Ok(Reply::default()),
            Some(v) => Reply::read(v, &self.ui, &self.ctx).map_err(|problems| {
                problems
                    .iter()
                    .map(|p| format!("{}: {}", p.at, p.what))
                    .collect::<Vec<_>>()
                    .join("; ")
            }),
        }
    }

    pub fn action(&self, i: usize, path: &str) -> Option<(Action, Map<String, Value>)> {
        let (a, scope) = self.plan.actions.get(i)?;
        let vars = if *scope == 0 {
            Map::new()
        } else {
            self.vars.get(*scope)?.get(path)?.clone()
        };
        Some((a.clone(), vars))
    }

    /// Le scelte di una select per `pick`
    pub fn option_value(&self, k: usize, i: usize) -> Option<(String, Value)> {
        let (v, _) = self.options(k, &Map::new()).into_iter().nth(i)?;
        Some((self.plan.selects.get(k)?.bind.clone(), v))
    }
}

/// Uguaglianza alla JavaScript per i confronti di ui.json: `"8080" == 8080`
fn loose_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(_), Value::String(_)) | (Value::String(_), Value::Number(_)) => {
            raw(a) == raw(b)
        }
        _ => a == b,
    }
}

/// Quello che arriva da un campo di `fields`
pub enum FieldInput {
    Text(String),
    Pick(usize),
}

/// `#rrggbb` come colore
pub fn hex_color(s: &str) -> Option<slint::Color> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some(slint::Color::from_rgb_u8(
        (n >> 16) as u8,
        (n >> 8) as u8,
        n as u8,
    ))
}
