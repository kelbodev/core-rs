//! Sezioni descritte dell'interfaccia nativa (docs/NATIVE-UI.md): il modello di `ui.json` e la
//! sua validazione rispetto al manifest e al catalogo dell'estensione. Non disegna niente: è la
//! parte che non dipende dal toolkit, usata da Kelbo (che rifiuta un `ui.json` sbagliato) e dalla
//! shell nativa (che lo disegna).
//!
//! Un componente è un oggetto `{ "type": …, campi }`; i campi di ogni tipo sono in [`SCHEMA`], con
//! il loro genere (testo, valore, azione, figli…). Il modello tiene i campi come JSON già
//! controllato, con accessori per chi disegna.

use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};

pub const VERSION: u64 = 1;
pub const MAX_DEPTH: usize = 64;
pub const MAX_NODES: usize = 4000;

/// `ui.json`
#[derive(Debug, Clone)]
pub struct Ui {
    pub state: Map<String, Value>,
    pub data: BTreeMap<String, Source>,
    pub root: Node,
    /// la colonna a sinistra della sezione (come `sidebar.html`)
    pub sidebar: Option<Node>,
    pub dialogs: BTreeMap<String, Dialog>,
}

/// Una sorgente di dati: una rotta GET dell'estensione, con i parametri del percorso
#[derive(Debug, Clone)]
pub struct Source {
    pub get: String,
    pub params: Map<String, Value>,
    /// parametri di query (`?key=…`), valori o percorsi
    pub query: Map<String, Value>,
    pub reload_on: Vec<String>,
    /// la sorgente si carica solo quando questo valore è vero (altrimenti è vuota)
    pub when: Option<Value>,
    /// la rotta è di un'altra estensione (`ctx.apiFor(code)` di Kelbo 2): se non c'è o è spenta
    /// la sorgente resta vuota
    pub from: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Dialog {
    pub title: Text,
    pub body: Node,
    pub buttons: Vec<DialogButton>,
    pub size: String,
}

#[derive(Debug, Clone)]
pub struct DialogButton {
    pub label: Text,
    pub variant: Option<String>,
    pub action: Action,
    pub visible: Option<Value>,
}

/// Un testo: chiave del catalogo, percorso di un valore (`$row.name`), o chiave con parametri
#[derive(Debug, Clone, PartialEq)]
pub enum Text {
    Key(String),
    Path(String),
    WithParams {
        key: String,
        params: Map<String, Value>,
    },
    /// `{ "error": "$path" }`: un errore delle API (`{ code, params, error }`) con il messaggio
    /// del catalogo (`errors.<nome>`), o il testo che porta
    Error(String),
    /// `{ "$if": [condizione, testo, testo] }`: uno dei due testi secondo la condizione
    If(Value, Box<Text>, Box<Text>),
}

impl Text {
    pub fn parse(v: &Value) -> Option<Text> {
        match v {
            Value::String(s) if s.starts_with('$') => Some(Text::Path(s.clone())),
            Value::String(s) => Some(Text::Key(s.clone())),
            Value::Object(m) if m.contains_key("$if") => {
                let l = m["$if"]
                    .as_array()
                    .filter(|l| l.len() == 3 && m.len() == 1)?;
                Some(Text::If(
                    l[0].clone(),
                    Box::new(Text::parse(&l[1])?),
                    Box::new(Text::parse(&l[2])?),
                ))
            }
            Value::Object(m) if m.contains_key("error") => {
                let p = m["error"].as_str()?;
                (m.len() == 1 && p.starts_with('$')).then(|| Text::Error(p.to_string()))
            }
            Value::Object(m) => {
                let key = m.get("key")?.as_str()?.to_string();
                if m.keys().any(|k| k != "key" && k != "params") {
                    return None;
                }
                let params = match m.get("params") {
                    None => Map::new(),
                    Some(Value::Object(p)) => p.clone(),
                    _ => return None,
                };
                Some(Text::WithParams { key, params })
            }
            _ => None,
        }
    }

    /// Senza parametri né percorsi: si risolve una volta sola
    pub fn is_static(&self) -> bool {
        matches!(self, Text::Key(_))
    }
}

/// Un componente
#[derive(Debug, Clone)]
pub struct Node {
    pub kind: String,
    pub props: Map<String, Value>,
    pub children: Vec<Node>,
    /// dove è in ui.json (`root.children[1]`), per i messaggi
    pub at: String,
}

impl Node {
    pub fn get(&self, k: &str) -> Option<&Value> {
        self.props.get(k).filter(|v| !v.is_null())
    }
    pub fn str(&self, k: &str) -> Option<&str> {
        self.get(k).and_then(Value::as_str)
    }
    pub fn text(&self, k: &str) -> Option<Text> {
        self.get(k).and_then(Text::parse)
    }
    pub fn bool(&self, k: &str) -> bool {
        self.get(k).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn action(&self, k: &str) -> Option<Action> {
        self.get(k).and_then(|v| Action::parse(v).ok())
    }
    /// I nodi di un campo che non è `children` (`cell`, `header`, `child`, `empty`…)
    pub fn node(&self, k: &str) -> Option<Node> {
        self.get(k)
            .and_then(|v| build(v, &format!("{}.{k}", self.at)).ok())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub params: Map<String, Value>,
    pub query: Map<String, Value>,
    pub body: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Confirm {
    pub title: Text,
    pub text: Option<Text>,
    /// testo in monospazio sotto il testo (un comando, un percorso)
    pub code: Option<Value>,
    /// righe secondarie, ognuna con la sua condizione
    pub notes: Vec<(Text, Option<Value>)>,
    /// testo del pulsante che conferma (predefinito `core.action.confirm`)
    pub ok: Option<Text>,
    pub variant: Option<String>,
    /// altri pulsanti: la stessa chiamata con questi campi in più nel corpo
    pub alternatives: Vec<Alternative>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alternative {
    pub label: Text,
    pub variant: Option<String>,
    pub body: Map<String, Value>,
}

/// Quello che fa un pulsante (o una riga, o un elemento di elenco)
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Reload(Vec<String>),
    Call {
        call: Box<Call>,
        confirm: Option<Box<Confirm>>,
    },
    /// valori nello stato (percorsi valutati al clic)
    Set(Map<String, Value>),
    /// apre un dialogo, dopo aver messo i valori nello stato
    Open {
        dialog: String,
        set: Map<String, Value>,
    },
    Close,
    /// copia un testo negli appunti
    Copy(Value),
    /// apre un indirizzo http(s) nel browser
    Link(Value),
    /// manda un messaggio a un blocco web
    Web {
        id: String,
        message: Value,
    },
    /// apre la sezione di un'altra estensione (`{ "section": "git" }`), con valori del suo stato
    /// (`set`, le chiavi sono quelle del suo ui.json) e uno dei suoi dialoghi (`open`)
    Section {
        code: String,
        set: Map<String, Value>,
        open: Option<String>,
    },
    /// apre un pannello del core (`{ "core": "projects" }`: progetti, estensioni, MCP)
    Core(String),
    /// il contagocce su tutto lo schermo: il colore scelto (`#rrggbb`) va nella chiave dello stato
    Eyedropper(String),
    Do(Vec<Action>),
}

impl Action {
    pub fn parse(v: &Value) -> Result<Action, String> {
        let m = v.as_object().ok_or("an action is an object")?;
        let only = |keys: &[&str]| -> Result<(), String> {
            match m.keys().find(|k| !keys.contains(&k.as_str())) {
                Some(k) => Err(format!("unknown field {k:?} in the action")),
                None => Ok(()),
            }
        };
        let obj = |v: Option<&Value>| -> Result<Map<String, Value>, String> {
            match v {
                None => Ok(Map::new()),
                Some(Value::Object(o)) => Ok(o.clone()),
                Some(_) => Err("expected an object".into()),
            }
        };
        if let Some(r) = m.get("reload") {
            only(&["reload"])?;
            return match r {
                Value::String(s) => Ok(Action::Reload(vec![s.clone()])),
                Value::Array(a) => Ok(Action::Reload(
                    a.iter()
                        .map(|x| x.as_str().map(str::to_string).ok_or("reload: names"))
                        .collect::<Result<_, _>>()?,
                )),
                _ => Err("reload: a source or a list of sources".into()),
            };
        }
        if let Some(c) = m.get("call") {
            only(&["call", "confirm"])?;
            let call = Call::parse(c)?;
            let confirm = match m.get("confirm") {
                None | Some(Value::Null) => None,
                Some(q) => Some(Box::new(Confirm::parse(q)?)),
            };
            return Ok(Action::Call {
                call: Box::new(call),
                confirm,
            });
        }
        if let Some(s) = m.get("section") {
            only(&["section", "set", "open"])?;
            return Ok(Action::Section {
                code: s.as_str().ok_or("section: a code")?.to_string(),
                set: obj(m.get("set"))?,
                open: match m.get("open") {
                    None => None,
                    Some(o) => Some(o.as_str().ok_or("open: a dialog name")?.to_string()),
                },
            });
        }
        if let Some(d) = m.get("open") {
            only(&["open", "set"])?;
            return Ok(Action::Open {
                dialog: d.as_str().ok_or("open: a dialog name")?.to_string(),
                set: obj(m.get("set"))?,
            });
        }
        if m.contains_key("set") {
            only(&["set"])?;
            return Ok(Action::Set(obj(m.get("set"))?));
        }
        if m.contains_key("close") {
            only(&["close"])?;
            return Ok(Action::Close);
        }
        if let Some(c) = m.get("copy") {
            only(&["copy"])?;
            return Ok(Action::Copy(c.clone()));
        }
        if let Some(c) = m.get("link") {
            only(&["link"])?;
            return Ok(Action::Link(c.clone()));
        }
        if let Some(k) = m.get("eyedropper") {
            only(&["eyedropper"])?;
            return k
                .as_str()
                .filter(|k| !k.is_empty())
                .map(|k| Action::Eyedropper(k.to_string()))
                .ok_or_else(|| "eyedropper: the state key that gets the color".into());
        }
        if let Some(c) = m.get("core") {
            only(&["core"])?;
            return match c.as_str() {
                Some(p @ ("projects" | "extensions" | "mcp" | "vault")) => {
                    Ok(Action::Core(p.to_string()))
                }
                _ => Err("core: projects, extensions, mcp or vault".into()),
            };
        }
        if let Some(w) = m.get("web") {
            only(&["web"])?;
            let id = w["id"].as_str().ok_or("web: id")?.to_string();
            return Ok(Action::Web {
                id,
                message: w.get("message").cloned().unwrap_or(Value::Null),
            });
        }
        if let Some(Value::Array(list)) = m.get("do") {
            only(&["do"])?;
            return Ok(Action::Do(
                list.iter().map(Action::parse).collect::<Result<_, _>>()?,
            ));
        }
        Err("unknown action".into())
    }
}

impl Call {
    pub fn parse(v: &Value) -> Result<Call, String> {
        let m = v.as_object().ok_or("call: an object")?;
        if let Some(k) = m
            .keys()
            .find(|k| !["method", "path", "params", "query", "body"].contains(&k.as_str()))
        {
            return Err(format!("unknown field {k:?} in call"));
        }
        let obj = |k: &str| match m.get(k) {
            None => Ok(Map::new()),
            Some(Value::Object(o)) => Ok(o.clone()),
            Some(_) => Err(format!("call.{k}: an object")),
        };
        Ok(Call {
            method: m
                .get("method")
                .and_then(Value::as_str)
                .ok_or("call.method")?
                .to_uppercase(),
            path: m
                .get("path")
                .and_then(Value::as_str)
                .ok_or("call.path")?
                .to_string(),
            params: obj("params")?,
            query: obj("query")?,
            body: obj("body")?,
        })
    }
}

impl Confirm {
    pub fn parse(v: &Value) -> Result<Confirm, String> {
        let m = v.as_object().ok_or("confirm: an object")?;
        if let Some(k) = m.keys().find(|k| {
            ![
                "title",
                "text",
                "code",
                "notes",
                "ok",
                "variant",
                "alternatives",
            ]
            .contains(&k.as_str())
        }) {
            return Err(format!("unknown field {k:?} in confirm"));
        }
        let text = |k: &str| -> Result<Option<Text>, String> {
            match m.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(t) => Text::parse(t)
                    .map(Some)
                    .ok_or(format!("confirm.{k}: a text")),
            }
        };
        let variant = m.get("variant").and_then(Value::as_str).map(str::to_string);
        let mut notes = vec![];
        for n in m
            .get("notes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let t = Text::parse(&n["text"]).ok_or("confirm.notes: text")?;
            notes.push((t, n.get("visible").cloned()));
        }
        let mut alternatives = vec![];
        for a in m
            .get("alternatives")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            alternatives.push(Alternative {
                label: Text::parse(&a["label"]).ok_or("alternative: label")?,
                variant: a["variant"].as_str().map(str::to_string),
                body: a["body"].as_object().cloned().unwrap_or_default(),
            });
        }
        Ok(Confirm {
            title: text("title")?.ok_or("confirm.title")?,
            text: text("text")?,
            code: m.get("code").cloned(),
            notes,
            ok: text("ok")?,
            variant,
            alternatives,
        })
    }
}

/// `ui` nella risposta di una rotta: cosa mostra l'interfaccia dopo la chiamata, deciso dal
/// backend dell'estensione. I valori sono già quelli finali (niente percorsi `$…`)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    pub toast: Option<Toast>,
    /// sorgenti da ricaricare; senza, tutte
    pub reload: Option<Vec<String>>,
    /// un'altra domanda; se confermata, `then`
    pub confirm: Option<Confirm>,
    pub then: Option<Call>,
    /// valori nello stato
    pub set: Map<String, Value>,
    /// chiude il dialogo aperto
    pub close: bool,
    /// apre un dialogo
    pub open: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    pub text: Text,
    /// aggiunto dopo il testo, con " · "
    pub detail: Option<Text>,
    pub kind: String,
}

/// I campi di un tipo di componente e il loro genere
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum F {
    /// testo: chiave del catalogo, `$percorso` o `{ key, params }`
    Text,
    /// valore: letterale, percorso o operatore
    Value,
    /// nome di una proprietà dello stato
    Bind,
    Action,
    /// un componente
    Node,
    /// una scelta tra questi valori
    One(&'static [&'static str]),
    /// testo libero (un id, un nome di icona, un campo)
    Str,
    Num,
    Bool,
    /// percorso di una lista
    List,
    Columns,
    Tabs,
    Options,
    Search,
    Where,
    /// file dichiarato in `frontend.web`
    WebFile,
    /// oggetto di valori
    Values,
}

const GAP: F = F::One(&["none", "small", "medium", "large"]);
const VARIANT: F = F::One(&["ghost", "primary", "danger", "plain"]);
const TONE: F = F::One(&["neutral", "accent", "success", "danger", "warning", "muted"]);
const STYLE: F = F::One(&[
    "normal", "muted", "mono", "title", "heading", "small", "badge", "success", "danger",
    "warning", "accent", "strong",
]);
const ALIGN: F = F::One(&["start", "center", "end", "stretch", "between"]);

/// Campi validi in tutti i componenti
pub const COMMON: &[(&str, F)] = &[
    ("visible", F::Value),
    ("stretch", F::Bool),
    ("width", F::Num),
    ("height", F::Num),
    ("tooltip", F::Text),
];

/// I tipi di componente: (tipo, ha `children`, campi)
/// I campi di un tipo: (nome, genere)
pub type Fields = &'static [(&'static str, F)];

pub const SCHEMA: &[(&str, bool, Fields)] = &[
    (
        "column",
        true,
        &[
            ("gap", GAP),
            ("align", ALIGN),
            ("padding", GAP),
            ("scroll", F::Bool),
        ],
    ),
    (
        "row",
        true,
        &[
            ("gap", GAP),
            ("align", ALIGN),
            ("padding", GAP),
            ("wrap", F::Bool),
        ],
    ),
    ("toolbar", true, &[]),
    (
        "split",
        true,
        &[
            ("direction", F::One(&["horizontal", "vertical"])),
            ("sizes", F::Value),
            ("id", F::Str),
        ],
    ),
    ("tabs", false, &[("bind", F::Bind), ("tabs", F::Tabs)]),
    (
        "card",
        true,
        &[
            ("title", F::Text),
            ("actions", F::Node),
            ("gap", GAP),
            ("tone", TONE),
            ("color", F::Value),
        ],
    ),
    (
        "text",
        false,
        &[
            ("text", F::Text),
            ("style", STYLE),
            ("wrap", F::Bool),
            ("align", ALIGN),
        ],
    ),
    (
        "value",
        false,
        &[
            ("value", F::Value),
            ("style", STYLE),
            ("missing", F::Text),
            ("wrap", F::Bool),
            ("align", ALIGN),
        ],
    ),
    ("heading", false, &[("text", F::Text), ("icon", F::Str)]),
    (
        "icon",
        false,
        &[("icon", F::Value), ("tone", TONE), ("size", F::Num)],
    ),
    ("badge", false, &[("text", F::Text), ("tone", F::Value)]),
    ("dot", false, &[("tone", F::Value)]),
    (
        "input",
        false,
        &[
            ("bind", F::Bind),
            ("placeholder", F::Text),
            ("kind", F::One(&["text", "password", "number"])),
            ("multiline", F::Bool),
            ("rows", F::Num),
            ("mono", F::Bool),
            ("enter", F::Action),
            ("label", F::Text),
        ],
    ),
    (
        "checkbox",
        false,
        &[("bind", F::Bind), ("label", F::Text), ("change", F::Action)],
    ),
    (
        "select",
        false,
        &[
            ("bind", F::Bind),
            ("options", F::Options),
            ("label", F::Text),
            ("change", F::Action),
        ],
    ),
    (
        "button",
        false,
        &[
            ("label", F::Text),
            ("icon", F::Str),
            ("variant", VARIANT),
            ("action", F::Action),
            ("disabled", F::Value),
            ("small", F::Bool),
        ],
    ),
    (
        "progress",
        false,
        &[("value", F::Value), ("tone", F::Value)],
    ),
    (
        "log",
        false,
        &[("value", F::Value), ("empty", F::Text), ("follow", F::Bool)],
    ),
    (
        "empty",
        false,
        &[
            ("icon", F::Str),
            ("text", F::Text),
            ("hint", F::Text),
            ("action", F::Node),
        ],
    ),
    ("divider", false, &[]),
    ("spacer", false, &[]),
    (
        "kv",
        false,
        &[("label", F::Text), ("value", F::Text), ("mono", F::Bool)],
    ),
    (
        "each",
        true,
        &[
            ("items", F::List),
            ("as", F::Str),
            ("direction", F::One(&["column", "row", "wrap"])),
            ("gap", GAP),
            ("empty", F::Node),
            ("search", F::Search),
            ("where", F::Where),
            ("count", F::Bind),
            ("scroll", F::Bool),
        ],
    ),
    (
        "table",
        false,
        &[
            ("rows", F::List),
            ("as", F::Str),
            ("columns", F::Columns),
            ("empty", F::Text),
            ("search", F::Search),
            ("where", F::Where),
            ("count", F::Bind),
            ("action", F::Action),
            ("active", F::Value),
            ("fit", F::Bool),
        ],
    ),
    (
        "swatch",
        false,
        &[
            ("color", F::Value),
            ("text", F::Text),
            ("textColor", F::Value),
            ("selected", F::Value),
            ("action", F::Action),
        ],
    ),
    (
        "slider",
        false,
        &[
            ("bind", F::Bind),
            ("min", F::Num),
            ("max", F::Num),
            ("step", F::Num),
            ("track", F::One(&["plain", "hue", "gradient"])),
            ("from", F::Value),
            ("to", F::Value),
            ("change", F::Action),
        ],
    ),
    (
        "item",
        false,
        &[
            ("title", F::Text),
            ("subtitle", F::Text),
            ("icon", F::Value),
            ("tone", F::Value),
            ("badge", F::Text),
            ("active", F::Value),
            ("action", F::Action),
            ("indent", F::Value),
            ("trailing", F::Node),
        ],
    ),
    (
        "section-head",
        false,
        &[("title", F::Text), ("actions", F::Node)],
    ),
    // i widget delle estensioni in una griglia (la dashboard): `items` dice quali, in che
    // ordine e di che dimensione ({ key: "<codice>:<id>", size: s|m|l }); ogni widget riceve
    // `project` nel suo stato `project`
    (
        "widgets",
        false,
        &[
            ("items", F::List),
            ("as", F::Str),
            ("project", F::Value),
            ("resize", F::Action),
            ("remove", F::Action),
            ("empty", F::Text),
        ],
    ),
    // campi decisi dai dati (il form di un provider): `items` sono le descrizioni
    // ({ key, label, type: text|number|password|select, options: [{ value, label }], placeholder,
    // hint, dependsOn }), i valori stanno nell'oggetto dello stato `bind` (per chiave)
    ("fields", false, &[("items", F::List), ("bind", F::Bind)]),
    (
        "web",
        false,
        &[("id", F::Str), ("src", F::WebFile), ("params", F::Values)],
    ),
];

fn schema(kind: &str) -> Option<(bool, &'static [(&'static str, F)])> {
    SCHEMA
        .iter()
        .find(|(k, ..)| *k == kind)
        .map(|(_, c, f)| (*c, *f))
}

/// Il genere di un campo di un tipo
pub fn field_kind(kind: &str, field: &str) -> Option<F> {
    let (_, fields) = schema(kind)?;
    fields
        .iter()
        .chain(COMMON)
        .find(|(n, _)| *n == field)
        .map(|(_, f)| *f)
}

/// Da JSON a Node (solo la forma: tipo noto, campi noti, figli); il resto lo controlla Check
pub fn build(v: &Value, at: &str) -> Result<Node, Vec<Problem>> {
    let mut problems = vec![];
    let node = build_in(v, at, &mut problems);
    match node {
        Some(n) if problems.is_empty() => Ok(n),
        _ => Err(problems),
    }
}

fn build_in(v: &Value, at: &str, problems: &mut Vec<Problem>) -> Option<Node> {
    let bad = |problems: &mut Vec<Problem>, what: String| {
        problems.push(Problem {
            at: at.to_string(),
            what,
        })
    };
    let Some(m) = v.as_object() else {
        bad(problems, "a component is an object".into());
        return None;
    };
    let Some(kind) = m.get("type").and_then(Value::as_str) else {
        bad(problems, "missing type".into());
        return None;
    };
    let Some((has_children, _)) = schema(kind) else {
        bad(problems, format!("unknown component type {kind:?}"));
        return None;
    };
    let mut props = Map::new();
    let mut children = vec![];
    for (k, x) in m {
        match k.as_str() {
            "type" => {}
            "children" if has_children => match x.as_array() {
                Some(list) => {
                    for (i, c) in list.iter().enumerate() {
                        if let Some(n) = build_in(c, &format!("{at}.children[{i}]"), problems) {
                            children.push(n);
                        }
                    }
                }
                None => bad(problems, "children: a list".into()),
            },
            _ if field_kind(kind, k).is_some() => {
                props.insert(k.clone(), x.clone());
            }
            _ => bad(problems, format!("unknown field {k:?} for {kind}")),
        }
    }
    Some(Node {
        kind: kind.to_string(),
        props,
        children,
        at: at.to_string(),
    })
}

/// Quello che `ui.json` può usare dell'estensione: dal manifest e dal catalogo italiano
#[derive(Debug, Default, Clone)]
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
        Context::from_parts(
            &manifest["backend"]["routes"],
            &manifest["frontend"]["web"],
            catalog,
        )
    }

    /// Dalle rotte (`[{ method, path }]`), dai file web e dal catalogo
    pub fn from_parts(routes: &Value, web: &Value, catalog: &Value) -> Context {
        let mut c = Context::default();
        for r in routes.as_array().into_iter().flatten() {
            if let (Some(m), Some(p)) = (r["method"].as_str(), r["path"].as_str()) {
                c.routes.insert((m.to_uppercase(), p.to_string()));
            }
        }
        c.web_files.extend(
            web.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string),
        );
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
    let v: Value = serde_json::from_str(text).map_err(|e| {
        vec![Problem {
            at: format!("line {}", e.line()),
            what: e.to_string(),
        }]
    })?;
    from_value(&v, ctx)
}

fn bad_at(at: &str, what: impl Into<String>) -> Vec<Problem> {
    vec![Problem {
        at: at.into(),
        what: what.into(),
    }]
}

pub fn from_value(v: &Value, ctx: &Context) -> Result<Ui, Vec<Problem>> {
    let m = v.as_object().ok_or_else(|| bad_at("ui", "an object"))?;
    let mut problems = vec![];
    for k in m.keys() {
        if !["version", "state", "data", "root", "sidebar", "dialogs"].contains(&k.as_str()) {
            problems.push(Problem {
                at: k.clone(),
                what: "unknown field".into(),
            });
        }
    }
    if m.get("version").and_then(Value::as_u64) != Some(VERSION) {
        problems.push(Problem {
            at: "version".into(),
            what: format!("version must be {VERSION}"),
        });
    }
    let state = m
        .get("state")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut data = BTreeMap::new();
    for (name, s) in m
        .get("data")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let at = format!("data.{name}");
        let obj = |k: &str| s[k].as_object().cloned().unwrap_or_default();
        if let Some(k) = s.as_object().and_then(|o| {
            o.keys()
                .find(|k| {
                    !["get", "params", "query", "reloadOn", "when", "from"].contains(&k.as_str())
                })
                .cloned()
        }) {
            problems.push(Problem {
                at: at.clone(),
                what: format!("unknown field {k:?}"),
            });
        }
        let Some(get) = s["get"].as_str() else {
            problems.push(Problem {
                at,
                what: "get: a route".into(),
            });
            continue;
        };
        data.insert(
            name.clone(),
            Source {
                get: get.to_string(),
                params: obj("params"),
                query: obj("query"),
                reload_on: s["reloadOn"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
                when: s.get("when").cloned(),
                from: s["from"].as_str().map(str::to_string),
            },
        );
    }
    let node = |k: &str, problems: &mut Vec<Problem>| -> Option<Node> {
        let v = m.get(k)?;
        match build(v, k) {
            Ok(n) => Some(n),
            Err(p) => {
                problems.extend(p);
                None
            }
        }
    };
    let root = node("root", &mut problems);
    let sidebar = node("sidebar", &mut problems);
    let mut dialogs = BTreeMap::new();
    for (name, d) in m
        .get("dialogs")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let at = format!("dialogs.{name}");
        let body = match build(&d["body"], &format!("{at}.body")) {
            Ok(n) => n,
            Err(p) => {
                problems.extend(p);
                continue;
            }
        };
        let mut buttons = vec![];
        for (i, b) in d["buttons"].as_array().into_iter().flatten().enumerate() {
            let bat = format!("{at}.buttons[{i}]");
            match (Text::parse(&b["label"]), Action::parse(&b["action"])) {
                (Some(label), Ok(action)) => buttons.push(DialogButton {
                    label,
                    variant: b["variant"].as_str().map(str::to_string),
                    action,
                    visible: b.get("visible").cloned(),
                }),
                (_, Err(e)) => problems.push(Problem { at: bat, what: e }),
                (None, _) => problems.push(Problem {
                    at: bat,
                    what: "label: a text".into(),
                }),
            }
        }
        let Some(title) = Text::parse(&d["title"]) else {
            problems.push(Problem {
                at,
                what: "title: a text".into(),
            });
            continue;
        };
        dialogs.insert(
            name.clone(),
            Dialog {
                title,
                body,
                buttons,
                size: d["size"].as_str().unwrap_or("medium").to_string(),
            },
        );
    }
    let Some(root) = root else {
        if !m.contains_key("root") {
            problems.push(Problem {
                at: "root".into(),
                what: "missing".into(),
            });
        }
        return Err(problems);
    };
    let ui = Ui {
        state,
        data,
        root,
        sidebar,
        dialogs,
    };
    problems.extend(validate(&ui, ctx));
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
    for name in ui.state.keys() {
        c.name("state", name);
    }
    for (name, s) in &ui.data {
        let at = format!("data.{name}");
        c.name(&at, name);
        match &s.from {
            // le rotte di un'altra estensione non sono nel manifest: solo i parametri del percorso
            Some(code) => {
                let ok = !code.is_empty()
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
                if !ok {
                    c.bad(&at, format!("from: {code:?} is not an extension code"));
                }
                for p in route_params(&s.get) {
                    if !s.params.contains_key(p) {
                        c.bad(&at, format!("params: \":{p}\" of the path has no value"));
                    }
                }
            }
            None => c.route(&at, "GET", &s.get, &s.params, &[]),
        }
        for v in s.params.values().chain(s.query.values()) {
            c.value(&at, v, &[]);
        }
        if let Some(w) = &s.when {
            c.value(&at, w, &[]);
        }
        for t in &s.reload_on {
            let ok = matches!(t.as_str(), "show" | "refresh" | "language" | "state")
                || t.strip_prefix("event:").is_some_and(valid_name)
                || t.strip_prefix("every:")
                    .and_then(|s| s.parse::<u64>().ok())
                    .is_some_and(|s| (1..=3600).contains(&s));
            if !ok {
                c.bad(&at, format!("unknown trigger {t}"));
            }
        }
    }
    c.node(&ui.root, 0, &[]);
    if let Some(s) = &ui.sidebar {
        c.node(s, 0, &[]);
    }
    for (name, d) in &ui.dialogs {
        let at = format!("dialogs.{name}");
        c.name(&at, name);
        c.text(&at, &d.title, &[]);
        c.node(&d.body, 0, &[]);
        for b in &d.buttons {
            c.text(&at, &b.label, &[]);
            c.action(&at, &b.action, &[]);
            if let Some(v) = &b.visible {
                c.value(&at, v, &[]);
            }
        }
    }
    if c.nodes > MAX_NODES {
        c.bad("root", format!("more than {MAX_NODES} components"));
    }
    c.problems
}

/// Nome di stato, sorgente, id: lettere, cifre, `-` e `_`
pub fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 64
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// I parametri `:nome` di un percorso di rotta
pub fn route_params(path: &str) -> Vec<&str> {
    path.split('/')
        .filter_map(|s| s.strip_prefix(':'))
        .collect()
}

const OPERATORS: &[&str] = &[
    "$eq", "$ne", "$not", "$and", "$or", "$gt", "$lt", "$empty", "$if",
];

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

    fn route(
        &mut self,
        at: &str,
        method: &str,
        path: &str,
        params: &Map<String, Value>,
        vars: &[String],
    ) {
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
        for p in route_params(path) {
            if !params.contains_key(p) {
                self.bad(at, format!("missing params.{p}"));
            }
        }
        for (k, v) in params {
            if !route_params(path).contains(&k.as_str()) {
                self.bad(at, format!("params.{k} is not in {path}"));
            }
            self.value(at, v, vars);
        }
    }

    fn text(&mut self, at: &str, t: &Text, vars: &[String]) {
        if let Text::If(cond, a, b) = t {
            self.value(at, cond, vars);
            self.text(at, a, vars);
            self.text(at, b, vars);
            return;
        }
        match t {
            Text::Path(p) | Text::Error(p) => self.path(at, p, vars),
            Text::Key(k) | Text::WithParams { key: k, .. } => {
                // "" è il testo vuoto (il ramo "niente" di un $if)
                if !k.is_empty() && !k.starts_with("core.") && !self.ctx.keys.contains(k) {
                    self.bad(at, format!("text {k:?} is not in the catalog"));
                }
            }
            Text::If(..) => {}
        }
        if let Text::WithParams { params, .. } = t {
            for v in params.values() {
                self.value(at, v, vars);
            }
        }
    }

    /// Un valore: letterale, percorso (`$state.x`, `$data.<sorgente>…`, `$<variabile>…`) o
    /// operatore (`{ "$eq": [a, b] }`…)
    fn value(&mut self, at: &str, v: &Value, vars: &[String]) {
        match v {
            Value::String(s) if s.starts_with('$') => self.path(at, s, vars),
            Value::Array(a) => a.iter().for_each(|x| self.value(at, x, vars)),
            Value::Object(m) if m.keys().any(|k| k.starts_with('$')) => {
                let ok = m.len() == 1
                    && m.iter().next().is_some_and(|(k, x)| match k.as_str() {
                        "$eq" | "$ne" | "$gt" | "$lt" => x.as_array().is_some_and(|a| a.len() == 2),
                        "$and" | "$or" => x.is_array(),
                        "$if" => x.as_array().is_some_and(|a| a.len() == 3),
                        _ => OPERATORS.contains(&k.as_str()),
                    });
                if !ok {
                    self.bad(at, format!("operator: one of {}", OPERATORS.join(", ")));
                }
                m.values().for_each(|x| self.value(at, x, vars));
            }
            Value::Object(m) => m.values().for_each(|x| self.value(at, x, vars)),
            _ => {}
        }
    }

    fn path(&mut self, at: &str, p: &str, vars: &[String]) {
        let (head, rest) = p.split_once('.').unwrap_or((p, ""));
        let first = rest.split('.').next().unwrap_or("");
        match head {
            "$state" => {
                if !self.ui.state.contains_key(first) {
                    self.bad(at, format!("{p}: {first:?} is not in state"));
                }
            }
            "$data" => {
                if !self.ui.data.contains_key(first) {
                    self.bad(at, format!("{p}: {first:?} is not a data source"));
                }
            }
            "$platform" | "$lang" => {}
            _ => {
                let var = &head[1..];
                if !vars.iter().any(|v| v == var) {
                    self.bad(at, format!("{p}: ${var} is not defined here"));
                }
            }
        }
    }

    fn bind(&mut self, at: &str, name: &str, vars: &[String]) {
        if !self.ui.state.contains_key(name) {
            self.bad(at, format!("bind: {name:?} is not in state"));
        }
        if !vars.is_empty() {
            self.bad(at, "bind is not allowed inside a list");
        }
    }

    fn action(&mut self, at: &str, a: &Action, vars: &[String]) {
        match a {
            Action::Reload(list) => {
                for s in list {
                    if !self.ui.data.contains_key(s) {
                        self.bad(at, format!("reload: {s:?} is not a data source"));
                    }
                }
            }
            Action::Call { call, confirm } => {
                if !matches!(
                    call.method.as_str(),
                    "GET" | "POST" | "PUT" | "DELETE" | "PATCH"
                ) {
                    self.bad(at, format!("method {}", call.method));
                }
                self.route(at, &call.method, &call.path, &call.params, vars);
                for v in call.body.values().chain(call.query.values()) {
                    self.value(at, v, vars);
                }
                if let Some(c) = confirm {
                    self.text(at, &c.title, vars);
                    if let Some(t) = &c.text {
                        self.text(at, t, vars);
                    }
                    if let Some(v) = &c.code {
                        self.value(at, v, vars);
                    }
                    for (t, v) in &c.notes {
                        self.text(at, t, vars);
                        if let Some(v) = v {
                            self.value(at, v, vars);
                        }
                    }
                    if let Some(t) = &c.ok {
                        self.text(at, t, vars);
                    }
                    if c.alternatives.len() > 3 {
                        self.bad(at, "at most 3 alternatives");
                    }
                    for alt in &c.alternatives {
                        self.text(at, &alt.label, vars);
                    }
                }
            }
            Action::Set(m) => self.set(at, m, vars),
            Action::Open { dialog, set } => {
                if !self.ui.dialogs.contains_key(dialog) {
                    self.bad(at, format!("open: {dialog:?} is not a dialog"));
                }
                self.set(at, set, vars);
            }
            // le chiavi sono dello stato dell'altra estensione: qui si controllano solo i valori
            Action::Section { set, .. } => set.values().for_each(|v| self.value(at, v, vars)),
            Action::Close | Action::Core(_) => {}
            Action::Eyedropper(k) => {
                if !self.ui.state.contains_key(k) {
                    self.bad(at, format!("eyedropper: {k:?} is not in state"));
                }
            }
            Action::Copy(v) | Action::Link(v) => self.value(at, v, vars),
            Action::Web { message, .. } => self.value(at, message, vars),
            Action::Do(list) => list.iter().for_each(|a| self.action(at, a, vars)),
        }
    }

    fn set(&mut self, at: &str, m: &Map<String, Value>, vars: &[String]) {
        for (k, v) in m {
            if !self.ui.state.contains_key(k) {
                self.bad(at, format!("set: {k:?} is not in state"));
            }
            self.value(at, v, vars);
        }
    }

    fn node(&mut self, n: &Node, depth: usize, vars: &[String]) {
        self.nodes += 1;
        let at = n.at.clone();
        if depth > MAX_DEPTH {
            self.bad(&at, format!("more than {MAX_DEPTH} levels"));
            return;
        }
        // le variabili che il nodo definisce per i suoi figli (`each`, `table`)
        let mut inner = vars.to_vec();
        if matches!(n.kind.as_str(), "each" | "table" | "widgets") {
            let var = n
                .str("as")
                .unwrap_or(match n.kind.as_str() {
                    "table" => "row",
                    "widgets" => "w",
                    _ => "item",
                })
                .to_string();
            if ["state", "data", "platform", "lang"].contains(&var.as_str()) || !valid_name(&var) {
                self.bad(&at, format!("as: {var:?} is not a valid name"));
            }
            inner.push(var);
        }
        for (k, v) in &n.props {
            let Some(f) = field_kind(&n.kind, k) else {
                continue;
            };
            let fat = format!("{at}.{k}");
            // i campi delle righe valgono con le variabili della lista; `items`/`rows` no
            let scope = if matches!(k.as_str(), "items" | "rows" | "search" | "count" | "where") {
                vars
            } else {
                &inner
            };
            self.field(&fat, f, v, depth, scope, &n.kind);
        }
        if n.kind == "web" {
            match n.str("id") {
                Some(id) if valid_name(id) => {
                    if !self.ids.insert(id.to_string()) {
                        self.bad(&at, format!("duplicate web id {id:?}"));
                    }
                }
                _ => self.bad(&at, "web needs an id"),
            }
            if n.get("src").is_none() {
                self.bad(&at, "web needs src");
            }
        }
        for c in &n.children {
            self.node(c, depth + 1, &inner);
        }
    }

    fn field(&mut self, at: &str, f: F, v: &Value, depth: usize, vars: &[String], kind: &str) {
        match f {
            F::Text => match Text::parse(v) {
                Some(t) => self.text(at, &t, vars),
                None => self.bad(at, "a text: catalog key, $path or { key, params }"),
            },
            F::Value => self.value(at, v, vars),
            F::Values => match v.as_object() {
                Some(m) => m.values().for_each(|x| self.value(at, x, vars)),
                None => self.bad(at, "an object"),
            },
            F::Bind => match v.as_str() {
                Some(b) if matches!(kind, "each" | "table" | "fields") => {
                    // count: un nome dello stato, scritto dalla lista
                    if !self.ui.state.contains_key(b) {
                        self.bad(at, format!("{b:?} is not in state"));
                    }
                }
                Some(b) => self.bind(at, b, vars),
                None => self.bad(at, "a state name"),
            },
            F::Action => match Action::parse(v) {
                Ok(a) => self.action(at, &a, vars),
                Err(e) => self.bad(at, e),
            },
            F::Node => match build(v, at) {
                Ok(n) => self.node(&n, depth + 1, vars),
                Err(p) => self.problems.extend(p),
            },
            F::One(list) => {
                if !v.as_str().is_some_and(|s| list.contains(&s)) {
                    self.bad(at, format!("one of {}", list.join(", ")));
                }
            }
            F::Str => {
                if !v.is_string() {
                    self.bad(at, "a string");
                }
            }
            F::Num => {
                if !v.is_number() {
                    self.bad(at, "a number");
                }
            }
            F::Bool => {
                if !v.is_boolean() {
                    self.bad(at, "true or false");
                }
            }
            F::List => match v.as_str() {
                Some(p) if p.starts_with('$') => self.path(at, p, vars),
                _ => self.bad(at, "a $path to a list"),
            },
            F::WebFile => {
                if !v.as_str().is_some_and(|s| self.ctx.web_files.contains(s)) {
                    self.bad(at, "a file declared in frontend.web");
                }
            }
            F::Search => {
                let ok = v["query"].as_str().is_some_and(|q| q.starts_with('$'))
                    && v["fields"].is_array();
                if ok {
                    self.value(at, &v["query"], vars);
                } else {
                    self.bad(at, "{ query: $path, fields: [...] }");
                }
            }
            F::Where => match v.as_array() {
                Some(list) => {
                    for w in list {
                        if !w["field"].is_string() {
                            self.bad(at, "where: field");
                        }
                        if let Some(c) = w.get("when") {
                            self.value(at, c, vars);
                        }
                        if let Some(c) = w.get("is") {
                            self.value(at, c, vars);
                        }
                    }
                }
                None => self.bad(at, "a list of { field, is, when }"),
            },
            F::Columns => match v.as_array() {
                Some(cols) => {
                    for (i, col) in cols.iter().enumerate() {
                        let cat = format!("{at}[{i}]");
                        let mut cvars = vars.to_vec();
                        if let Some(each) = col.get("each") {
                            self.field(
                                &format!("{cat}.each"),
                                F::List,
                                each,
                                depth,
                                &vars[..vars.len().saturating_sub(1)],
                                kind,
                            );
                            cvars.push(col["as"].as_str().unwrap_or("col").to_string());
                        }
                        if let Some(h) = col.get("header") {
                            // l'intestazione vede la variabile della colonna, non quella della riga
                            let mut hvars: Vec<String> =
                                vars[..vars.len().saturating_sub(1)].to_vec();
                            if col.get("each").is_some() {
                                hvars.push(col["as"].as_str().unwrap_or("col").to_string());
                            }
                            match h {
                                Value::Object(o) if o.contains_key("type") => {
                                    match build(h, &format!("{cat}.header")) {
                                        Ok(n) => self.node(&n, depth + 1, &hvars),
                                        Err(p) => self.problems.extend(p),
                                    }
                                }
                                _ => self.field(
                                    &format!("{cat}.header"),
                                    F::Text,
                                    h,
                                    depth,
                                    &hvars,
                                    kind,
                                ),
                            }
                        }
                        match build(&col["cell"], &format!("{cat}.cell")) {
                            Ok(n) => self.node(&n, depth + 1, &cvars),
                            Err(p) => self.problems.extend(p),
                        }
                        if let Some(o) = col.as_object()
                            && let Some(k) = o.keys().find(|k| {
                                !["header", "cell", "width", "each", "as", "align"]
                                    .contains(&k.as_str())
                            })
                        {
                            self.bad(&cat, format!("unknown field {k:?}"));
                        }
                    }
                }
                None => self.bad(at, "a list of columns"),
            },
            F::Tabs => match v.as_array() {
                Some(tabs) => {
                    for (i, t) in tabs.iter().enumerate() {
                        let tat = format!("{at}[{i}]");
                        if !t["id"].as_str().is_some_and(valid_name) {
                            self.bad(&tat, "id");
                        }
                        match Text::parse(&t["label"]) {
                            Some(l) => self.text(&tat, &l, vars),
                            None => self.bad(&tat, "label"),
                        }
                        if let Some(b) = t.get("badge") {
                            self.field(&format!("{tat}.badge"), F::Text, b, depth, vars, kind);
                        }
                        match build(&t["child"], &format!("{tat}.child")) {
                            Ok(n) => self.node(&n, depth + 1, vars),
                            Err(p) => self.problems.extend(p),
                        }
                    }
                }
                None => self.bad(at, "a list of { id, label, child }"),
            },
            F::Options => match v {
                Value::String(p) => self.path(at, p, vars),
                Value::Object(o) if o.contains_key("items") => {
                    self.field(
                        &format!("{at}.items"),
                        F::List,
                        &o["items"],
                        depth,
                        vars,
                        kind,
                    );
                }
                Value::Array(list) => {
                    for o in list {
                        if let Some(l) = Text::parse(&o["label"]) {
                            self.text(at, &l, vars);
                        } else {
                            self.bad(at, "options: { value, label }");
                        }
                    }
                }
                _ => self.bad(at, "options: a list, a $path or { items, value, label }"),
            },
        }
    }
}

impl Reply {
    /// Da `ui` di una risposta, controllato come ui.json: le sorgenti esistono, `then` è una rotta
    /// dell'estensione con il suo metodo e c'è solo con `confirm`, i testi sono nel catalogo
    pub fn read(v: &Value, ui: &Ui, ctx: &Context) -> Result<Reply, Vec<Problem>> {
        let m = v.as_object().ok_or_else(|| bad_at("ui", "an object"))?;
        let mut c = Check {
            ui,
            ctx,
            problems: vec![],
            nodes: 0,
            ids: HashSet::new(),
        };
        let mut r = Reply::default();
        for (k, x) in m {
            match k.as_str() {
                "toast" => {
                    let kind = x["kind"].as_str().unwrap_or("info");
                    if !["info", "success", "error"].contains(&kind) {
                        c.bad("ui.toast", "kind: info, success or error");
                    }
                    match Text::parse(&x["text"]) {
                        Some(t) => {
                            c.text("ui.toast", &t, &[]);
                            let detail = x.get("detail").and_then(Text::parse);
                            if let Some(d) = &detail {
                                c.text("ui.toast", d, &[]);
                            }
                            r.toast = Some(Toast {
                                text: t,
                                detail,
                                kind: kind.into(),
                            });
                        }
                        None => c.bad("ui.toast", "text"),
                    }
                }
                "reload" => {
                    let list: Vec<String> = x
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect();
                    // un backend serve più interfacce (la sezione, un widget): le sorgenti che
                    // questa non ha si lasciano stare
                    r.reload = Some(
                        list.into_iter()
                            .filter(|s| ui.data.contains_key(s))
                            .collect(),
                    );
                }
                "confirm" => match Confirm::parse(x) {
                    Ok(q) => r.confirm = Some(q),
                    Err(e) => c.bad("ui.confirm", e),
                },
                "then" => match Call::parse(x) {
                    Ok(call) => r.then = Some(call),
                    Err(e) => c.bad("ui.then", e),
                },
                "set" => match x.as_object() {
                    Some(s) => {
                        r.set = s
                            .iter()
                            .filter(|(k, _)| ui.state.contains_key(*k))
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect();
                    }
                    None => c.bad("ui.set", "an object"),
                },
                "close" => r.close = x.as_bool().unwrap_or(false),
                "open" => match x.as_str() {
                    Some(d) if ui.dialogs.contains_key(d) => r.open = Some(d.into()),
                    Some(_) => {}
                    _ => c.bad("ui.open", "a dialog name"),
                },
                _ => c.bad("ui", format!("unknown field {k:?}")),
            }
        }
        match (&r.confirm, &r.then) {
            (Some(q), Some(call)) => c.action(
                "ui.confirm",
                &Action::Call {
                    call: Box::new(call.clone()),
                    confirm: Some(Box::new(q.clone())),
                },
                &[],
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
