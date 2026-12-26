//! Da ui.json (già validato da kelbo-ui-model) al sorgente Slint di una sezione.
//!
//! Ogni valore che cambia (un testo con parametri, un percorso, una condizione, una lista) è uno
//! *slot*: una proprietà del global della sezione (`S<n>`), o un campo della struttura delle righe
//! di una lista (`each`, `table`), che il runtime riempie. Le liste annidate sono strutture
//! annidate. I testi senza parametri diventano letterali dal catalogo. I pulsanti chiamano
//! `S<n>.act(<azione>, "<indici>")`, con gli indici delle liste in cui stanno.

use kelbo_ui_model::{Action, Node, Text, Ui};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

pub enum Expr {
    /// testo da mostrare (catalogo con parametri, o un valore come testo)
    Text(Text),
    /// un valore come testo, con il testo per il vuoto
    Show(Value, Option<Text>),
    Bool(Value),
    Num(Value),
    /// un valore come stringa grezza (un tono, un id)
    Raw(Value),
    Icon(Value),
    /// le righe di una lista: l'indice del suo scope
    Items(usize),
    /// le etichette di una select (indice in `selects`)
    Labels(usize),
    /// l'etichetta della scelta attuale di una select
    Current(usize),
    /// `#rrggbb` dai dati: se lo è, e il colore
    IsColor(Value),
    Color(Value),
    /// il valore di un campo di `fields` (oggetto dello stato, chiave della riga) come testo
    FieldValue(String),
    /// le etichette delle scelte di un campo di `fields`
    FieldOptions,
    /// l'etichetta della scelta attuale di un campo di `fields`
    FieldCurrent(String),
}

pub struct Slot {
    pub name: String,
    pub expr: Expr,
}

impl Slot {
    fn ty(&self, prefix: &str) -> String {
        match self.expr {
            Expr::Text(_)
            | Expr::Show(..)
            | Expr::Raw(_)
            | Expr::Current(_)
            | Expr::FieldValue(_)
            | Expr::FieldCurrent(_) => "string".into(),
            Expr::Bool(_) | Expr::IsColor(_) => "bool".into(),
            Expr::Color(_) => "color".into(),
            Expr::Num(_) => "float".into(),
            Expr::Icon(_) => "image".into(),
            Expr::Items(k) => format!("[{prefix}R{k}]"),
            Expr::Labels(_) | Expr::FieldOptions => "[string]".into(),
        }
    }
}

/// Uno scope: la sezione (0) o una lista, con le sue righe
pub struct Scope {
    pub parent: Option<usize>,
    /// nome della variabile della riga (`row`, `item`, `f`)
    pub var: String,
    /// percorso della lista, valutato nello scope genitore
    pub items: String,
    pub search: Option<Value>,
    pub filter: Vec<Value>,
    /// proprietà dello stato che riceve il numero di righe mostrate
    pub count: Option<String>,
    pub slots: Vec<Slot>,
}

pub struct SelectPlan {
    pub bind: String,
    pub options: Value,
}

#[derive(Default)]
pub struct Plan {
    pub scopes: Vec<Scope>,
    /// (azione, scope in cui sta)
    pub actions: Vec<(Action, usize)>,
    /// proprietà dello stato legate a un campo (input → string, checkbox → bool)
    pub binds: Vec<(String, &'static str)>,
    pub selects: Vec<SelectPlan>,
    pub icons: BTreeSet<String>,
    /// stato in più creato dal generatore (la scheda attiva di `tabs` senza `bind`)
    pub extra_state: Map<String, Value>,
    /// le azioni dei pulsanti dei dialoghi
    pub dialogs: Vec<String>,
    pub widgets: Option<WidgetsPlan>,
    /// i nodi `fields`: (oggetto dello stato, scope della lista dei campi)
    pub fields: Vec<(String, usize)>,
    /// i blocchi web (`web`), nell'ordine dell'indice che la sezione manda con `web-area`
    pub webs: Vec<WebPlan>,
}

/// Un blocco web: la pagina (`src`, un file di `frontend.web`) e i suoi `params`, calcolati
/// dallo stato della sezione
#[derive(Clone)]
pub struct WebPlan {
    pub id: String,
    pub src: String,
    pub params: Value,
}

pub type Resolve<'a> = &'a dyn Fn(&str) -> String;

/// Un widget di un'estensione che una sezione può ospitare (nodo `widgets`)
pub struct Hosted {
    /// `<codice>:<id>`
    pub key: String,
    /// il prefisso della sua sezione generata
    pub prefix: String,
    pub code: String,
    pub title: String,
    pub icon: String,
}

/// I widget ospitati da una sezione: lo scope della lista che li ordina e le loro chiavi
pub struct WidgetsPlan {
    pub scope: usize,
    pub var: String,
    pub project: Option<Value>,
    pub keys: Vec<String>,
    pub prefixes: Vec<String>,
}

struct Gen<'a> {
    /// prefisso della sezione (`S3`): global, strutture e componente
    p: String,
    plan: Plan,
    n: usize,
    t: Resolve<'a>,
    hosted: &'a [Hosted],
    /// proprietà del global in più (la griglia dei widget)
    props: String,
}

/// Una stringa come letterale Slint
pub fn lit(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => {}
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Nome di un'icona di Lucide come proprietà del global Icons
pub fn icon_prop(name: &str) -> String {
    format!("i-{name}")
}

pub fn valid_icon(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn gap(g: Option<&str>) -> &'static str {
    match g {
        Some("none") => "0px",
        Some("small") => "4px",
        Some("large") => "16px",
        _ => "10px",
    }
}

fn pad(g: Option<&str>) -> &'static str {
    match g {
        Some("small") => "6px",
        Some("medium") => "12px",
        Some("large") => "20px",
        _ => "0px",
    }
}

fn align(a: Option<&str>) -> Option<&'static str> {
    Some(match a? {
        "start" => "start",
        "center" => "center",
        "end" => "end",
        "between" => "space-between",
        _ => "stretch",
    })
}

fn text_style(s: Option<&str>) -> &'static str {
    match s {
        Some("muted") => "color: Theme.muted;",
        Some("small") => "color: Theme.muted; font-size: Theme.font-size - 2px;",
        Some("mono") => "color: Theme.text; font-family: Theme.mono;",
        Some("title") | Some("strong") => "color: Theme.text; font-weight: 700;",
        Some("heading") => "color: Theme.text; font-weight: 700; font-size: 15px;",
        Some("badge") | Some("accent") => "color: Theme.accent;",
        Some("success") => "color: Theme.success;",
        Some("danger") => "color: Theme.danger;",
        Some("warning") => "color: Theme.warning;",
        _ => "color: Theme.text;",
    }
}

fn variant(v: Option<&str>) -> &'static str {
    match v {
        Some("primary") => "primary",
        Some("danger") => "danger",
        Some("plain") => "plain",
        _ => "ghost",
    }
}

pub fn variant_of(v: Option<&str>) -> &'static str {
    variant(v)
}

/// Componenti che si allargano in altezza: una colonna che li contiene non li allinea in alto
fn stretchy(n: &Node) -> bool {
    n.bool("stretch")
        || matches!(
            n.kind.as_str(),
            "table" | "log" | "split" | "web" | "tabs" | "spacer" | "empty" | "widgets"
        )
        || (matches!(n.kind.as_str(), "column" | "each") && n.bool("scroll"))
        || (n.kind == "input" && n.bool("multiline") && n.bool("stretch"))
}

impl Gen<'_> {
    fn id(&mut self) -> usize {
        self.n += 1;
        self.n
    }

    /// Il riferimento Slint a uno slot di uno scope
    fn reference(&self, scope: usize, name: &str) -> String {
        if scope == 0 {
            format!("{}.{name}", self.p)
        } else {
            format!("v{scope}.{name}")
        }
    }

    fn slot(&mut self, scope: usize, expr: Expr) -> String {
        let name = format!("x{}", self.id());
        self.plan.scopes[scope].slots.push(Slot {
            name: name.clone(),
            expr,
        });
        self.reference(scope, &name)
    }

    /// Gli indici delle liste da `scope` in su, come espressione Slint (`"\{i2}/\{i5}"`)
    fn path_expr(&self, scope: usize) -> String {
        let mut chain = vec![];
        let mut s = Some(scope);
        while let Some(k) = s {
            if k != 0 {
                chain.push(k);
            }
            s = self.plan.scopes[k].parent;
        }
        chain.reverse();
        if chain.is_empty() {
            return "\"\"".into();
        }
        let inner: Vec<String> = chain.iter().map(|k| format!("\\{{i{k}}}")).collect();
        format!("\"{}\"", inner.join("/"))
    }

    fn act(&mut self, a: Action, scope: usize) -> String {
        let i = self.plan.actions.len();
        self.plan.actions.push((a, scope));
        format!("{}.act({i}, {});", self.p, self.path_expr(scope))
    }

    fn text(&mut self, t: &Text, scope: usize) -> String {
        match t {
            Text::Key(k) => lit(&(self.t)(k)),
            _ => self.slot(scope, Expr::Text(t.clone())),
        }
    }

    fn text_field(&mut self, n: &Node, k: &str, scope: usize) -> String {
        match n.text(k) {
            Some(t) => self.text(&t, scope),
            None => lit(""),
        }
    }

    fn static_icon(&mut self, name: &str) -> String {
        if valid_icon(name) {
            self.plan.icons.insert(name.to_string());
            format!("Icons.{}", icon_prop(name))
        } else {
            "@image-url(\"\")".into()
        }
    }

    fn icon_value(&mut self, v: Option<&Value>, scope: usize) -> String {
        match v {
            Some(Value::String(s)) if !s.starts_with('$') => self.static_icon(&s.clone()),
            Some(v) => self.slot(scope, Expr::Icon(v.clone())),
            None => "@image-url(\"\")".into(),
        }
    }

    fn tone(&mut self, v: Option<&Value>, scope: usize) -> String {
        match v {
            Some(Value::String(s)) if !s.starts_with('$') => {
                format!("Theme.tone({}, {}.ext)", lit(s), self.p)
            }
            // dai dati: un tono, o un colore #rrggbb (il colore di un gruppo)
            Some(v) => {
                let name = self.slot(scope, Expr::Raw(v.clone()));
                let is = self.slot(scope, Expr::IsColor(v.clone()));
                let c = self.slot(scope, Expr::Color(v.clone()));
                format!("({is} ? {c} : Theme.tone({name}, {}.ext))", self.p)
            }
            None => format!("Theme.tone(\"muted\", {}.ext)", self.p),
        }
    }

    fn bind(&mut self, name: &str, ty: &'static str) -> String {
        if !self.plan.binds.iter().any(|(b, _)| b == name) {
            self.plan.binds.push((name.to_string(), ty));
        }
        format!("{}.st-{name}", self.p)
    }

    /// Un componente: il sorgente dell'elemento (con `visible` come `if`)
    fn node(&mut self, n: &Node, scope: usize, ind: usize) -> String {
        let pre = "    ".repeat(ind);
        let mut el = self.element(n, scope, ind);
        let mut extra = String::new();
        if n.bool("stretch") {
            extra.push_str("horizontal-stretch: 1; vertical-stretch: 1; ");
        }
        if let Some(w) = n.get("width").and_then(Value::as_f64) {
            extra.push_str(&format!("width: {w}px; "));
        }
        if let Some(h) = n.get("height").and_then(Value::as_f64) {
            extra.push_str(&format!("height: {h}px; "));
        }
        if !extra.is_empty()
            && let Some(i) = el.find('{')
        {
            // una proprietà che l'elemento ha già (prima del suo primo figlio) non si ripete
            let rest = &el[i + 1..];
            let head =
                format!(" {}", &rest[..rest.find('{').unwrap_or(rest.len())]).replace('\n', " ");
            let extra: String = extra
                .split("; ")
                .filter(|p| !p.is_empty())
                .filter(|p| {
                    let name = p.split(':').next().unwrap_or("");
                    !head.contains(&format!(" {name}:"))
                })
                .map(|p| format!("{p}; "))
                .collect();
            el.insert_str(i + 1, &format!(" {extra}"));
            // una larghezza fissa non va con la larghezza minima
            if extra.contains("width: ")
                && let Some(end) = el.find('\n').or(Some(el.len()))
            {
                let first = el[..end].replacen(" min-width: 0px;", "", 1);
                el.replace_range(..end, &first);
            }
        }
        match n.get("visible") {
            Some(v) => {
                let c = self.slot(scope, Expr::Bool(v.clone()));
                format!("{pre}if {c}: {}", el.trim_start())
            }
            None => el,
        }
    }

    fn children(&mut self, list: &[Node], scope: usize, ind: usize) -> String {
        list.iter().map(|c| self.node(c, scope, ind)).collect()
    }

    fn element(&mut self, n: &Node, scope: usize, ind: usize) -> String {
        let pre = "    ".repeat(ind);
        let p = self.p.clone();
        match n.kind.as_str() {
            "column" | "row" | "toolbar" => {
                let vertical = n.kind == "column";
                let kind = if vertical {
                    "VerticalLayout"
                } else {
                    "HorizontalLayout"
                };
                let spacing = gap(n.str("gap").or(if n.kind == "toolbar" {
                    Some("medium")
                } else {
                    None
                }));
                let default_align = if vertical {
                    if n.children.iter().any(stretchy) {
                        None
                    } else {
                        Some("start")
                    }
                } else if n
                    .children
                    .iter()
                    .any(|c| c.kind == "spacer" || c.kind == "progress" || c.bool("stretch"))
                {
                    // con `start` Slint non allarga i figli: lo spazio va a spacer e stretch
                    None
                } else {
                    Some("start")
                };
                let al = align(n.str("align")).or(default_align);
                let al = al.map(|a| format!(" alignment: {a};")).unwrap_or_default();
                let padding = pad(n.str("padding"));
                let body = self.children(&n.children, scope, ind + 1);
                if vertical && n.bool("scroll") {
                    let id = self.id();
                    format!(
                        "{pre}Flickable {{ vertical-stretch: 1; viewport-height: max(self.height, l{id}.preferred-height);\n{pre}    l{id} := VerticalLayout {{ width: parent.width; spacing: {spacing}; padding: {padding}; alignment: start;\n{body}{pre}    }}\n{pre}}}\n"
                    )
                } else {
                    format!(
                        "{pre}{kind} {{ spacing: {spacing}; padding: {padding};{al}\n{body}{pre}}}\n"
                    )
                }
            }
            "split" => {
                let vertical = n.str("direction") == Some("vertical");
                let kind = if vertical {
                    "VerticalLayout"
                } else {
                    "HorizontalLayout"
                };
                let sizes: Vec<f64> = n
                    .get("sizes")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_f64).collect())
                    .unwrap_or_default();
                let mut body = String::new();
                for (i, c) in n.children.iter().enumerate() {
                    let w = sizes.get(i).copied().unwrap_or(1.0);
                    let inner = self.node(c, scope, ind + 2);
                    let stretch = if vertical {
                        "vertical-stretch"
                    } else {
                        "horizontal-stretch"
                    };
                    let min = if vertical {
                        "min-height: 0px; preferred-height: 1px;"
                    } else {
                        "min-width: 0px; preferred-width: 1px;"
                    };
                    body.push_str(&format!(
                        "{pre}    VerticalLayout {{ {stretch}: {w}; {min}\n{inner}{pre}    }}\n"
                    ));
                    if i + 1 < n.children.len() {
                        let line = if vertical {
                            "height: 1px;"
                        } else {
                            "width: 1px;"
                        };
                        body.push_str(&format!(
                            "{pre}    Rectangle {{ {line} background: Theme.border; }}\n"
                        ));
                    }
                }
                format!("{pre}{kind} {{ spacing: 12px;\n{body}{pre}}}\n")
            }
            "tabs" => {
                let tabs = n
                    .get("tabs")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let bind = match n.str("bind") {
                    Some(b) => b.to_string(),
                    None => {
                        let b = format!("_tabs{}", self.id());
                        let first = tabs.first().and_then(|t| t["id"].as_str()).unwrap_or("");
                        self.plan.extra_state.insert(b.clone(), json!(first));
                        b
                    }
                };
                let cur = self.slot(scope, Expr::Raw(json!(format!("$state.{bind}"))));
                let mut head = String::new();
                let mut body = String::new();
                for t in &tabs {
                    let id = t["id"].as_str().unwrap_or("");
                    let label = Text::parse(&t["label"])
                        .map(|l| self.text(&l, scope))
                        .unwrap_or_else(|| lit(""));
                    let badge = match t.get("badge").and_then(Text::parse) {
                        Some(b) => self.text(&b, scope),
                        None => lit(""),
                    };
                    let mut set = Map::new();
                    set.insert(bind.clone(), json!(id));
                    let click = self.act(Action::Set(set), scope);
                    head.push_str(&format!(
                        "{pre}        KTab {{ text: {label}; badge: {badge}; ext: {p}.ext; active: {cur} == {}; clicked => {{ {click} }} }}\n",
                        lit(id)
                    ));
                    if let Ok(child) = kelbo_ui_model::build(&t["child"], &n.at) {
                        let inner = self.node(&child, scope, ind + 2);
                        body.push_str(&format!(
                            "{pre}    if {cur} == {}: VerticalLayout {{ vertical-stretch: 1;\n{inner}{pre}    }}\n",
                            lit(id)
                        ));
                    }
                }
                format!(
                    "{pre}VerticalLayout {{ spacing: 12px; vertical-stretch: 1;\n{pre}    VerticalLayout {{\n{pre}      HorizontalLayout {{ alignment: start;\n{head}{pre}      }}\n{pre}      Rectangle {{ height: 1px; background: Theme.border; }}\n{pre}    }}\n{body}{pre}}}\n"
                )
            }
            "card" => {
                let title = n.text("title");
                // un colore dai dati (#rrggbb o un tono): bordo e sfondo tinti, come un foglietto
                let (tint, fill) = if let Some(c) = n.get("color").cloned() {
                    let c = self.tone(Some(&c), scope);
                    (
                        format!("{c}.with-alpha(0.7)"),
                        format!("Theme.surface.mix({c}, 0.78)"),
                    )
                } else {
                    let t = match n.str("tone") {
                        Some(t) => format!("Theme.tone({}, {p}.ext).with-alpha(0.6)", lit(t)),
                        None => "Theme.border".into(),
                    };
                    (t, "Theme.surface".into())
                };
                let mut head = String::new();
                if title.is_some() || n.get("actions").is_some() {
                    let t = self.text_field(n, "title", scope);
                    let actions = match n.node("actions") {
                        Some(a) => self.node(&a, scope, ind + 3),
                        None => String::new(),
                    };
                    head = format!(
                        "{pre}        HorizontalLayout {{ spacing: 8px;\n{pre}            Text {{ text: {t}; color: Theme.text; font-weight: 700; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }}\n{actions}{pre}        }}\n"
                    );
                }
                let spacing = gap(n.str("gap"));
                let body = self.children(&n.children, scope, ind + 2);
                format!(
                    "{pre}KCard {{ tint: {tint}; fill: {fill};\n{pre}    VerticalLayout {{ padding: 14px; spacing: {spacing};\n{head}{body}{pre}    }}\n{pre}}}\n"
                )
            }
            "text" | "value" => {
                let t = if n.kind == "text" {
                    self.text_field(n, "text", scope)
                } else {
                    let v = n.get("value").cloned().unwrap_or(Value::Null);
                    self.slot(scope, Expr::Show(v, n.text("missing")))
                };
                let wrap = if n.bool("wrap") {
                    " wrap: word-wrap;"
                } else {
                    " overflow: elide;"
                };
                let ha = match n.str("align") {
                    Some("center") => " horizontal-alignment: center;",
                    Some("end") => " horizontal-alignment: right;",
                    _ => "",
                };
                let style = text_style(n.str("style"));
                let size = if style.contains("font-size") {
                    ""
                } else {
                    " font-size: Theme.font-size;"
                };
                format!(
                    "{pre}Text {{ text: {t}; {style}{size} vertical-alignment: center;{wrap}{ha} min-width: 0px; }}\n"
                )
            }
            "heading" => {
                let t = self.text_field(n, "text", scope);
                let icon = match n.str("icon") {
                    Some(i) => {
                        let img = self.static_icon(i);
                        format!(
                            "{pre}    KIcon {{ y: (parent.height - self.height) / 2; source: {img}; tint: {p}.ext; size: 18px; }}\n"
                        )
                    }
                    None => String::new(),
                };
                format!(
                    "{pre}HorizontalLayout {{ spacing: 8px; alignment: start;\n{icon}{pre}    Text {{ text: {t}; color: Theme.text; font-size: 16px; font-weight: 700; vertical-alignment: center; overflow: elide; }}\n{pre}}}\n"
                )
            }
            "icon" => {
                let img = self.icon_value(n.get("icon"), scope);
                let tint = self.tone(n.get("tone"), scope);
                let size = n.get("size").and_then(Value::as_f64).unwrap_or(16.0);
                // centrata in verticale, come il testo accanto (una cella di tabella, una riga)
                format!(
                    "{pre}VerticalLayout {{ alignment: center; KIcon {{ source: {img}; tint: {tint}; size: {size}px; }} }}\n"
                )
            }
            "badge" => {
                let t = self.text_field(n, "text", scope);
                let tint = self.tone(n.get("tone"), scope);
                format!("{pre}KBadge {{ text: {t}; tint: {tint}; }}\n")
            }
            "dot" => {
                let tint = self.tone(n.get("tone"), scope);
                format!(
                    "{pre}VerticalLayout {{ alignment: center; Rectangle {{ width: 8px; height: 8px; border-radius: 4px; background: {tint}; }} }}\n"
                )
            }
            "input" => {
                let bind = self.bind(n.str("bind").unwrap_or(""), "string");
                let ph = self.text_field(n, "placeholder", scope);
                let enter = match n.action("enter") {
                    Some(a) => self.act(a, scope),
                    None => String::new(),
                };
                let mono = n.bool("mono");
                let field = if n.bool("multiline") {
                    let rows = n.get("rows").and_then(Value::as_u64).unwrap_or(4);
                    let st = if n.bool("stretch") {
                        " vertical-stretch: 1; height: self.min-height; min-height: 80px;"
                    } else {
                        ""
                    };
                    format!(
                        "KArea {{ placeholder: {ph}; mono: {mono}; rows: {rows};{st} text <=> {bind}; edited => {{ {p}.changed(); }} }}"
                    )
                } else {
                    let pw = n.str("kind") == Some("password");
                    format!(
                        "KInput {{ placeholder: {ph}; password: {pw}; mono: {mono}; text <=> {bind}; edited => {{ {p}.changed(); }} accepted => {{ {enter} }} }}"
                    )
                };
                match n.text("label") {
                    Some(l) => {
                        let l = self.text(&l, scope);
                        format!(
                            "{pre}VerticalLayout {{ spacing: 4px;\n{pre}    Text {{ text: {l}; color: Theme.muted; font-size: Theme.font-size - 1px; }}\n{pre}    {field}\n{pre}}}\n"
                        )
                    }
                    None => format!("{pre}{field}\n"),
                }
            }
            "checkbox" => {
                let bind = self.bind(n.str("bind").unwrap_or(""), "bool");
                let l = self.text_field(n, "label", scope);
                let change = match n.action("change") {
                    Some(a) => self.act(a, scope),
                    None => String::new(),
                };
                format!(
                    "{pre}KCheck {{ text: {l}; checked <=> {bind}; toggled => {{ {p}.changed(); {change} }} }}\n"
                )
            }
            "select" => {
                let k = self.plan.selects.len();
                self.plan.selects.push(SelectPlan {
                    bind: n.str("bind").unwrap_or("").to_string(),
                    options: n.get("options").cloned().unwrap_or(Value::Null),
                });
                let labels = self.slot(scope, Expr::Labels(k));
                let cur = self.slot(scope, Expr::Current(k));
                let change = match n.action("change") {
                    Some(a) => self.act(a, scope),
                    None => String::new(),
                };
                let field = format!(
                    "KSelect {{ options: {labels}; current: {cur}; picked(i) => {{ {p}.pick({k}, i); {change} }} }}"
                );
                match n.text("label") {
                    Some(l) => {
                        let l = self.text(&l, scope);
                        format!(
                            "{pre}VerticalLayout {{ spacing: 4px;\n{pre}    Text {{ text: {l}; color: Theme.muted; font-size: Theme.font-size - 1px; }}\n{pre}    {field}\n{pre}}}\n"
                        )
                    }
                    None => format!("{pre}{field}\n"),
                }
            }
            "button" => {
                let l = self.text_field(n, "label", scope);
                let icon = match n.str("icon") {
                    Some(i) => self.static_icon(i),
                    None => "@image-url(\"\")".into(),
                };
                let enabled = match n.get("disabled") {
                    Some(v) => format!("!{}", self.slot(scope, Expr::Bool(v.clone()))),
                    None => "true".into(),
                };
                let click = match n.action("action") {
                    Some(a) => self.act(a, scope),
                    None => String::new(),
                };
                format!(
                    "{pre}KButton {{ text: {l}; icon: {icon}; variant: \"{}\"; small: {}; enabled: {enabled}; clicked => {{ {click} }} }}\n",
                    variant(n.str("variant")),
                    n.bool("small")
                )
            }
            "progress" => {
                let v = self.slot(
                    scope,
                    Expr::Num(n.get("value").cloned().unwrap_or(json!(0))),
                );
                let tint = match n.get("tone") {
                    Some(_) => self.tone(n.get("tone"), scope),
                    None => format!("{p}.ext"),
                };
                format!(
                    "{pre}VerticalLayout {{ alignment: center; horizontal-stretch: 1; KProgress {{ value: {v}; tint: {tint}; }} }}\n"
                )
            }
            "log" => {
                let v = n.get("value").cloned().unwrap_or(Value::Null);
                let t = self.slot(scope, Expr::Show(v, n.text("empty")));
                format!("{pre}KLog {{ text: {t}; follow: {}; }}\n", n.bool("follow"))
            }
            "empty" => {
                let icon = match n.str("icon") {
                    Some(i) => {
                        let img = self.static_icon(i);
                        format!(
                            "{pre}    HorizontalLayout {{ alignment: center; KIcon {{ source: {img}; size: 36px; tint: Theme.muted; }} }}\n"
                        )
                    }
                    None => String::new(),
                };
                let t = self.text_field(n, "text", scope);
                let hint = match n.text("hint") {
                    Some(h) => {
                        let h = self.text(&h, scope);
                        format!(
                            "{pre}    Text {{ text: {h}; color: Theme.muted; font-size: Theme.font-size - 1px; horizontal-alignment: center; wrap: word-wrap; }}\n"
                        )
                    }
                    None => String::new(),
                };
                let action = match n.node("action") {
                    Some(a) => {
                        let a = self.node(&a, scope, ind + 2);
                        format!("{pre}    HorizontalLayout {{ alignment: center;\n{a}{pre}    }}\n")
                    }
                    None => String::new(),
                };
                format!(
                    "{pre}VerticalLayout {{ alignment: center; spacing: 10px; vertical-stretch: 1; padding: 20px;\n{icon}{pre}    Text {{ text: {t}; color: Theme.muted; horizontal-alignment: center; wrap: word-wrap; }}\n{hint}{action}{pre}}}\n"
                )
            }
            "divider" => format!("{pre}Rectangle {{ height: 1px; background: Theme.border; }}\n"),
            "spacer" => {
                format!("{pre}Rectangle {{ horizontal-stretch: 1; vertical-stretch: 1; }}\n")
            }
            "kv" => {
                let l = self.text_field(n, "label", scope);
                let v = self.text_field(n, "value", scope);
                let mono = if n.bool("mono") {
                    " font-family: Theme.mono;"
                } else {
                    ""
                };
                format!(
                    "{pre}HorizontalLayout {{ spacing: 12px;\n{pre}    Text {{ text: {l}; color: Theme.muted; width: 160px; overflow: elide; }}\n{pre}    Text {{ text: {v}; color: Theme.text;{mono} horizontal-stretch: 1; wrap: word-wrap; }}\n{pre}}}\n"
                )
            }
            "section-head" => {
                let t = match n.text("title") {
                    Some(Text::Key(k)) => lit(&(self.t)(&k).to_uppercase()),
                    Some(t) => self.text(&t, scope),
                    None => lit(""),
                };
                let actions = match n.node("actions") {
                    Some(a) => self.node(&a, scope, ind + 2),
                    None => String::new(),
                };
                format!(
                    "{pre}VerticalLayout {{\n{pre}  HorizontalLayout {{ height: 40px; padding-left: 14px; padding-right: 10px; spacing: 6px;\n{pre}    Text {{ text: {t}; color: {p}.ext; font-size: 11px; font-weight: 700; letter-spacing: 0.6px; vertical-alignment: center; horizontal-stretch: 1; overflow: elide; }}\n{actions}{pre}  }}\n{pre}  Rectangle {{ height: 1px; background: Theme.border; }}\n{pre}}}\n"
                )
            }
            "swatch" => {
                let color = self.tone(n.get("color"), scope);
                let text = self.text_field(n, "text", scope);
                let ink = match n.get("textColor") {
                    Some(_) => self.tone(n.get("textColor"), scope),
                    None => "Theme.text".into(),
                };
                let selected = match n.get("selected") {
                    Some(v) => self.slot(scope, Expr::Bool(v.clone())),
                    None => "false".into(),
                };
                let (click, can) = match n.action("action") {
                    Some(a) => (self.act(a, scope), "true"),
                    None => (String::new(), "false"),
                };
                format!(
                    "{pre}KSwatch {{ fill: {color}; text: {text}; ink: {ink}; selected: {selected}; clickable: {can}; clicked => {{ {click} }} }}\n"
                )
            }
            "slider" => {
                let bind = self.bind(n.str("bind").unwrap_or(""), "float");
                let num = |k: &str, d: f64| n.get(k).and_then(Value::as_f64).unwrap_or(d);
                let (min, max, step) = (num("min", 0.0), num("max", 100.0), num("step", 1.0));
                let kind = match n.str("track") {
                    Some("hue") => 1,
                    Some("gradient") => 2,
                    _ => 0,
                };
                let from = match n.get("from") {
                    Some(_) => self.tone(n.get("from"), scope),
                    None => "transparent".into(),
                };
                let to = match n.get("to") {
                    Some(_) => self.tone(n.get("to"), scope),
                    None => format!("{p}.ext"),
                };
                let change = match n.action("change") {
                    Some(a) => self.act(a, scope),
                    None => String::new(),
                };
                format!(
                    "{pre}KSlider {{ value <=> {bind}; minimum: {min}; maximum: {max}; step: {step}; kind: {kind}; from: {from}; to: {to}; ext: {p}.ext; changed => {{ {p}.changed(); }} released => {{ {change} }} }}\n"
                )
            }
            "item" => {
                let title = self.text_field(n, "title", scope);
                let sub = self.text_field(n, "subtitle", scope);
                let badge = self.text_field(n, "badge", scope);
                let icon = self.icon_value(n.get("icon"), scope);
                let tint = self.tone(n.get("tone"), scope);
                let active = match n.get("active") {
                    Some(v) => self.slot(scope, Expr::Bool(v.clone())),
                    None => "false".into(),
                };
                let indent = match n.get("indent") {
                    Some(v) => self.slot(scope, Expr::Num(v.clone())),
                    None => "0".into(),
                };
                let click = match n.action("action") {
                    Some(a) => self.act(a, scope),
                    None => String::new(),
                };
                // `trailing`: componenti in fondo alla riga (pulsanti, un testo), sopra il clic della riga
                let trailing = match n.node("trailing") {
                    Some(t) => self.node(&t, scope, ind + 1),
                    None => String::new(),
                };
                format!(
                    "{pre}KItem {{ title: {title}; subtitle: {sub}; badge: {badge}; icon: {icon}; tint: {tint}; active: {active}; indent: {indent}; ext: {p}.ext; clicked => {{ {click} }}\n{trailing}{pre}}}\n"
                )
            }
            "each" => self.each(n, scope, ind),
            "table" => self.table(n, scope, ind),
            "web" => {
                // la pagina sta in una webview figlia della finestra, sopra questo rettangolo:
                // il timer dice alla shell dove sta finché il blocco è mostrato (con `if`, un
                // blocco nascosto smette di dirlo e la shell nasconde la sua webview)
                let w = self.plan.webs.len();
                self.plan.webs.push(WebPlan {
                    id: n.str("id").unwrap_or("").to_string(),
                    src: n.str("src").unwrap_or("").to_string(),
                    params: n.get("params").cloned().unwrap_or(Value::Null),
                });
                let p = &self.p;
                let r = format!("web{w}");
                format!(
                    "{pre}{r} := Rectangle {{ vertical-stretch: 1; horizontal-stretch: 1; min-height: 120px; background: Theme.bg;\n{pre}    Timer {{ interval: 100ms; running: true; triggered => {{ {p}.web-area({w}, {r}.absolute-position.x, {r}.absolute-position.y, {r}.width, {r}.height); }} }}\n{pre}}}\n"
                )
            }
            "widgets" => self.widgets(n, scope, ind),
            "fields" => self.fields(n, scope, ind),
            _ => format!(
                "{pre}Text {{ text: {}; color: Theme.danger; }}\n",
                lit(&n.kind)
            ),
        }
    }

    /// Una nuova lista figlia di `scope`
    fn list_scope(&mut self, n: &Node, scope: usize, items: &str, var: &str) -> usize {
        let k = self.plan.scopes.len();
        self.plan.scopes.push(Scope {
            parent: Some(scope),
            var: var.to_string(),
            items: items.to_string(),
            search: n.get("search").cloned(),
            filter: n
                .get("where")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            count: n.str("count").map(str::to_string),
            slots: vec![],
        });
        k
    }

    fn each(&mut self, n: &Node, scope: usize, ind: usize) -> String {
        let pre = "    ".repeat(ind);
        let var = n.str("as").unwrap_or("item").to_string();
        let k = self.list_scope(n, scope, n.str("items").unwrap_or(""), &var);
        let list = self.slot(scope, Expr::Items(k));
        let row = n.str("direction") != Some("column") && n.str("direction").is_some();
        let spacing = gap(n.str("gap").or(Some("none")));
        let kind = if row {
            "HorizontalLayout"
        } else {
            "VerticalLayout"
        };
        let body = if n.children.len() == 1 {
            self.node(&n.children[0], k, ind + 2)
        } else {
            let inner = self.children(&n.children, k, ind + 3);
            format!("{pre}        VerticalLayout {{ spacing: 8px;\n{inner}{pre}        }}\n")
        };
        let empty = match n.node("empty") {
            Some(e) => {
                let e = self.node(&e, scope, ind + 1);
                format!("{pre}    if {list}.length == 0: VerticalLayout {{\n{e}{pre}    }}\n")
            }
            None => String::new(),
        };
        // in riga, con figli che si allargano: le voci si dividono la larghezza
        let grow = row && n.children.iter().any(|c| c.bool("stretch"));
        let (align, item) = if grow {
            ("stretch", "horizontal-stretch: 1; min-width: 0px;")
        } else {
            ("start", "")
        };
        // a capo: le voci vanno nella riga successiva quando non ci stanno (allineate a sinistra)
        let wrap = n.str("direction") == Some("wrap");
        let (kind, align) = if wrap {
            (
                "FlexboxLayout",
                "start; flex-wrap: wrap; cross-axis-alignment: stretch",
            )
        } else {
            (kind, align)
        };
        let lay = format!(
            "{kind} {{ spacing: {spacing}; alignment: {align};\n{empty}{pre}    for v{k}[i{k}] in {list}: VerticalLayout {{ {item}\n{body}{pre}    }}\n{pre}}}"
        );
        if n.bool("scroll") {
            let id = self.id();
            format!(
                "{pre}Flickable {{ vertical-stretch: 1; viewport-height: max(self.height, l{id}.preferred-height);\n{pre}  l{id} := {}\n{pre}}}\n",
                lay.replacen('{', "{ width: parent.width;", 1)
            )
        } else {
            format!("{pre}{lay}\n")
        }
    }

    /// Campi decisi dai dati: per ogni descrizione un'etichetta e un campo (testo o scelta) che
    /// scrive nell'oggetto `bind` dello stato
    fn fields(&mut self, n: &Node, scope: usize, ind: usize) -> String {
        let pre = "    ".repeat(ind);
        let p = self.p.clone();
        let bind = n.str("bind").unwrap_or("").to_string();
        let k = self.list_scope(n, scope, n.str("items").unwrap_or(""), "field");
        let list = self.slot(scope, Expr::Items(k));
        let j = self.plan.fields.len();
        self.plan.fields.push((bind.clone(), k));
        let label = self.slot(k, Expr::Raw(json!("$field.label")));
        let kind = self.slot(k, Expr::Raw(json!("$field.type")));
        let hint = self.slot(k, Expr::Raw(json!("$field.hint")));
        let ph = self.slot(k, Expr::Raw(json!("$field.placeholder")));
        let val = self.slot(k, Expr::FieldValue(bind.clone()));
        let opts = self.slot(k, Expr::FieldOptions);
        let cur = self.slot(k, Expr::FieldCurrent(bind));
        let path = self.path_expr(k);
        format!(
            "{pre}VerticalLayout {{ spacing: 10px; alignment: start;
{pre}    for v{k}[i{k}] in {list}: VerticalLayout {{ spacing: 4px;
{pre}        if {kind} != \"checkbox\": Text {{ text: {label}; color: Theme.muted; font-size: Theme.font-size - 1px; }}
{pre}        if {kind} == \"checkbox\": KCheck {{ text: {label}; checked: {val} == \"true\"; toggled => {{ {p}.fedit({j}, {path}, self.checked ? \"true\" : \"false\"); }} }}
{pre}        if {kind} == \"select\": KSelect {{ options: {opts}; current: {cur}; picked(i) => {{ {p}.fpick({j}, {path}, i); }} }}
{pre}        if {kind} != \"select\" && {kind} != \"checkbox\": KInput {{ text: {val}; placeholder: {ph}; password: {kind} == \"password\"; mono: true; edited => {{ {p}.fedit({j}, {path}, self.text); }} }}
{pre}        if {hint} != \"\": Text {{ text: {hint}; color: Theme.muted; font-size: Theme.font-size - 1px; wrap: word-wrap; }}
{pre}    }}
{pre}}}\n"
        )
    }

    /// La griglia dei widget: ogni widget ospitato in un riquadro che il runtime posiziona
    /// (colonna, larghezza, riga in proporzione e pixel), visibile solo se nella lista
    fn widgets(&mut self, n: &Node, scope: usize, ind: usize) -> String {
        let pre = "    ".repeat(ind);
        let p = self.p.clone();
        let var = n.str("as").unwrap_or("w").to_string();
        let k = self.list_scope(n, scope, n.str("items").unwrap_or(""), &var);
        // la lista non si disegna: serve al runtime per le variabili dei pulsanti
        let _ = self.slot(scope, Expr::Items(k));
        let on_list = |a: Option<Action>, plan: &mut Plan| {
            a.map(|a| {
                plan.actions.push((a, k));
                plan.actions.len() - 1
            })
        };
        let resize = on_list(n.action("resize"), &mut self.plan);
        let remove = on_list(n.action("remove"), &mut self.plan);
        let empty = self.text_field(n, "empty", scope);
        let hosted: Vec<(String, String, String, String, String)> = self
            .hosted
            .iter()
            .map(|h| {
                (
                    h.key.clone(),
                    h.prefix.clone(),
                    h.code.clone(),
                    h.title.clone(),
                    h.icon.clone(),
                )
            })
            .collect();
        self.props
            .push_str("    in property <float> wh;\n    in property <int> wn;\n");
        let mut frames = String::new();
        for (j, (_, hp, code, title, icon)) in hosted.iter().enumerate() {
            for (name, ty) in [
                ("on", "bool"),
                ("x", "float"),
                ("w", "float"),
                ("y", "float"),
                ("h", "float"),
                ("pos", "int"),
            ] {
                self.props
                    .push_str(&format!("    in property <{ty}> w{j}-{name};\n"));
            }
            let open = self.act(
                Action::Section {
                    code: code.clone(),
                    set: Map::new(),
                    open: None,
                },
                0,
            );
            let icon = if valid_icon(icon) {
                self.static_icon(icon)
            } else {
                self.static_icon("layout-dashboard")
            };
            let button = |icon: &str, i: Option<usize>| match i {
                Some(i) => format!(
                    "{pre}            KButton {{ icon: Icons.{}; variant: \"plain\"; small: true; clicked => {{ {p}.act({i}, \"\\{{{p}.w{j}-pos}}\"); }} }}\n",
                    icon_prop(icon)
                ),
                None => String::new(),
            };
            for i in ["arrow-up-right", "maximize-2", "x"] {
                self.plan.icons.insert(i.to_string());
            }
            let (rb, xb) = (button("maximize-2", resize), button("x", remove));
            frames.push_str(&format!(
                "{pre}    if {p}.w{j}-on: Rectangle {{
{pre}        x: {p}.w{j}-x * (parent.width + 14px); y: {p}.w{j}-y * 1px;
{pre}        width: {p}.w{j}-w * (parent.width + 14px) - 14px; height: {p}.w{j}-h * 1px;
{pre}        background: Theme.surface; border-radius: 8px; border-width: 1px; border-color: Theme.border; clip: true;
{pre}        VerticalLayout {{
{pre}            HorizontalLayout {{ padding-left: 10px; padding-right: 6px; spacing: 6px; height: 36px;
{pre}                VerticalLayout {{ alignment: center; KIcon {{ source: {icon}; size: 15px; tint: {hp}.ext; }} }}
{pre}                Text {{ text: {}; color: Theme.text; font-weight: 700; font-size: Theme.font-size; vertical-alignment: center; overflow: elide; horizontal-stretch: 1; min-width: 0px; }}
{pre}                KButton {{ icon: Icons.i-arrow-up-right; variant: \"plain\"; small: true; clicked => {{ {open} }} }}
{rb}{xb}{pre}            }}
{pre}            Rectangle {{ height: 1px; background: Theme.border; }}
{pre}            {hp}Section {{ vertical-stretch: 1; }}
{pre}        }}
{pre}    }}
",
                lit(title)
            ));
        }
        self.plan.widgets = Some(WidgetsPlan {
            scope: k,
            var,
            project: n.get("project").cloned(),
            keys: hosted.iter().map(|h| h.0.clone()).collect(),
            prefixes: hosted.iter().map(|h| h.1.clone()).collect(),
        });
        format!(
            "{pre}Flickable {{ vertical-stretch: 1; horizontal-stretch: 1; viewport-width: self.width; viewport-height: max(self.height, {p}.wh * 1px);
{pre}    if {p}.wn == 0: Text {{ text: {empty}; color: Theme.muted; font-size: Theme.font-size; }}
{frames}{pre}}}\n"
        )
    }

    fn table(&mut self, n: &Node, scope: usize, ind: usize) -> String {
        let pre = "    ".repeat(ind);
        let p = self.p.clone();
        let var = n.str("as").unwrap_or("row").to_string();
        let cols = n
            .get("columns")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let k = self.list_scope(n, scope, n.str("rows").unwrap_or(""), &var);
        let rows = self.slot(scope, Expr::Items(k));
        let empty = self.text_field(n, "empty", scope);
        let width = |c: &Value| match c["width"].as_f64() {
            Some(w) => format!("width: {w}px;"),
            // limiti espliciti: quelli del contenuto (un badge, un pulsante) non decidono la
            // larghezza, così intestazione e celle restano allineate
            None => {
                "horizontal-stretch: 1; min-width: 0px; preferred-width: 1px; max-width: 100000px;"
                    .into()
            }
        };
        let mut head = String::new();
        let mut cells = String::new();
        // le colonne dei pulsanti (una cella che è un pulsante, o una riga di soli pulsanti)
        // stanno a destra, come l'ultima colonna delle tabelle web; `align` lo decide a mano
        let align = |c: &Value| {
            let buttons = |n: &Value| n["type"] == "button";
            let cell = &c["cell"];
            let auto = if buttons(cell)
                || (cell["type"] == "row"
                    && cell["children"]
                        .as_array()
                        .is_some_and(|ch| !ch.is_empty() && ch.iter().all(buttons)))
            {
                "end"
            } else {
                "start"
            };
            match c["align"].as_str() {
                Some("center") => "center",
                Some("end") => "end",
                Some("start") => "start",
                _ => auto,
            }
        };
        for (ci, c) in cols.iter().enumerate() {
            let w = width(c);
            let al = align(c);
            let cell =
                kelbo_ui_model::build(&c["cell"], &format!("{}.columns[{ci}].cell", n.at)).ok();
            if let Some(each) = c["each"].as_str() {
                let cvar = c["as"].as_str().unwrap_or("col").to_string();
                // intestazione: una lista nello scope della tabella; celle: una lista nella riga
                let hk = self.list_scope(
                    &Node {
                        kind: "each".into(),
                        props: Map::new(),
                        children: vec![],
                        at: String::new(),
                    },
                    scope,
                    each,
                    &cvar,
                );
                let hlist = self.slot(scope, Expr::Items(hk));
                let h = self.header(c, hk, ind + 5);
                head.push_str(&format!("{pre}                for v{hk}[i{hk}] in {hlist}: HorizontalLayout {{ {w}\n{h}{pre}                }}\n"));
                let ck = self.list_scope(
                    &Node {
                        kind: "each".into(),
                        props: Map::new(),
                        children: vec![],
                        at: String::new(),
                    },
                    k,
                    each,
                    &cvar,
                );
                let clist = self.slot(k, Expr::Items(ck));
                let body = cell.map(|c| self.node(&c, ck, ind + 7)).unwrap_or_default();
                cells.push_str(&format!("{pre}                        for v{ck}[i{ck}] in {clist}: HorizontalLayout {{ {w} alignment: {al};\n{body}{pre}                        }}\n"));
            } else {
                let h = self.header(c, scope, ind + 5);
                head.push_str(&format!(
                    "{pre}                HorizontalLayout {{ {w} alignment: {al};\n{h}{pre}                }}\n"
                ));
                let body = cell.map(|c| self.node(&c, k, ind + 7)).unwrap_or_default();
                cells.push_str(&format!("{pre}                        HorizontalLayout {{ {w} alignment: {al};\n{body}{pre}                        }}\n"));
            }
        }
        let (active, click) = {
            let a = match n.get("active") {
                Some(v) => self.slot(k, Expr::Bool(v.clone())),
                None => "false".into(),
            };
            let c = match n.action("action") {
                Some(a) => self.act(a, k),
                None => String::new(),
            };
            (a, c)
        };
        let id = self.id();
        // senza intestazioni nelle colonne niente riga in testa; `fit`: alta quanto le righe
        let headed = n.props["columns"]
            .as_array()
            .is_some_and(|cs| cs.iter().any(|c| c.get("header").is_some()));
        let head = if headed {
            format!(
                "{pre}        Rectangle {{
{pre}            height: 32px;
{pre}            background: Theme.surface2;
{pre}            HorizontalLayout {{
{pre}                padding-left: 12px;
{pre}                padding-right: 12px;
{pre}                spacing: 10px;
{head}{pre}            }}
{pre}        }}
{pre}        Rectangle {{ height: 1px; background: Theme.border; }}
"
            )
        } else {
            String::new()
        };
        let fit = n.props.get("fit").and_then(Value::as_bool) == Some(true);
        let size = if fit {
            format!("{pre}    vertical-stretch: 0;\n")
        } else {
            format!("{pre}    min-height: 120px;\n{pre}    vertical-stretch: 1;\n")
        };
        let flick = if fit {
            format!(
                "{pre}            vertical-stretch: 0;\n{pre}            height: l{id}.preferred-height;\n"
            )
        } else {
            format!("{pre}            vertical-stretch: 1;\n")
        };
        format!(
            "{pre}Rectangle {{
{size}
{pre}    border-radius: Theme.radius;
{pre}    border-width: 1px;
{pre}    border-color: Theme.border;
{pre}    background: Theme.surface;
{pre}    clip: true;
{pre}    VerticalLayout {{
{head}{pre}        if {rows}.length == 0: Text {{ height: 44px; text: {empty}; color: Theme.muted; horizontal-alignment: center; vertical-alignment: center; }}
{pre}        Flickable {{
{flick}{pre}            viewport-height: l{id}.preferred-height;
{pre}            l{id} := VerticalLayout {{
{pre}                width: parent.width;
{pre}                alignment: start;
{pre}                for v{k}[i{k}] in {rows}: Rectangle {{
{pre}                    min-height: 34px;
{pre}                    background: {active} ? {p}.ext.with-alpha(0.14) : t{id}.has-hover ? Theme.hover : transparent;
{pre}                    t{id} := TouchArea {{ clicked => {{ {click} }} }}
{pre}                    Rectangle {{ y: parent.height - 1px; height: 1px; background: Theme.border.with-alpha(0.5); }}
{pre}                    HorizontalLayout {{
{pre}                        padding-left: 12px;
{pre}                        padding-right: 12px;
{pre}                        padding-top: 4px;
{pre}                        padding-bottom: 4px;
{pre}                        spacing: 10px;
{cells}{pre}                    }}
{pre}                }}
{pre}            }}
{pre}        }}
{pre}    }}
{pre}}}
"
        )
    }

    fn header(&mut self, c: &Value, scope: usize, ind: usize) -> String {
        let pre = "    ".repeat(ind);
        match c.get("header") {
            Some(h @ Value::Object(o)) if o.contains_key("type") => {
                match kelbo_ui_model::build(h, "header") {
                    Ok(n) => self.node(&n, scope, ind),
                    Err(_) => String::new(),
                }
            }
            Some(h) => {
                let t = Text::parse(h)
                    .map(|t| self.text(&t, scope))
                    .unwrap_or_else(|| lit(""));
                format!(
                    "{pre}Text {{ text: {t}; color: Theme.muted; font-size: 12px; font-weight: 600; vertical-alignment: center; overflow: elide; }}\n"
                )
            }
            None => String::new(),
        }
    }
}

/// Il sorgente Slint di una sezione e il piano per il runtime. `prefix` distingue le sezioni
/// nello stesso sorgente (global `S<n>`, componente `S<n>Section`).
/// Il sorgente di una sezione (o di un widget, `widget`: senza margini) e il suo piano;
/// `hosted`: i widget che un nodo `widgets` può mostrare
pub fn generate(
    ui: &Ui,
    prefix: &str,
    t: Resolve,
    hosted: &[Hosted],
    widget: bool,
) -> (String, Plan) {
    let mut g = Gen {
        p: prefix.to_string(),
        plan: Plan::default(),
        n: 0,
        t,
        hosted,
        props: String::new(),
    };
    g.plan.scopes.push(Scope {
        parent: None,
        var: String::new(),
        items: String::new(),
        search: None,
        filter: vec![],
        count: None,
        slots: vec![],
    });
    let main = g.node(&ui.root, 0, 3);
    let side = ui.sidebar.as_ref().map(|s| g.node(s, 0, 3));
    let mut dialogs = String::new();
    for (name, d) in &ui.dialogs {
        g.plan.dialogs.push(name.clone());
        let title = g.text(&d.title, 0);
        let body = g.node(&d.body, 0, 2);
        let mut buttons = String::new();
        for b in &d.buttons {
            let label = g.text(&b.label, 0);
            let click = g.act(b.action.clone(), 0);
            let el = format!(
                "KButton {{ text: {label}; variant: \"{}\"; clicked => {{ {click} }} }}",
                variant(b.variant.as_deref())
            );
            match &b.visible {
                Some(v) => {
                    let c = g.slot(0, Expr::Bool(v.clone()));
                    buttons.push_str(&format!("            if {c}: {el}\n"));
                }
                None => buttons.push_str(&format!("            {el}\n")),
            }
        }
        let width = match d.size.as_str() {
            "small" => 420,
            "large" => 860,
            _ => 600,
        };
        dialogs.push_str(&format!(
            "    if {prefix}.dialog == {}: KDialog {{
        title: {title};
        box-width: {width}px;
        close => {{ {prefix}.close-dialog(); }}
        VerticalLayout {{ spacing: 12px;
{body}        }}
        HorizontalLayout {{ spacing: 8px; alignment: end;
{buttons}        }}
    }}
",
            lit(name)
        ));
    }

    // strutture delle liste: prima le più interne
    let mut structs = String::new();
    for k in (1..g.plan.scopes.len()).rev() {
        let fields: Vec<String> = g.plan.scopes[k]
            .slots
            .iter()
            .map(|s| format!("{}: {}", s.name, s.ty(prefix)))
            .collect();
        let fields = if fields.is_empty() {
            vec!["_: int".to_string()]
        } else {
            fields
        };
        structs.push_str(&format!(
            "struct {prefix}R{k} {{ {} }}\n",
            fields.join(", ")
        ));
    }
    let mut props = String::new();
    for s in &g.plan.scopes[0].slots {
        props.push_str(&format!("    in property <{}> {};\n", s.ty(prefix), s.name));
    }
    for (name, ty) in &g.plan.binds {
        props.push_str(&format!("    in-out property <{ty}> st-{name};\n"));
    }
    // una radice con `"padding": "none"` arriva ai bordi della sezione (un blocco web a tutta area)
    let bleed = ui.root.str("padding") == Some("none");
    let edge = if bleed { "0px" } else { "16px" };
    let body = match side {
        Some(side) => format!(
            "    HorizontalLayout {{
        Rectangle {{
            width: 260px;
            background: Theme.surface;
            VerticalLayout {{ alignment: stretch;
{side}            }}
            Rectangle {{ x: parent.width - 1px; width: 1px; background: Theme.border; }}
        }}
        VerticalLayout {{ padding: {edge}; horizontal-stretch: 1;
{main}        }}
    }}
"
        ),
        None => format!(
            "    VerticalLayout {{ padding: {};\n{main}    }}\n",
            if bleed {
                "0px"
            } else if widget {
                "10px"
            } else {
                "16px"
            }
        ),
    };
    let extra = g.props.clone();
    let src = format!(
        "{structs}
export global {prefix} {{
{props}{extra}    in property <color> ext: Theme.accent;
    in property <string> dialog;
    callback act(int, string);
    callback web-area(int, length, length, length, length);
    callback pick(int, int);
    callback fedit(int, string, string);
    callback fpick(int, string, int);
    callback changed();
    callback close-dialog();
}}

component {prefix}Section inherits Rectangle {{
{body}{dialogs}}}
"
    );
    (src, g.plan)
}

#[cfg(test)]
mod tests {
    use super::lit;

    /// Una sezione con un blocco web: il piano lo conta con i suoi parametri e il sorgente,
    /// con il timer che dice dove sta, compila
    #[test]
    fn blocco_web() {
        let manifest = serde_json::json!({ "frontend": { "web": ["page.html", "vendor/"] }, "backend": { "routes": [] } });
        // con una riga che ha pulsanti in fondo (`trailing`) e la radice senza margine
        let ui_json = serde_json::json!({ "version": 1, "state": { "who": "x" }, "root": { "type": "column", "padding": "none", "children": [
            { "type": "item", "title": "$state.who", "trailing": { "type": "row", "children": [
                { "type": "button", "label": "$state.who", "action": { "set": { "who": "y" } } } ] } },
            { "type": "web", "id": "term", "src": "page.html", "params": { "who": "$state.who" } } ] } });
        let ctx = kelbo_ui_model::Context::from_manifest(&manifest, &serde_json::json!({}));
        let ui = kelbo_ui_model::from_value(&ui_json, &ctx).expect("ui valido");
        let (src, plan) = super::generate(&ui, "S1", &|k| k.to_string(), &[], false);
        assert_eq!(plan.webs.len(), 1);
        assert_eq!(
            (plan.webs[0].id.as_str(), plan.webs[0].src.as_str()),
            ("term", "page.html")
        );
        assert_eq!(plan.webs[0].params["who"], "$state.who");
        assert!(
            src.contains("S1.web-area(0, web0.absolute-position.x"),
            "{src}"
        );
        assert!(src.contains("VerticalLayout { padding: 0px;"), "{src}");
        let full = format!(
            "{}\nexport global Icons {{}}\n{src}\nexport component T inherits Window {{ S1Section {{}} }}\n",
            crate::section::LIB
        );
        let compiler = slint_interpreter::Compiler::default();
        let mut fut = std::pin::pin!(compiler.build_from_source(full, "t.slint".into()));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        let result = loop {
            if let std::task::Poll::Ready(r) = fut.as_mut().poll(&mut cx) {
                break r;
            }
        };
        let errors: Vec<String> = result
            .diagnostics()
            .filter(|d| d.level() == slint_interpreter::DiagnosticLevel::Error)
            .map(|d| d.to_string())
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
    }

    #[test]
    fn graffe_nei_testi_letterali() {
        // in Slint "\{" apre un'espressione: una { del testo resta com'è
        assert_eq!(lit("{\"a\": 1}"), "\"{\\\"a\\\": 1}\"");
        assert_eq!(lit("a\\b\nc"), "\"a\\\\b\\nc\"");
    }
}
