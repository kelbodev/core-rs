//! Renderer delle sezioni descritte (prova, docs/NATIVE-UI.md): legge ui.json, lo valida contro il
//! manifest e il catalogo dell'estensione (kelbo-ui-model), ne genera il sorgente Slint
//! (codegen.rs), lo compila con slint-interpreter e lo collega alle rotte vere di un Kelbo in
//! ascolto. La logica resta nel backend: qui solo stato, filtri, testi e chiamate.
//!
//! render --ui <ui.json> --ext <cartella dell'estensione> --kelbo http://127.0.0.1:<porta>
//!        [--lang it|en] [--theme dark|light|dim] [--shot <secondi>] [--print]

mod codegen;
#[path = "../../theme.rs"]
#[allow(dead_code)]
mod theme;

use codegen::{Cell, Plan};
use kelbo_ui_model::{Action, Context, Reply, Text, ToastKind, Ui, Variant, load};
use serde_json::{Map, Value, json};
use slint::{Brush, Color, ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use slint_interpreter::{ComponentInstance, Struct, Value as SV};
use std::cell::RefCell;
use std::time::Duration;

const LIB: &str = include_str!("lib.slint");
const CORE_IT: &str = include_str!("../../../../public/core/i18n/it.json");
const CORE_EN: &str = include_str!("../../../../public/core/i18n/en.json");

struct App {
    ui: ComponentInstance,
    model: Ui,
    ctx: Context,
    plan: Plan,
    catalog: Map<String, Value>,
    /// http://127.0.0.1:<porta>/api/ext/<codice>
    base: String,
    state: Map<String, Value>,
    data: Map<String, Value>,
    /// righe mostrate di ogni tabella, per i `$row` delle azioni
    shown: Vec<Vec<Value>>,
    pending: Option<(Action, Option<Value>)>,
    toast_timer: Timer,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.borrow_mut().as_mut().map(f))
}

fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

fn read_json(p: &std::path::Path) -> Result<Value, String> {
    let s = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&s).map_err(|e| format!("{}: {e}", p.display()))
}

/// Un valore come testo, come lo mostrava la sezione web: liste unite con `, `, vuoto `—`
fn show(v: &Value) -> String {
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

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn field<'a>(mut v: &'a Value, path: &str) -> &'a Value {
    for part in path.split('.').filter(|p| !p.is_empty()) {
        v = match v.get(part) {
            Some(x) => x,
            None => &Value::Null,
        };
    }
    v
}

impl App {
    /// `$state.x`, `$data.<sorgente>.…`, `$row.…`; un letterale resta com'è
    fn eval(&self, v: &Value, row: Option<&Value>) -> Value {
        if let Value::Object(m) = v
            && m.len() == 1
        {
            match m.iter().next() {
                Some((k, Value::Array(a))) if k == "$eq" && a.len() == 2 => {
                    return Value::Bool(self.eval(&a[0], row) == self.eval(&a[1], row));
                }
                Some((k, x)) if k == "$not" => return Value::Bool(!truthy(&self.eval(x, row))),
                _ => {}
            }
        }
        let Value::String(p) = v else {
            return match v {
                Value::Object(m) => Value::Object(
                    m.iter()
                        .map(|(k, x)| (k.clone(), self.eval(x, row)))
                        .collect(),
                ),
                Value::Array(a) => Value::Array(a.iter().map(|x| self.eval(x, row)).collect()),
                _ => v.clone(),
            };
        };
        let (head, rest) = p.split_once('.').unwrap_or((p.as_str(), ""));
        match head {
            "$state" => {
                let (name, sub) = rest.split_once('.').unwrap_or((rest, ""));
                field(self.state.get(name).unwrap_or(&Value::Null), sub).clone()
            }
            "$data" => {
                let (name, sub) = rest.split_once('.').unwrap_or((rest, ""));
                field(self.data.get(name).unwrap_or(&Value::Null), sub).clone()
            }
            "$row" => row.map(|r| field(r, rest).clone()).unwrap_or(Value::Null),
            _ => v.clone(),
        }
    }

    /// Un testo del catalogo, con i parametri e le forme plurali (`count`: one/other)
    fn text(&self, t: &Text, row: Option<&Value>) -> String {
        let (key, params) = match t {
            Text::Key(k) => (k.as_str(), Map::new()),
            Text::WithParams { key, params } => (
                key.as_str(),
                params
                    .iter()
                    .map(|(k, v)| (k.clone(), self.eval(v, row)))
                    .collect(),
            ),
        };
        resolve(&self.catalog, key, &params)
    }

    fn read_state(&mut self) {
        let names: Vec<String> = self.model.state.keys().cloned().collect();
        for n in names {
            if let Ok(v) = self.ui.get_property(&format!("s-{n}")) {
                let j = match v {
                    SV::Bool(b) => json!(b),
                    SV::Number(x) => json!(x),
                    SV::String(s) => json!(s.as_str()),
                    _ => continue,
                };
                self.state.insert(n, j);
            }
        }
    }

    fn set(&self, prop: &str, v: SV) {
        if let Err(e) = self.ui.set_property(prop, v) {
            eprintln!("{prop}: {e}");
        }
    }

    /// Ridisegna quello che dipende da stato e dati: tabelle (ricerca, filtri, conteggi), testi,
    /// valori, visibilità
    fn refresh(&mut self) {
        self.read_state();
        let mut shown = vec![];
        for tp in &self.plan.tables {
            let all = match self.eval(&json!(tp.rows), None) {
                Value::Array(a) => a,
                _ => vec![],
            };
            let q = tp
                .search
                .as_ref()
                .map(|s| {
                    show(&self.eval(&json!(s.query), None))
                        .replace('—', "")
                        .to_lowercase()
                })
                .unwrap_or_default();
            let rows: Vec<Value> = all
                .into_iter()
                .filter(|r| {
                    tp.filter.iter().all(|w| {
                        let active = w
                            .when
                            .as_ref()
                            .is_none_or(|p| truthy(&self.eval(&json!(p), None)));
                        !active || field(r, &w.field) == &w.is
                    })
                })
                .filter(|r| {
                    q.is_empty()
                        || tp.search.as_ref().is_some_and(|s| {
                            s.fields
                                .iter()
                                .any(|f| show(field(r, f)).to_lowercase().contains(&q))
                        })
                })
                .collect();
            if let Some(c) = &tp.count {
                self.state.insert(c.clone(), json!(rows.len()));
            }
            shown.push(rows);
        }
        // il conteggio va nello stato prima dei testi che lo usano
        for (tp, rows) in self.plan.tables.iter().zip(&shown) {
            if let Some(c) = &tp.count {
                self.set(&format!("s-{c}"), SV::Number(rows.len() as f64));
            }
            let model: Vec<SV> = rows
                .iter()
                .map(|r| {
                    let cells: Vec<SV> = tp
                        .cells
                        .iter()
                        .map(|c| match c {
                            Cell::Value(p) => {
                                SV::String(show(&self.eval(&json!(p), Some(r))).into())
                            }
                            Cell::Text(k) => {
                                SV::String(resolve(&self.catalog, k, &Map::new()).into())
                            }
                            Cell::Button { .. } => SV::String(SharedString::new()),
                        })
                        .collect();
                    let flags: Vec<SV> = tp
                        .cells
                        .iter()
                        .map(|c| match c {
                            Cell::Button { visible: Some(p) } => {
                                SV::Bool(truthy(&self.eval(&json!(p), Some(r))))
                            }
                            _ => SV::Bool(true),
                        })
                        .collect();
                    SV::Struct(Struct::from_iter([
                        (
                            "cells".to_string(),
                            SV::Model(ModelRc::new(VecModel::from(cells))),
                        ),
                        (
                            "shown".to_string(),
                            SV::Model(ModelRc::new(VecModel::from(flags))),
                        ),
                    ]))
                })
                .collect();
            self.set(&tp.prop, SV::Model(ModelRc::new(VecModel::from(model))));
        }
        self.shown = shown;
        for (p, t) in &self.plan.texts {
            self.set(p, SV::String(self.text(t, None).into()));
        }
        for (p, path) in &self.plan.values {
            self.set(p, SV::String(show(&self.eval(&json!(path), None)).into()));
        }
        for (p, path) in &self.plan.visibles {
            self.set(p, SV::Bool(truthy(&self.eval(&json!(path), None))));
        }
    }

    /// GET di una sorgente, in un thread; il risultato torna nel ciclo di Slint (metodo: si
    /// chiama già dentro with_app, che non si può riprendere)
    fn fetch(&self, source: String) {
        let Some(path) = self.model.data.get(&source).map(|s| s.get.clone()) else {
            return;
        };
        let url = format!("{}{path}", self.base);
        std::thread::spawn(move || {
            let r = http("GET", &url, None);
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|a| match r {
                    Ok((s, v)) if s < 400 => {
                        a.data.insert(source, v);
                        a.refresh();
                    }
                    Ok((s, v)) => a.answered(s, v),
                    Err(e) => a.toast(e, true),
                });
            });
        });
    }

    fn toast(&mut self, text: String, error: bool) {
        self.set("toast", SV::String(text.into()));
        self.set("toast-error", SV::Bool(error));
        let weak = self.ui.as_weak();
        self.toast_timer
            .start(TimerMode::SingleShot, Duration::from_secs(4), move || {
                if let Some(ui) = weak.upgrade() {
                    let _ = ui.set_property("toast", SV::String(SharedString::new()));
                }
            });
    }

    fn act(&mut self, id: &str, r: i32) {
        let Some(b) = self.plan.buttons.iter().find(|b| b.id == id) else {
            return;
        };
        let row = b
            .table
            .and_then(|t| self.shown.get(t)?.get(usize::try_from(r).ok()?).cloned());
        let action = b.action.clone();
        self.run(action, row);
    }

    fn run(&mut self, action: Action, row: Option<Value>) {
        match &action {
            Action::Reload { reload } => self.fetch(reload.clone()),
            Action::Call {
                confirm: Some(c), ..
            } => {
                let r = row.as_ref();
                let line = |text: String, kind: &str| {
                    SV::Struct(Struct::from_iter([
                        ("text".to_string(), SV::String(text.into())),
                        ("kind".to_string(), SV::String(kind.into())),
                    ]))
                };
                let mut lines = vec![];
                if let Some(t) = &c.text {
                    lines.push(line(self.text(t, r), "text"));
                }
                if let Some(v) = &c.code {
                    let code = show(&self.eval(v, r));
                    if !code.is_empty() {
                        lines.push(line(code, "code"));
                    }
                }
                for n in &c.notes {
                    if n.visible.as_ref().is_none_or(|v| truthy(&self.eval(v, r))) {
                        lines.push(line(self.text(&n.text, r), "note"));
                    }
                }
                let button = |label: String, v: Option<Variant>| {
                    SV::Struct(Struct::from_iter([
                        ("label".to_string(), SV::String(label.into())),
                        (
                            "variant".to_string(),
                            SV::String(codegen::variant(v).into()),
                        ),
                    ]))
                };
                // prima le alternative, ultimo (a destra) il pulsante principale
                let mut buttons: Vec<SV> = c
                    .alternatives
                    .iter()
                    .map(|a| button(self.text(&a.label, r), a.variant))
                    .collect();
                let ok = match &c.ok {
                    Some(t) => self.text(t, r),
                    None => resolve(&self.catalog, "core.action.confirm", &Map::new()),
                };
                buttons.push(button(ok, c.variant.or(Some(Variant::Primary))));
                let cancel = resolve(&self.catalog, "core.action.cancel", &Map::new());
                self.set("confirm-title", SV::String(self.text(&c.title, r).into()));
                self.set(
                    "confirm-lines",
                    SV::Model(ModelRc::new(VecModel::from(lines))),
                );
                self.set(
                    "confirm-buttons",
                    SV::Model(ModelRc::new(VecModel::from(buttons))),
                );
                self.set("confirm-cancel", SV::String(cancel.into()));
                self.set("confirm-open", SV::Bool(true));
                self.pending = Some((action, row));
            }
            Action::Call { call, .. } => {
                let body = self.eval(&Value::Object(call.body.clone()), row.as_ref());
                request(
                    call.method.to_uppercase(),
                    format!("{}{}", self.base, call.path),
                    Some(body),
                );
            }
        }
    }

    /// La risposta al dialogo: -1 annulla, l'ultimo pulsante conferma, gli altri sono le
    /// alternative (la stessa chiamata con i loro campi nel corpo)
    fn answer(&mut self, choice: i32) {
        self.set("confirm-open", SV::Bool(false));
        let Some((Action::Call { mut call, confirm }, row)) = self.pending.take() else {
            return;
        };
        let Ok(i) = usize::try_from(choice) else {
            return;
        };
        let alts = confirm.map(|c| c.alternatives).unwrap_or_default();
        if let Some(alt) = alts.get(i) {
            for (k, v) in &alt.body {
                call.body.insert(k.clone(), v.clone());
            }
        } else if i != alts.len() {
            return;
        }
        self.run(
            Action::Call {
                call,
                confirm: None,
            },
            row,
        );
    }

    /// La risposta di una chiamata: errore → toast; `ui` della risposta (toast, reload, confirm);
    /// senza `ui`, si ricaricano le sorgenti
    fn answered(&mut self, status: u16, body: Value) {
        if status >= 400 {
            let msg = body["error"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| format!("HTTP {status}"));
            self.toast(msg, true);
            return;
        }
        // cosa mostrare dopo lo decide il backend (`ui`), controllato come ui.json; una risposta
        // che non si legge si dice nel toast, e si ricarica tutto
        let reply = match body.get("ui") {
            None | Some(Value::Null) => Reply::default(),
            Some(v) => match Reply::read(v, &self.model, &self.ctx) {
                Ok(r) => r,
                Err(problems) => {
                    let what: Vec<String> = problems
                        .iter()
                        .map(|p| format!("{}: {}", p.at, p.what))
                        .collect();
                    eprintln!("ui della risposta: {}", what.join("; "));
                    self.toast(what.join("; "), true);
                    Reply::default()
                }
            },
        };
        if let Some(t) = &reply.toast {
            let mut text = self.text(&t.text, None);
            if let Some(d) = &t.detail {
                text = format!("{text} · {}", self.text(d, None));
            }
            self.toast(text, t.kind == Some(ToastKind::Error));
        }
        if let (Some(q), Some(then)) = (reply.confirm, reply.then) {
            self.run(
                Action::Call {
                    call: Box::new(then),
                    confirm: Some(Box::new(q)),
                },
                None,
            );
        }
        let reload = reply
            .reload
            .unwrap_or_else(|| self.model.data.keys().cloned().collect());
        for s in reload {
            self.fetch(s);
        }
    }
}

/// Testo del catalogo: chiave mancante → la chiave; forme plurali scelte da `count`; `{nome}`
fn resolve(cat: &Map<String, Value>, key: &str, params: &Map<String, Value>) -> String {
    let raw = match cat.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(forms)) => {
            let n = params.get("count").and_then(Value::as_f64).unwrap_or(0.0);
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
    let mut out = raw;
    for (k, v) in params {
        let s = match v {
            Value::String(s) => s.clone(),
            v => show(v),
        };
        out = out.replace(&format!("{{{k}}}"), &s);
    }
    out
}

fn request(method: String, url: String, body: Option<Value>) {
    std::thread::spawn(move || {
        let r = http(&method, &url, body);
        let _ = slint::invoke_from_event_loop(move || {
            with_app(|a| match r {
                Ok((s, v)) => a.answered(s, v),
                Err(e) => a.toast(e, true),
            });
        });
    });
}

fn http(method: &str, url: &str, body: Option<Value>) -> Result<(u16, Value), String> {
    let req = ureq::request(method, url).timeout(Duration::from_secs(30));
    let res = match body {
        Some(b) => req.send_json(b),
        None => req.call(),
    };
    let res = match res {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => return Err(e.to_string()),
    };
    let status = res.status();
    let v = res.into_json::<Value>().unwrap_or(Value::Null);
    Ok((status, v))
}

fn apply_theme(ui: &ComponentInstance, id: &str) {
    let dark = theme::parse(include_str!("../../../../public/core/shell.css"));
    let mut t = dark.clone();
    match id {
        "light" => t.extend(theme::parse(include_str!("../../../themes/light.css"))),
        "dim" => t.extend(theme::parse(include_str!("../../../themes/dim.css"))),
        _ => {}
    }
    for name in [
        "bg",
        "surface",
        "surface2",
        "border",
        "border-strong",
        "text",
        "muted",
        "accent",
        "on-accent",
        "danger",
        "success",
        "hover",
        "overlay",
        "shadow",
    ] {
        if let Some(theme::Rgba(r, g, b, a)) = t.get(name) {
            let c = Color::from_argb_u8(*a, *r, *g, *b);
            let _ = ui.set_global_property("Theme", name, SV::Brush(Brush::SolidColor(c)));
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (Some(ui_path), Some(ext), Some(kelbo)) = (arg("--ui"), arg("--ext"), arg("--kelbo"))
    else {
        return Err(
            "uso: render --ui <ui.json> --ext <cartella> --kelbo http://127.0.0.1:<porta>".into(),
        );
    };
    let lang = arg("--lang").unwrap_or_else(|| "it".into());
    let ext = std::path::PathBuf::from(ext);
    let manifest = read_json(&ext.join("setting.json"))?;
    let it = read_json(&ext.join("i18n/it.json"))?;
    // si valida sul catalogo italiano (la fonte), si mostra nella lingua scelta
    let ctx = Context::from_manifest(&manifest, &it);
    let model = load(&std::fs::read_to_string(&ui_path)?, &ctx).map_err(|problems| {
        problems
            .iter()
            .map(|p| format!("{}: {}", p.at, p.what))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let code = manifest["code"]
        .as_str()
        .ok_or("manifest senza code")?
        .to_string();
    let mut catalog: Map<String, Value> =
        serde_json::from_str(if lang == "en" { CORE_EN } else { CORE_IT })?;
    let ext_cat = if lang == "it" {
        it
    } else {
        read_json(&ext.join(format!("i18n/{lang}.json"))).unwrap_or(it)
    };
    if let Value::Object(m) = ext_cat {
        catalog.extend(m);
    }
    let title = manifest["name"][&lang]
        .as_str()
        .or(manifest["name"].as_str())
        .unwrap_or(&code)
        .to_string();
    let (src, plan) = {
        let cat = catalog.clone();
        codegen::generate(&model, &title, &move |k| resolve(&cat, k, &Map::new()))
    };
    let full = format!("{LIB}\n{src}");
    if std::env::args().any(|a| a == "--print") {
        println!("{full}");
        return Ok(());
    }

    let compiler = slint_interpreter::Compiler::default();
    let result = spin_on(compiler.build_from_source(full, "section.slint".into()));
    for d in result.diagnostics() {
        eprintln!("{d}");
    }
    let def = result
        .component("Section")
        .ok_or("sorgente generato non valido")?;
    let ui = def.create()?;
    apply_theme(&ui, arg("--theme").as_deref().unwrap_or("dark"));

    let state = model.state.clone();
    let sources: Vec<String> = model
        .data
        .iter()
        .filter(|(_, s)| s.reload_on.is_empty() || s.reload_on.iter().any(|t| t == "show"))
        .map(|(n, _)| n.clone())
        .collect();
    let base = format!("{}/api/ext/{code}", kelbo.trim_end_matches('/'));
    ui.set_callback("act", |args| {
        if let [SV::String(id), SV::Number(r)] = args {
            let id = id.to_string();
            let r = *r as i32;
            with_app(|a| a.act(&id, r));
        }
        SV::Void
    })?;
    ui.set_callback("changed", |_| {
        with_app(|a| a.refresh());
        SV::Void
    })?;
    ui.set_callback("confirm-answer", |args| {
        let choice = match args {
            [SV::Number(n)] => *n as i32,
            _ => -1,
        };
        with_app(|a| a.answer(choice));
        SV::Void
    })?;
    let handle = ui.clone_strong();
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            ui: handle,
            model,
            ctx,
            plan,
            catalog,
            base,
            state,
            data: Map::new(),
            shown: vec![],
            pending: None,
            toast_timer: Timer::default(),
        })
    });
    with_app(|a| a.refresh());
    with_app(|a| {
        for s in sources {
            a.fetch(s);
        }
    });
    let quit = Timer::default();
    if let Some(secs) = arg("--shot").and_then(|s| s.parse::<u64>().ok()) {
        quit.start(TimerMode::SingleShot, Duration::from_secs(secs), || {
            let _ = slint::quit_event_loop();
        });
    }
    // azioni scriptate per gli screenshot: --click <id>@<riga>@<secondi>
    let clicker = Timer::default();
    if let Some(c) = arg("--click") {
        let parts: Vec<String> = c.split('@').map(str::to_string).collect();
        if let [id, row, secs] = parts.as_slice() {
            let (id, row) = (id.clone(), row.parse::<i32>().unwrap_or(-1));
            clicker.start(
                TimerMode::SingleShot,
                Duration::from_secs(secs.parse().unwrap_or(3)),
                move || {
                    with_app(|a| a.act(&id, row));
                },
            );
        }
    }
    // --set <nome>=<valore>@<secondi>: scrive nello stato come farebbe l'utente; --confirm <secondi>: risponde sì
    let setter = Timer::default();
    if let Some(c) = arg("--set")
        && let Some((assign, secs)) = c.rsplit_once('@')
        && let Some((name, value)) = assign.split_once('=')
    {
        let (name, value) = (name.to_string(), value.to_string());
        setter.start(
            TimerMode::SingleShot,
            Duration::from_secs(secs.parse().unwrap_or(2)),
            move || {
                with_app(|a| {
                    a.set(&format!("s-{name}"), SV::String(value.clone().into()));
                    a.refresh();
                });
            },
        );
    }
    // --confirm <secondi>[@<pulsante>][,…]: preme un pulsante del dialogo (predefinito l'ultimo)
    let mut confirmers = vec![];
    for spec in arg("--confirm")
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
    {
        let (secs, button) = spec.split_once('@').unwrap_or((spec, ""));
        let secs: u64 = secs.parse().unwrap_or(0);
        let button: Option<i32> = button.parse().ok();
        let t = Timer::default();
        t.start(
            TimerMode::SingleShot,
            Duration::from_secs(secs),
            move || {
                with_app(|a| {
                    let last = a
                        .pending
                        .as_ref()
                        .and_then(|(act, _)| match act {
                            Action::Call {
                                confirm: Some(c), ..
                            } => Some(c.alternatives.len() as i32),
                            _ => None,
                        })
                        .unwrap_or(0);
                    a.answer(button.unwrap_or(last));
                });
            },
        );
        confirmers.push(t);
    }
    ui.run()?;
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}

/// La compilazione dell'interprete è un future che non aspetta niente: si esegue sul posto
fn spin_on<F: std::future::Future>(f: F) -> F::Output {
    use std::task::{Context as TaskCx, Poll, Waker};
    let mut f = std::pin::pin!(f);
    let mut cx = TaskCx::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}
