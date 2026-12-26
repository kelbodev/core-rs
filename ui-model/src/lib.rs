//! Sezioni descritte dell'interfaccia nativa (bozza, docs/NATIVE-UI.md): il modello di `ui.json`
//! e la sua validazione rispetto al manifest e al catalogo dell'estensione. Non disegna niente:
//! è la parte che non dipende dal toolkit, usata da chi disegnerà i componenti.

use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};

pub const VERSION: u64 = 1;
pub const MAX_DEPTH: usize = 64;
pub const MAX_NODES: usize = 2000;

/// `ui.json`
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ui {
    pub version: u64,
    #[serde(default)]
    pub state: Map<String, Value>,
    #[serde(default)]
    pub data: BTreeMap<String, Source>,
    pub root: Node,
}

/// Una sorgente di dati: una rotta GET dell'estensione
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Source {
    pub get: String,
    #[serde(default)]
    pub reload_on: Vec<String>,
}

/// Un testo: chiave del catalogo, o chiave con parametri (letterali o percorsi)
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Text {
    Key(String),
    WithParams {
        key: String,
        #[serde(default)]
        params: Map<String, Value>,
    },
}

impl Text {
    pub fn key(&self) -> &str {
        match self {
            Text::Key(k) | Text::WithParams { key: k, .. } => k,
        }
    }
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Gap {
    Small,
    Medium,
    Large,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Horizontal,
    Vertical,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TextStyle {
    Normal,
    Muted,
    Mono,
    Title,
    Badge,
}

#[derive(Debug, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Variant {
    Ghost,
    Primary,
    Danger,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tab {
    pub id: String,
    pub label: Text,
    pub child: Node,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    #[serde(default)]
    pub header: Option<Text>,
    pub cell: Node,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub query: String,
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Where {
    pub field: String,
    pub is: Value,
    #[serde(default)]
    pub when: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Options {
    List(Vec<SelectOption>),
    Path(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectOption {
    pub value: Value,
    pub label: Text,
}

/// Un componente
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum Node {
    Column {
        children: Vec<Node>,
        #[serde(default)]
        gap: Option<Gap>,
    },
    Row {
        children: Vec<Node>,
        #[serde(default)]
        gap: Option<Gap>,
    },
    Split {
        direction: Direction,
        children: Vec<Node>,
        #[serde(default)]
        sizes: Vec<f64>,
        #[serde(default)]
        id: Option<String>,
    },
    Tabs {
        tabs: Vec<Tab>,
    },
    Toolbar {
        children: Vec<Node>,
    },
    Text {
        text: Text,
        #[serde(default)]
        style: Option<TextStyle>,
    },
    /// Un valore mostrato com'è (`$row.port`), con un testo se manca
    Value {
        value: Value,
        #[serde(default)]
        style: Option<TextStyle>,
        #[serde(default)]
        missing: Option<Text>,
    },
    Input {
        bind: String,
        #[serde(default)]
        placeholder: Option<Text>,
    },
    Checkbox {
        bind: String,
        label: Text,
    },
    Select {
        bind: String,
        options: Options,
    },
    Button {
        label: Text,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        variant: Option<Variant>,
        action: Action,
        #[serde(default)]
        visible: Option<String>,
    },
    Table {
        rows: String,
        columns: Vec<Column>,
        #[serde(default)]
        empty: Option<Text>,
        #[serde(default)]
        search: Option<Box<Search>>,
        #[serde(default, rename = "where")]
        filter: Vec<Where>,
        #[serde(default)]
        count: Option<String>,
    },
    Web {
        id: String,
        src: String,
        #[serde(default)]
        params: Map<String, Value>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub body: Map<String, Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirm {
    pub title: Text,
    #[serde(default)]
    pub text: Option<Text>,
    /// testo in monospazio sotto il testo (un comando, un percorso)
    #[serde(default)]
    pub code: Option<Value>,
    /// righe secondarie, ognuna con la sua condizione
    #[serde(default)]
    pub notes: Vec<Note>,
    /// testo del pulsante che conferma (predefinito `core.action.confirm`)
    #[serde(default)]
    pub ok: Option<Text>,
    #[serde(default)]
    pub variant: Option<Variant>,
    /// altri pulsanti: la stessa chiamata con questi campi in più nel corpo
    #[serde(default)]
    pub alternatives: Vec<Alternative>,
}

/// `ui` nella risposta di una rotta: cosa mostra l'interfaccia dopo la chiamata, deciso dal
/// backend dell'estensione. I valori sono già quelli finali (niente percorsi `$…`)
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    #[serde(default)]
    pub toast: Option<Toast>,
    /// sorgenti da ricaricare; senza, tutte
    #[serde(default)]
    pub reload: Option<Vec<String>>,
    /// un'altra domanda; se confermata, `then`
    #[serde(default)]
    pub confirm: Option<Confirm>,
    #[serde(default)]
    pub then: Option<Call>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Toast {
    pub text: Text,
    /// aggiunto dopo il testo, con " · "
    #[serde(default)]
    pub detail: Option<Text>,
    #[serde(default)]
    pub kind: Option<ToastKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

impl Reply {
    /// Da `ui` di una risposta, controllato come ui.json: le sorgenti esistono, `then` è una rotta
    /// dell'estensione con il suo metodo e c'è solo con `confirm`, i testi sono nel catalogo
    pub fn read(v: &Value, ui: &Ui, ctx: &Context) -> Result<Reply, Vec<Problem>> {
        let r: Reply = serde_json::from_value(v.clone()).map_err(|e| {
            vec![Problem {
                at: "ui".into(),
                what: e.to_string(),
            }]
        })?;
        let mut c = Check {
            ui,
            ctx,
            problems: vec![],
            nodes: 0,
            ids: HashSet::new(),
        };
        if let Some(t) = &r.toast {
            c.text("ui.toast", &t.text, false);
            if let Some(d) = &t.detail {
                c.text("ui.toast", d, false);
            }
        }
        for s in r.reload.iter().flatten() {
            if !ui.data.contains_key(s) {
                c.bad("ui.reload", format!("{s:?} is not a data source"));
            }
        }
        match (&r.confirm, &r.then) {
            (Some(q), Some(call)) => c.action(
                "ui.confirm",
                &Action::Call {
                    call: Box::new(call.clone()),
                    confirm: Some(Box::new(q.clone())),
                },
                false,
            ),
            (None, None) => {}
            _ => c.bad("ui.confirm", "confirm and then go together"),
        }
        if c.problems.is_empty() {
            Ok(r)
        } else {
            Err(c.problems)
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub text: Text,
    #[serde(default)]
    pub visible: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    pub label: Text,
    #[serde(default)]
    pub variant: Option<Variant>,
    #[serde(default)]
    pub body: Map<String, Value>,
}

/// Quello che fa un pulsante
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Action {
    Reload {
        reload: String,
    },
    Call {
        call: Box<Call>,
        #[serde(default)]
        confirm: Option<Box<Confirm>>,
    },
}

/// Quello che `ui.json` può usare dell'estensione: dal manifest e dal catalogo italiano
#[derive(Debug, Default)]
pub struct Context {
    /// (metodo, percorso) di `backend.routes`
    pub routes: HashSet<(String, String)>,
    /// file di `frontend.web`
    pub web_files: HashSet<String>,
    /// chiavi del catalogo italiano dell'estensione
    pub keys: HashSet<String>,
}

impl Context {
    /// Dal manifest (`backend.routes`, `frontend.web`) e dal catalogo (`i18n/it.json`)
    pub fn from_manifest(manifest: &Value, catalog: &Value) -> Context {
        let mut c = Context::default();
        if let Some(routes) = manifest["backend"]["routes"].as_array() {
            for r in routes {
                if let (Some(m), Some(p)) = (r["method"].as_str(), r["path"].as_str()) {
                    c.routes.insert((m.to_uppercase(), p.to_string()));
                }
            }
        }
        if let Some(files) = manifest["frontend"]["web"].as_array() {
            c.web_files
                .extend(files.iter().filter_map(Value::as_str).map(str::to_string));
        }
        if let Some(m) = catalog.as_object() {
            c.keys.extend(m.keys().cloned());
        }
        c
    }
}

/// Un problema di `ui.json`, con il punto in cui è (`root.children[1].columns[0]`)
#[derive(Debug, PartialEq)]
pub struct Problem {
    pub at: String,
    pub what: String,
}

/// Legge e controlla `ui.json`: il modello, o tutti i problemi trovati
pub fn load(text: &str, ctx: &Context) -> Result<Ui, Vec<Problem>> {
    let ui: Ui = serde_json::from_str(text).map_err(|e| {
        vec![Problem {
            at: format!("line {}", e.line()),
            what: e.to_string(),
        }]
    })?;
    let problems = validate(&ui, ctx);
    if problems.is_empty() {
        Ok(ui)
    } else {
        Err(problems)
    }
}

struct Check<'a> {
    ui: &'a Ui,
    ctx: &'a Context,
    problems: Vec<Problem>,
    nodes: usize,
    ids: HashSet<String>,
}

pub fn validate(ui: &Ui, ctx: &Context) -> Vec<Problem> {
    let mut c = Check {
        ui,
        ctx,
        problems: vec![],
        nodes: 0,
        ids: HashSet::new(),
    };
    if ui.version != VERSION {
        c.bad("version", format!("unsupported version {}", ui.version));
    }
    for (name, s) in &ui.data {
        let at = format!("data.{name}");
        c.name(&at, name);
        c.route(&at, "GET", &s.get);
        for t in &s.reload_on {
            let ok = matches!(t.as_str(), "show" | "refresh" | "language")
                || t.strip_prefix("event:").is_some_and(valid_name);
            if !ok {
                c.bad(&at, format!("unknown trigger {t}"));
            }
        }
    }
    for name in ui.state.keys() {
        c.name("state", name);
    }
    c.node("root", &ui.root, 0, false);
    if c.nodes > MAX_NODES {
        c.bad("root", format!("more than {MAX_NODES} components"));
    }
    c.problems
}

/// Nome di stato, sorgente, id: lettere, cifre, `-` e `_`
fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Check<'_> {
    fn bad(&mut self, at: &str, what: impl Into<String>) {
        self.problems.push(Problem {
            at: at.to_string(),
            what: what.into(),
        });
    }

    fn name(&mut self, at: &str, n: &str) {
        if !valid_name(n) {
            self.bad(at, format!("bad name {n:?}"));
        }
    }

    fn route(&mut self, at: &str, method: &str, path: &str) {
        if !self
            .ctx
            .routes
            .contains(&(method.to_string(), path.to_string()))
        {
            self.bad(
                at,
                format!("{method} {path} is not a route of the extension"),
            );
        }
    }

    fn text(&mut self, at: &str, t: &Text, in_row: bool) {
        let k = t.key();
        if !k.starts_with("core.") && !self.ctx.keys.contains(k) {
            self.bad(at, format!("text {k:?} is not in the catalog"));
        }
        if let Text::WithParams { params, .. } = t {
            for v in params.values() {
                self.value(at, v, in_row);
            }
        }
    }

    /// Un valore: letterale, o percorso `$state.x`, `$data.<sorgente>…`, `$row…`, `$rows.length`
    fn value(&mut self, at: &str, v: &Value, in_row: bool) {
        match v {
            Value::String(s) if s.starts_with('$') => self.path(at, s, in_row),
            Value::Array(a) => a.iter().for_each(|x| self.value(at, x, in_row)),
            // operatori: { "$eq": [a, b] }, { "$not": x }
            Value::Object(m) if m.keys().any(|k| k.starts_with('$')) => {
                let ok = m.len() == 1
                    && match m.iter().next() {
                        Some((k, Value::Array(a))) if k == "$eq" => a.len() == 2,
                        Some((k, _)) => k == "$not",
                        None => false,
                    };
                if !ok {
                    self.bad(at, "operator: {\"$eq\": [a, b]} or {\"$not\": x}");
                }
                m.values().for_each(|x| self.value(at, x, in_row));
            }
            Value::Object(m) => m.values().for_each(|x| self.value(at, x, in_row)),
            _ => {}
        }
    }

    fn path(&mut self, at: &str, p: &str, in_row: bool) {
        let mut parts = p.split('.');
        let ok = match parts.next() {
            Some("$state") => parts.next().is_some_and(|n| self.ui.state.contains_key(n)),
            Some("$data") => parts.next().is_some_and(|n| self.ui.data.contains_key(n)),
            Some("$row") => in_row,
            Some("$rows") => parts.next() == Some("length") && parts.next().is_none(),
            _ => false,
        };
        if !ok || p.split('.').skip(1).any(|x| x.is_empty() || x.len() > 64) {
            self.bad(at, format!("bad path {p}"));
        }
    }

    fn bind(&mut self, at: &str, name: &str) {
        if !self.ui.state.contains_key(name) {
            self.bad(at, format!("{name:?} is not in state"));
        }
    }

    fn id(&mut self, at: &str, id: &str) {
        self.name(at, id);
        if !self.ids.insert(id.to_string()) {
            self.bad(at, format!("id {id:?} used twice"));
        }
    }

    fn children(&mut self, at: &str, list: &[Node], depth: usize, in_row: bool) {
        for (i, n) in list.iter().enumerate() {
            self.node(&format!("{at}.children[{i}]"), n, depth + 1, in_row);
        }
    }

    fn node(&mut self, at: &str, n: &Node, depth: usize, in_row: bool) {
        self.nodes += 1;
        if depth > MAX_DEPTH {
            self.bad(at, format!("deeper than {MAX_DEPTH}"));
            return;
        }
        match n {
            Node::Column { children, .. }
            | Node::Row { children, .. }
            | Node::Toolbar { children } => self.children(at, children, depth, in_row),
            Node::Split {
                children,
                sizes,
                id,
                ..
            } => {
                if children.len() != 2 {
                    self.bad(at, "a split has two children");
                }
                if !sizes.is_empty()
                    && (sizes.len() != children.len()
                        || sizes.iter().any(|s| !(0.0..=1.0).contains(s)))
                {
                    self.bad(at, "sizes: one fraction per child");
                }
                if let Some(id) = id {
                    self.id(at, id);
                }
                self.children(at, children, depth, in_row);
            }
            Node::Tabs { tabs } => {
                for (i, t) in tabs.iter().enumerate() {
                    let a = format!("{at}.tabs[{i}]");
                    self.id(&a, &t.id);
                    self.text(&a, &t.label, in_row);
                    self.node(&format!("{a}.child"), &t.child, depth + 1, in_row);
                }
            }
            Node::Text { text, .. } => self.text(at, text, in_row),
            Node::Value { value, missing, .. } => {
                self.value(at, value, in_row);
                if let Some(m) = missing {
                    self.text(at, m, in_row);
                }
            }
            Node::Input { bind, placeholder } => {
                self.bind(at, bind);
                if let Some(p) = placeholder {
                    self.text(at, p, in_row);
                }
            }
            Node::Checkbox { bind, label } => {
                self.bind(at, bind);
                self.text(at, label, in_row);
            }
            Node::Select { bind, options } => {
                self.bind(at, bind);
                match options {
                    Options::List(list) => {
                        for o in list {
                            self.text(at, &o.label, in_row);
                        }
                    }
                    Options::Path(p) => self.path(at, p, in_row),
                }
            }
            Node::Button {
                label,
                icon,
                action,
                visible,
                ..
            } => {
                self.text(at, label, in_row);
                if let Some(i) = icon {
                    self.name(at, i);
                }
                if let Some(v) = visible {
                    self.path(at, v, in_row);
                }
                self.action(at, action, in_row);
            }
            Node::Table {
                rows,
                columns,
                empty,
                search,
                filter,
                count,
            } => {
                self.path(at, rows, in_row);
                if columns.is_empty() {
                    self.bad(at, "a table has columns");
                }
                for (i, c) in columns.iter().enumerate() {
                    let a = format!("{at}.columns[{i}]");
                    if let Some(h) = &c.header {
                        self.text(&a, h, in_row);
                    }
                    self.node(&format!("{a}.cell"), &c.cell, depth + 1, true);
                }
                if let Some(e) = empty {
                    self.text(at, e, in_row);
                }
                if let Some(s) = search {
                    self.path(at, &s.query, in_row);
                    for f in &s.fields {
                        self.name(at, f.split('.').next().unwrap_or(""));
                    }
                }
                for w in filter {
                    self.name(at, &w.field);
                    if let Some(p) = &w.when {
                        self.path(at, p, in_row);
                    }
                }
                if let Some(c) = count {
                    self.bind(at, c);
                }
            }
            Node::Web { id, src, params } => {
                self.id(at, id);
                if !self.ctx.web_files.contains(src) {
                    self.bad(at, format!("{src} is not declared in frontend.web"));
                }
                for v in params.values() {
                    self.value(at, v, in_row);
                }
            }
        }
    }

    fn action(&mut self, at: &str, a: &Action, in_row: bool) {
        match a {
            Action::Reload { reload } => {
                if !self.ui.data.contains_key(reload) {
                    self.bad(at, format!("{reload:?} is not a data source"));
                }
            }
            Action::Call { call, confirm } => {
                let m = call.method.to_uppercase();
                if !matches!(m.as_str(), "POST" | "PUT" | "DELETE") {
                    self.bad(at, format!("method {} (POST, PUT or DELETE)", call.method));
                }
                self.route(at, &m, &call.path);
                for v in call.body.values() {
                    self.value(at, v, in_row);
                }
                if let Some(c) = confirm {
                    self.text(at, &c.title, in_row);
                    for t in c.text.iter().chain(&c.ok) {
                        self.text(at, t, in_row);
                    }
                    if let Some(v) = &c.code {
                        self.value(at, v, in_row);
                    }
                    for n in &c.notes {
                        self.text(at, &n.text, in_row);
                        if let Some(v) = &n.visible {
                            self.value(at, v, in_row);
                        }
                    }
                    if c.alternatives.len() > 3 {
                        self.bad(at, "at most 3 alternatives");
                    }
                    for alt in &c.alternatives {
                        self.text(at, &alt.label, in_row);
                        for v in alt.body.values() {
                            self.value(at, v, in_row);
                        }
                    }
                }
            }
        }
    }
}
