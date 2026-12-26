//! Da ui.json (già validato da kelbo-ui-model) al sorgente Slint della sezione. I testi senza
//! parametri diventano letterali (dal catalogo, con l'escape); quelli con parametri, i valori,
//! la visibilità dei pulsanti e le righe delle tabelle sono proprietà che il runtime riempie.

use kelbo_ui_model::{Action, Direction, Gap, Node, Search, Text, TextStyle, Ui, Variant, Where};
use serde_json::Value;

/// Quello che il runtime deve tenere aggiornato
#[derive(Default)]
pub struct Plan {
    /// (proprietà, testo con parametri)
    pub texts: Vec<(String, Text)>,
    /// (proprietà, percorso) per i `value` fuori dalle tabelle
    pub values: Vec<(String, String)>,
    /// (proprietà, percorso) per i pulsanti con `visible`
    pub visibles: Vec<(String, String)>,
    pub buttons: Vec<ButtonPlan>,
    pub tables: Vec<TablePlan>,
}

pub struct ButtonPlan {
    pub id: String,
    pub action: Action,
    /// indice in `tables` se il pulsante è in una cella
    pub table: Option<usize>,
}

pub enum Cell {
    Value(String),
    Text(String),
    Button { visible: Option<String> },
}

pub struct TablePlan {
    pub prop: String,
    pub rows: String,
    pub cells: Vec<Cell>,
    pub search: Option<Search>,
    pub filter: Vec<Where>,
    pub count: Option<String>,
}

pub type Resolve<'a> = &'a dyn Fn(&str) -> String;

struct Gen<'a> {
    out: String,
    plan: Plan,
    n: usize,
    t: Resolve<'a>,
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

fn gap(g: Option<Gap>) -> &'static str {
    match g {
        Some(Gap::Small) => "4px",
        Some(Gap::Large) => "16px",
        _ => "10px",
    }
}

fn text_style(s: Option<TextStyle>) -> &'static str {
    match s {
        Some(TextStyle::Muted) => "color: Theme.muted;",
        Some(TextStyle::Mono) => "color: Theme.text; font-family: \"monospace\";",
        Some(TextStyle::Title) => "color: Theme.text; font-weight: 700;",
        Some(TextStyle::Badge) => "color: Theme.accent;",
        _ => "color: Theme.text;",
    }
}

pub fn variant(v: Option<Variant>) -> &'static str {
    match v {
        Some(Variant::Primary) => "primary",
        Some(Variant::Danger) => "danger",
        _ => "ghost",
    }
}

/// Il peso di una colonna: i comandi e i testi in monospazio sono più larghi
fn weight(cell: &Node) -> f32 {
    match cell {
        Node::Value {
            style: Some(TextStyle::Mono),
            ..
        } => 3.0,
        Node::Value {
            style: Some(TextStyle::Title),
            ..
        } => 1.0,
        Node::Button { .. } => 1.0,
        _ => 1.4,
    }
}

impl Gen<'_> {
    fn id(&mut self, kind: &str) -> String {
        self.n += 1;
        format!("{kind}-{}", self.n)
    }

    fn text(&mut self, t: &Text) -> String {
        match t {
            Text::Key(k) => lit(&(self.t)(k)),
            Text::WithParams { .. } => {
                let p = self.id("t");
                self.plan.texts.push((p.clone(), t.clone()));
                format!("root.{p}")
            }
        }
    }

    fn node(&mut self, n: &Node, depth: usize) {
        let ind = "    ".repeat(depth);
        match n {
            Node::Column { children, gap: g } => {
                self.layout("VerticalLayout", gap(*g), children, depth)
            }
            Node::Row { children, gap: g } => {
                self.layout("HorizontalLayout", gap(*g), children, depth)
            }
            Node::Toolbar { children } => self.layout("HorizontalLayout", "10px", children, depth),
            Node::Split {
                direction,
                children,
                ..
            } => {
                let l = if *direction == Direction::Horizontal {
                    "HorizontalLayout"
                } else {
                    "VerticalLayout"
                };
                self.layout(l, "10px", children, depth)
            }
            Node::Text { text, style } => {
                let t = self.text(text);
                self.out.push_str(&format!(
                    "{ind}Text {{ text: {t}; {} font-size: Theme.font-size; vertical-alignment: center; }}\n",
                    text_style(*style)
                ));
            }
            Node::Value { value, style, .. } => {
                let p = self.id("val");
                self.plan
                    .values
                    .push((p.clone(), value.as_str().unwrap_or_default().to_string()));
                self.out.push_str(&format!(
                    "{ind}Text {{ text: root.{p}; {} font-size: Theme.font-size; vertical-alignment: center; }}\n",
                    text_style(*style)
                ));
            }
            Node::Input { bind, placeholder } => {
                let ph = placeholder
                    .as_ref()
                    .map(|p| self.text(p))
                    .unwrap_or_else(|| lit(""));
                self.out.push_str(&format!(
                    "{ind}KInput {{ placeholder: {ph}; text <=> root.s-{bind}; edited => {{ root.changed(); }} }}\n"
                ));
            }
            Node::Checkbox { bind, label } => {
                let l = self.text(label);
                self.out.push_str(&format!(
                    "{ind}KCheck {{ text: {l}; checked <=> root.s-{bind}; toggled => {{ root.changed(); }} }}\n"
                ));
            }
            Node::Button {
                label,
                variant: v,
                action,
                visible,
                ..
            } => {
                let id = self.id("b");
                let l = self.text(label);
                let vis = match visible {
                    Some(p) => {
                        let vp = self.id("v");
                        self.plan.visibles.push((vp.clone(), p.clone()));
                        format!(" visible: root.{vp};")
                    }
                    None => String::new(),
                };
                self.plan.buttons.push(ButtonPlan {
                    id: id.clone(),
                    action: action.clone(),
                    table: None,
                });
                self.out.push_str(&format!(
                    "{ind}KButton {{ text: {l}; variant: \"{}\";{vis} clicked => {{ root.act(\"{id}\", -1); }} }}\n",
                    variant(*v)
                ));
            }
            Node::Table {
                rows,
                columns,
                empty,
                search,
                filter,
                count,
            } => self.table(rows, columns, empty, search, filter, count, depth),
            // non ancora disegnati dalla prova: lo dice al posto loro
            Node::Tabs { .. } | Node::Select { .. } | Node::Web { .. } => {
                let what = match n {
                    Node::Tabs { .. } => "tabs",
                    Node::Select { .. } => "select",
                    _ => "web",
                };
                self.out.push_str(&format!(
                    "{ind}Text {{ text: \"[{what}: non ancora nella prova]\"; color: Theme.muted; }}\n"
                ));
            }
        }
    }

    fn layout(&mut self, kind: &str, spacing: &str, children: &[Node], depth: usize) {
        let ind = "    ".repeat(depth);
        self.out
            .push_str(&format!("{ind}{kind} {{\n{ind}    spacing: {spacing};\n"));
        for c in children {
            self.node(c, depth + 1);
        }
        self.out.push_str(&format!("{ind}}}\n"));
    }

    #[allow(clippy::too_many_arguments)]
    fn table(
        &mut self,
        rows: &str,
        columns: &[kelbo_ui_model::Column],
        empty: &Option<Text>,
        search: &Option<Box<Search>>,
        filter: &[Where],
        count: &Option<String>,
        depth: usize,
    ) {
        let ind = "    ".repeat(depth);
        let prop = self.id("rows");
        let index = self.plan.tables.len();
        let weights: Vec<f32> = columns.iter().map(|c| weight(&c.cell)).collect();
        let empty = empty
            .as_ref()
            .map(|e| self.text(e))
            .unwrap_or_else(|| lit(""));
        let mut head = String::new();
        let mut cells_src = String::new();
        let mut cells = vec![];
        for (c, col) in columns.iter().enumerate() {
            let w = weights[c];
            let h = col
                .header
                .as_ref()
                .map(|h| self.text(h))
                .unwrap_or_else(|| lit(""));
            head.push_str(&format!(
                "{ind}                Text {{ text: {h}; horizontal-stretch: {w}; min-width: 0px; preferred-width: 1px; color: Theme.muted; font-size: 12px; font-weight: 600; vertical-alignment: center; }}\n"
            ));
            match &col.cell {
                Node::Value { value, style, .. } => {
                    cells.push(Cell::Value(value.as_str().unwrap_or_default().to_string()));
                    cells_src.push_str(&format!(
                        "{ind}                        Text {{ text: row.cells[{c}]; horizontal-stretch: {w}; min-width: 0px; preferred-width: 1px; {} font-size: Theme.font-size; overflow: elide; vertical-alignment: center; }}\n",
                        text_style(*style)
                    ));
                }
                Node::Text { text, style } => {
                    let key = text.key().to_string();
                    cells.push(Cell::Text(key));
                    cells_src.push_str(&format!(
                        "{ind}                        Text {{ text: row.cells[{c}]; horizontal-stretch: {w}; min-width: 0px; preferred-width: 1px; {} font-size: Theme.font-size; overflow: elide; vertical-alignment: center; }}\n",
                        text_style(*style)
                    ));
                }
                Node::Button {
                    label,
                    variant: v,
                    action,
                    visible,
                    ..
                } => {
                    let id = self.id("b");
                    let l = self.text(label);
                    cells.push(Cell::Button {
                        visible: visible.clone(),
                    });
                    self.plan.buttons.push(ButtonPlan {
                        id: id.clone(),
                        action: action.clone(),
                        table: Some(index),
                    });
                    cells_src.push_str(&format!(
                        "{ind}                        Rectangle {{ horizontal-stretch: {w}; min-width: 0px; preferred-width: 1px;\n{ind}                            KButton {{ x: 0px; y: (parent.height - self.height) / 2; width: self.min-width; height: 24px; text: {l}; variant: \"{}\"; visible: row.shown[{c}]; clicked => {{ root.act(\"{id}\", r); }} }}\n{ind}                        }}\n",
                        variant(*v)
                    ));
                }
                _ => {
                    cells.push(Cell::Text(String::new()));
                    cells_src.push_str(&format!(
                        "{ind}                        Text {{ text: \"[cella non ancora nella prova]\"; horizontal-stretch: {w}; color: Theme.muted; }}\n"
                    ));
                }
            }
        }
        self.plan.tables.push(TablePlan {
            prop: prop.clone(),
            rows: rows.to_string(),
            cells,
            search: search.as_deref().cloned(),
            filter: filter.to_vec(),
            count: count.clone(),
        });
        self.out.push_str(&format!(
            "{ind}Rectangle {{
{ind}    min-height: 160px;
{ind}    vertical-stretch: 1;
{ind}    border-radius: Theme.radius;
{ind}    border-width: 1px;
{ind}    border-color: Theme.border;
{ind}    background: Theme.surface;
{ind}    clip: true;
{ind}    VerticalLayout {{
{ind}        Rectangle {{
{ind}            height: 32px;
{ind}            background: Theme.surface2;
{ind}            HorizontalLayout {{
{ind}                padding-left: 12px;
{ind}                padding-right: 12px;
{ind}                spacing: 8px;
{head}{ind}            }}
{ind}        }}
{ind}        Rectangle {{ height: 1px; background: Theme.border; }}
{ind}        if root.{prop}.length == 0: Text {{ height: 40px; text: {empty}; color: Theme.muted; font-size: Theme.font-size; horizontal-alignment: center; vertical-alignment: center; }}
{ind}        Flickable {{
{ind}            content-height: root.{prop}.length * 32px;
{ind}            for row[r] in root.{prop}: Rectangle {{
{ind}                y: r * 32px;
{ind}                height: 32px;
{ind}                background: r == root.cur-{prop} ? Theme.accent.with-alpha(0.18) : t.has-hover ? Theme.hover : transparent;
{ind}                t := TouchArea {{ clicked => {{ root.cur-{prop} = r; }} }}
{ind}                HorizontalLayout {{
{ind}                    padding-left: 12px;
{ind}                    padding-right: 12px;
{ind}                    spacing: 8px;
{cells_src}{ind}                }}
{ind}            }}
{ind}        }}
{ind}    }}
{ind}}}
"
        ));
    }
}

/// Il sorgente Slint della sezione (dopo lib.slint) e il piano per il runtime
pub fn generate(ui: &Ui, title: &str, t: Resolve) -> (String, Plan) {
    let mut g = Gen {
        out: String::new(),
        plan: Plan::default(),
        n: 0,
        t,
    };
    let mut body = std::mem::take(&mut g.out);
    g.node(&ui.root, 2);
    std::mem::swap(&mut body, &mut g.out);
    let mut props = String::new();
    for (name, v) in &ui.state {
        let (ty, init) = match v {
            Value::Bool(b) => ("bool", b.to_string()),
            Value::Number(n) => ("float", n.as_f64().unwrap_or(0.0).to_string()),
            Value::String(s) => ("string", lit(s)),
            _ => ("string", lit("")),
        };
        props.push_str(&format!("    in-out property <{ty}> s-{name}: {init};\n"));
    }
    for (p, _) in &g.plan.texts {
        props.push_str(&format!("    in property <string> {p};\n"));
    }
    for (p, _) in &g.plan.values {
        props.push_str(&format!("    in property <string> {p};\n"));
    }
    for (p, _) in &g.plan.visibles {
        props.push_str(&format!("    in property <bool> {p}: false;\n"));
    }
    for tp in &g.plan.tables {
        props.push_str(&format!(
            "    in property <[TRow]> {p};\n    in-out property <int> cur-{p}: -1;\n",
            p = tp.prop
        ));
    }
    let src = format!(
        "export component Section inherits Window {{
    title: {title};
    preferred-width: 1000px;
    preferred-height: 640px;
    background: Theme.bg;
{props}    callback act(string, int);
    callback changed();
    in property <bool> confirm-open;
    in property <string> confirm-title;
    in property <[CLine]> confirm-lines;
    in property <[CButton]> confirm-buttons;
    in property <string> confirm-cancel;
    callback confirm-answer(int);
    in property <string> toast;
    in property <bool> toast-error;
    VerticalLayout {{
        padding: 12px;
{body}    }}
    if root.confirm-open: KConfirm {{
        title: root.confirm-title;
        lines: root.confirm-lines;
        buttons: root.confirm-buttons;
        cancel: root.confirm-cancel;
        answer(i) => {{ root.confirm-answer(i); }}
    }}
    if root.toast != \"\": KToast {{
        x: (parent.width - self.width) / 2;
        y: parent.height - self.height - 16px;
        text: root.toast;
        error: root.toast-error;
    }}
}}
",
        title = lit(title)
    );
    (src, g.plan)
}
