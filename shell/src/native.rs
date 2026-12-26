//! Le sezioni descritte dentro la shell: caricate da Kelbo (ui.json, rotte, cataloghi),
//! compilate insieme alla shell, e il loro ciclo: richieste in thread, risultati sul ciclo di
//! Slint, domande e toast della shell.

use crate::icons::Sprite;
use crate::section::codegen::{self, Hosted};
use crate::section::{FieldInput, Section, resolve};
use kelbo_ui_model::{Action, Call, Confirm, Context};
use serde_json::{Map, Value, json};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use slint_interpreter::{ComponentInstance, Struct, Value as SV};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

pub struct Runtime {
    pub ui: ComponentInstance,
    pub sections: Vec<Section>,
    sprite: Sprite,
    toast_timer: Timer,
    /// la domanda aperta: (sezione, chiamata, domanda, variabili)
    pending: Option<(usize, Call, Confirm, Map<String, Value>)>,
    /// la shell apre un'altra sezione (`{ "section": … }`)
    pub open_section: Box<dyn Fn(String)>,
    timers: Vec<Timer>,
    /// dove stanno i blocchi web mostrati, (sezione, blocco) → rettangolo logico e ultima volta
    pub web_spots: HashMap<(usize, usize), WebSpot>,
    /// i messaggi per le pagine dei blocchi (azione `web`): (sezione, id del blocco, messaggio)
    pub web_messages: Vec<(usize, String, Value)>,
}

/// Il posto di un blocco web nella finestra, detto dalla sezione ogni 100 ms
#[derive(Clone, Copy)]
pub struct WebSpot {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub seen: std::time::Instant,
}

thread_local! {
    static RT: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

pub fn with_rt<R>(f: impl FnOnce(&mut Runtime) -> R) -> Option<R> {
    RT.with(|r| r.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn install(rt: Runtime) {
    RT.with(|r| *r.borrow_mut() = Some(rt));
}

pub fn uninstall() {
    RT.with(|r| r.borrow_mut().take());
}

fn http(method: &str, url: &str, body: Option<Value>) -> Result<(u16, Value), String> {
    let req = ureq::request(method, url).timeout(Duration::from_secs(60));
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

/// Carica la sezione descritta di un'estensione (o un suo widget, `widget`: la voce di
/// `widgets` del manifest): ui.json, cataloghi, rotte; il sorgente Slint
pub fn load(
    base: &str,
    m: &Value,
    lang: &str,
    core: &Map<String, Value>,
    prefix: &str,
    hosted: &[Hosted],
    widget: Option<&Value>,
) -> Result<(Section, String), String> {
    let code = m["code"].as_str().ok_or("code")?.to_string();
    let file = match widget {
        Some(w) => w["ui"].as_str().ok_or("widgets.ui")?,
        None => m["frontend"]["ui"].as_str().ok_or("frontend.ui")?,
    };
    let get = |path: &str| -> Result<Value, String> {
        let (s, v) = http("GET", &format!("{base}{path}"), None)?;
        if s >= 400 {
            return Err(format!("{path}: HTTP {s}"));
        }
        Ok(v)
    };
    let ui_json = get(&format!("/ext/{code}/{file}"))?;
    let it = get(&format!("/ext/{code}/i18n/it.json")).unwrap_or(json!({}));
    let ctx = Context::from_parts(&m["routes"], &m["frontend"]["web"], &it);
    let ui = kelbo_ui_model::from_value(&ui_json, &ctx).map_err(|p| {
        p.iter()
            .map(|p| format!("{}: {}", p.at, p.what))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let mut catalog = core.clone();
    let ext = if lang == "it" {
        it
    } else {
        get(&format!("/ext/{code}/i18n/{lang}.json")).unwrap_or(it)
    };
    if let Value::Object(e) = ext {
        catalog.extend(e);
    }
    let (src, plan) = {
        let cat = catalog.clone();
        codegen::generate(
            &ui,
            prefix,
            &move |k| resolve(&cat, k, &Map::new()),
            hosted,
            widget.is_some(),
        )
    };
    let mut state = ui.state.clone();
    for (k, v) in &plan.extra_state {
        state.insert(k.clone(), v.clone());
    }
    let scopes = plan.scopes.len();
    Ok((
        Section {
            code: code.clone(),
            prefix: prefix.to_string(),
            ui,
            ctx,
            plan,
            catalog,
            base: format!("{base}/api/ext/{code}"),
            lang: lang.to_string(),
            state,
            data: Map::new(),
            wanted: HashMap::new(),
            vars: vec![HashMap::new(); scopes],
            dialog: String::new(),
            widget: widget.map(|w| format!("{code}/{}", w["id"].as_str().unwrap_or(""))),
        },
        src,
    ))
}

impl Runtime {
    pub fn new(
        ui: ComponentInstance,
        sections: Vec<Section>,
        sprite: Sprite,
        open_section: Box<dyn Fn(String)>,
    ) -> Runtime {
        Runtime {
            ui,
            sections,
            sprite,
            toast_timer: Timer::default(),
            pending: None,
            open_section,
            timers: vec![],
            web_spots: HashMap::new(),
            web_messages: vec![],
        }
    }

    /// La pagina di un blocco web: indirizzo (con i `params` nella query e la lingua) e i
    /// parametri calcolati dallo stato, per accorgersi quando cambiano
    pub fn web_page(&self, idx: usize, w: usize) -> Option<(String, Value)> {
        let s = self.sections.get(idx)?;
        let plan = s.plan.webs.get(w)?;
        let params = match &plan.params {
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, v)| (k.clone(), s.eval(v, &Map::new())))
                    .collect(),
            ),
            _ => json!({}),
        };
        let server = s
            .base
            .strip_suffix(&format!("/api/ext/{}", s.code))
            .unwrap_or(&s.base);
        // un modulo (`.js`) lo monta la shell web con il ctx delle estensioni; il resto è una pagina
        let mut url = if plan.src.ends_with(".js") {
            format!(
                "{server}/?embed=1&block={}&lang={}",
                crate::section::encode(&format!("{}/{}", s.code, plan.src)),
                crate::section::encode(&s.lang)
            )
        } else {
            format!(
                "{server}/ext/{}/{}?lang={}",
                s.code,
                plan.src,
                crate::section::encode(&s.lang)
            )
        };
        for (k, v) in params.as_object().into_iter().flatten() {
            let text = match v {
                Value::String(t) => t.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            url.push_str(&format!(
                "&{}={}",
                crate::section::encode(k),
                crate::section::encode(&text)
            ));
        }
        Some((url, params))
    }

    /// Un dialogo o una domanda della sezione è aperto: i blocchi web, che starebbero sopra,
    /// si nascondono finché si chiude
    pub fn overlay_open(&self, idx: usize) -> bool {
        self.sections.get(idx).is_some_and(|s| !s.dialog.is_empty())
            || self.pending.as_ref().is_some_and(|p| p.0 == idx)
    }

    /// Una pagina di un blocco chiede qualcosa alla sezione: `{ ui }` come una risposta
    /// (messaggio, stato, dialoghi, sorgenti da ricaricare, domanda)
    /// Una sezione descritta aperta da un'altra con dei parametri: vanno nello stato `open`
    /// (un blocco web li riceve fra i suoi `params`, es. `"goto": "$state.open"`)
    pub fn open_with(&mut self, code: &str, params: Value) {
        if let Some(i) = self.index(code) {
            self.web_reply(i, json!({ "ui": { "set": { "open": params } } }));
        }
    }

    pub fn web_reply(&mut self, idx: usize, body: Value) {
        if idx < self.sections.len() {
            self.answered(idx, 200, body);
        }
    }

    fn icon(&mut self, name: &str) -> slint::Image {
        self.sprite.image(name).unwrap_or_default()
    }

    /// Le icone statiche usate dalle sezioni, nel global Icons
    pub fn fill_icons(&mut self, names: &[String]) {
        for n in names {
            let img = self.icon(n);
            let _ = self
                .ui
                .set_global_property("Icons", &codegen::icon_prop(n), SV::Image(img));
        }
    }

    pub fn wire(&mut self, color: &dyn Fn(&str) -> slint::Color) {
        for (idx, s) in self.sections.iter().enumerate() {
            let p = s.prefix.clone();
            let _ = self
                .ui
                .set_global_property(&p, "ext", SV::Brush(color(&s.code).into()));
            let _ = self.ui.set_global_callback(&p, "act", move |args| {
                if let [SV::Number(i), SV::String(path)] = args {
                    let (i, path) = (*i as usize, path.to_string());
                    // dopo il callback: un'azione può cambiare le liste che l'hanno chiamata
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        with_rt(|rt| rt.act(idx, i, &path));
                    });
                }
                SV::Void
            });
            let _ = self.ui.set_global_callback(&p, "web-area", move |args| {
                if let [
                    SV::Number(w),
                    SV::Number(x),
                    SV::Number(y),
                    SV::Number(wd),
                    SV::Number(h),
                ] = args
                {
                    let spot = WebSpot {
                        x: *x,
                        y: *y,
                        w: *wd,
                        h: *h,
                        seen: std::time::Instant::now(),
                    };
                    let w = *w as usize;
                    with_rt(|rt| rt.web_spots.insert((idx, w), spot));
                }
                SV::Void
            });
            let _ = self.ui.set_global_callback(&p, "pick", move |args| {
                if let [SV::Number(k), SV::Number(i)] = args {
                    let (k, i) = (*k as usize, *i as usize);
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        with_rt(|rt| rt.pick(idx, k, i));
                    });
                }
                SV::Void
            });
            let _ = self.ui.set_global_callback(&p, "fedit", move |args| {
                if let [SV::Number(j), SV::String(path), SV::String(text)] = args {
                    let (j, path, text) = (*j as usize, path.to_string(), text.to_string());
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        with_rt(|rt| {
                            rt.sections[idx].field_input(j, &path, FieldInput::Text(text));
                        });
                    });
                }
                SV::Void
            });
            let _ = self.ui.set_global_callback(&p, "fpick", move |args| {
                if let [SV::Number(j), SV::String(path), SV::Number(i)] = args {
                    let (j, path, i) = (*j as usize, path.to_string(), *i as usize);
                    slint::Timer::single_shot(Duration::ZERO, move || {
                        with_rt(|rt| {
                            rt.sections[idx].field_input(j, &path, FieldInput::Pick(i));
                            rt.refresh(idx);
                            rt.sync(idx, None);
                        });
                    });
                }
                SV::Void
            });
            let _ = self.ui.set_global_callback(&p, "changed", move |_| {
                slint::Timer::single_shot(Duration::ZERO, move || {
                    with_rt(|rt| rt.changed(idx));
                });
                SV::Void
            });
            let _ = self.ui.set_global_callback(&p, "close-dialog", move |_| {
                slint::Timer::single_shot(Duration::ZERO, move || {
                    with_rt(|rt| {
                        rt.sections[idx].dialog.clear();
                        rt.refresh(idx);
                    });
                });
                SV::Void
            });
        }
        let _ = self.ui.set_callback("confirm-answer", |args| {
            let choice = match args {
                [SV::Number(n)] => *n as i32,
                _ => -1,
            };
            slint::Timer::single_shot(Duration::ZERO, move || {
                with_rt(|rt| rt.answer(choice));
            });
            SV::Void
        });
        // le sorgenti che si ricaricano da sole ogni N secondi
        let mut timers = vec![];
        for (idx, s) in self.sections.iter().enumerate() {
            let mut every: Vec<u64> =
                s.ui.data
                    .values()
                    .flat_map(|d| d.reload_on.iter())
                    .filter_map(|t| t.strip_prefix("every:")?.parse().ok())
                    .collect();
            every.sort();
            every.dedup();
            for secs in every {
                let t = Timer::default();
                t.start(TimerMode::Repeated, Duration::from_secs(secs), move || {
                    with_rt(|rt| rt.trigger(idx, &format!("every:{secs}"), true));
                });
                timers.push(t);
            }
        }
        self.timers = timers;
    }

    pub fn index(&self, code: &str) -> Option<usize> {
        self.sections
            .iter()
            .position(|s| s.code == code && s.widget.is_none())
    }

    /// Ricalcola e scrive gli slot della sezione
    pub fn refresh(&mut self, idx: usize) {
        let mut sec = std::mem::replace(&mut self.sections[idx], placeholder());
        let props = {
            let sprite = &self.sprite;
            sec.compute(&|n| sprite.image(n).unwrap_or_default())
        };
        for (name, v) in props {
            if let Err(e) = self.ui.set_global_property(&sec.prefix, &name, v) {
                eprintln!("{}.{name}: {e}", sec.prefix);
            }
        }
        self.sections[idx] = sec;
        self.host(idx);
    }

    /// I widget di una sezione che li ospita: posizioni nella griglia (4 colonne; s una, m due,
    /// l tutte) e il progetto nello stato di quelli mostrati
    fn host(&mut self, idx: usize) {
        let s = &self.sections[idx];
        let Some(plan) = &s.plan.widgets else {
            return;
        };
        let mut items: Vec<(usize, Value)> = s.vars[plan.scope]
            .iter()
            .filter_map(|(path, vars)| Some((path.parse().ok()?, vars.get(&plan.var)?.clone())))
            .collect();
        items.sort_by_key(|(i, _)| *i);
        let project = plan
            .project
            .as_ref()
            .map(|p| s.eval(p, &Map::new()))
            .unwrap_or(Value::Null);
        const COLS: usize = 4;
        const H: f64 = 260.0;
        const GAP: f64 = 14.0;
        let (mut col, mut row) = (0usize, 0usize);
        let mut place: HashMap<String, (usize, usize, usize, usize)> = HashMap::new();
        for (pos, item) in &items {
            // un widget che la shell non ha (senza ui.json) non prende posto
            let Some(key) = item["key"]
                .as_str()
                .filter(|k| plan.keys.iter().any(|x| x == k))
            else {
                continue;
            };
            let span = match item["size"].as_str() {
                Some("s") => 1,
                Some("l") => COLS,
                _ => 2,
            };
            if col + span > COLS {
                col = 0;
                row += 1;
            }
            place.insert(key.to_string(), (*pos, col, span, row));
            col += span;
        }
        let rows = if place.is_empty() { 0 } else { row + 1 };
        let prefix = s.prefix.clone();
        let mut sets: Vec<(String, SV)> = vec![
            ("wh".into(), SV::Number(rows as f64 * (H + GAP))),
            ("wn".into(), SV::Number(place.len() as f64)),
        ];
        let mut shown = vec![];
        for (j, key) in plan.keys.iter().enumerate() {
            let p = place.get(key);
            sets.push((format!("w{j}-on"), SV::Bool(p.is_some())));
            if let Some(&(pos, col, span, row)) = p {
                sets.push((format!("w{j}-x"), SV::Number(col as f64 / COLS as f64)));
                sets.push((format!("w{j}-w"), SV::Number(span as f64 / COLS as f64)));
                sets.push((format!("w{j}-y"), SV::Number(row as f64 * (H + GAP))));
                sets.push((format!("w{j}-h"), SV::Number(H)));
                sets.push((format!("w{j}-pos"), SV::Number(pos as f64)));
                shown.push(plan.prefixes[j].clone());
            }
        }
        for (name, v) in sets {
            let _ = self.ui.set_global_property(&prefix, &name, v);
        }
        // il progetto nei widget mostrati: le loro sorgenti si caricano quando cambia
        for wp in shown {
            let Some(w) = self.sections.iter().position(|x| x.prefix == wp) else {
                continue;
            };
            if self.sections[w].state.get("project") != Some(&project) {
                self.sections[w]
                    .state
                    .insert("project".into(), project.clone());
                self.refresh(w);
                self.sync(w, None);
            }
        }
    }

    /// I widget mostrati da una sezione che li ospita
    fn hosted_shown(&self, idx: usize) -> Vec<usize> {
        let Some(plan) = &self.sections[idx].plan.widgets else {
            return vec![];
        };
        plan.prefixes
            .iter()
            .enumerate()
            .filter(|(j, _)| {
                matches!(
                    self.ui
                        .get_global_property(&self.sections[idx].prefix, &format!("w{j}-on")),
                    Ok(SV::Bool(true))
                )
            })
            .filter_map(|(_, p)| self.sections.iter().position(|x| &x.prefix == p))
            .collect()
    }

    /// Lo stato dei campi (input, checkbox) letto dal global
    fn read_binds(&mut self, idx: usize) {
        let s = &self.sections[idx];
        let mut out = vec![];
        for (name, _) in &s.plan.binds {
            if let Ok(v) = self
                .ui
                .get_global_property(&s.prefix, &format!("st-{name}"))
            {
                let j = match v {
                    SV::Bool(b) => json!(b),
                    // un cursore: intero quando lo è (passi di 1)
                    SV::Number(n) if n.fract() == 0.0 => json!(n as i64),
                    SV::Number(n) => json!(n),
                    SV::String(x) => {
                        // un numero nello stato iniziale resta un numero se lo si scrive come tale
                        let was_num = s.ui.state.get(name).is_some_and(Value::is_number);
                        match x.as_str().parse::<f64>() {
                            Ok(n) if was_num => json!(n),
                            _ => json!(x.as_str()),
                        }
                    }
                    _ => continue,
                };
                out.push((name.clone(), j));
            }
        }
        for (k, v) in out {
            self.sections[idx].state.insert(k, v);
        }
    }

    pub fn changed(&mut self, idx: usize) {
        self.read_binds(idx);
        self.refresh(idx);
        self.sync(idx, None);
    }

    /// Carica le sorgenti cambiate (e quelle del trigger)
    pub fn sync(&mut self, idx: usize, trigger: Option<&str>) {
        for (name, url) in self.sections[idx].due(trigger) {
            let Some(url) = url else {
                continue;
            };
            std::thread::spawn(move || {
                let r = http("GET", &url, None);
                let _ = slint::invoke_from_event_loop(move || {
                    with_rt(|rt| {
                        let s = &mut rt.sections[idx];
                        // una risposta per un indirizzo che non serve più si scarta
                        if s.wanted.get(&name) != Some(&Some(url)) {
                            return;
                        }
                        match r {
                            Ok((st, v)) if st < 400 => {
                                s.data.insert(name, v);
                                rt.refresh(idx);
                                // i dati possono cambiare i parametri di altre sorgenti
                                rt.sync(idx, None);
                            }
                            // un'altra estensione che non c'è: la sorgente resta vuota, senza avvisi
                            _ if s.ui.data.get(&name).is_some_and(|d| d.from.is_some()) => {
                                s.data.remove(&name);
                                rt.refresh(idx);
                            }
                            Ok((st, v)) => rt.error(st, &v),
                            Err(e) => rt.toast(e, true),
                        }
                    });
                });
            });
        }
    }

    pub fn trigger(&mut self, idx: usize, t: &str, only_listed: bool) {
        if t == "show" || t == "refresh" {
            for w in self.hosted_shown(idx) {
                self.trigger(w, t, true);
            }
        }
        if only_listed {
            let listed = self.sections[idx]
                .ui
                .data
                .values()
                .any(|d| d.reload_on.iter().any(|x| x == t));
            if !listed {
                return;
            }
        }
        self.sync(idx, Some(t));
    }

    /// Il vault sbloccato (o altro che cambia per tutti): ogni sezione ricarica le sue sorgenti
    pub fn refresh_all(&mut self) {
        for i in 0..self.sections.len() {
            self.trigger(i, "refresh", true);
        }
    }

    /// Un evento di Kelbo (`<codice>:<tipo>`): le sorgenti che lo aspettano si ricaricano
    pub fn event(&mut self, name: &str) {
        let Some((code, kind)) = name.split_once(':') else {
            return;
        };
        // gli eventi del core (`core:projects-changed`) arrivano a tutte le sezioni
        if code == "core" {
            for idx in 0..self.sections.len() {
                self.trigger(idx, &format!("event:core-{kind}"), true);
            }
            return;
        }
        for idx in 0..self.sections.len() {
            if self.sections[idx].code == code {
                self.trigger(idx, &format!("event:{kind}"), true);
            }
        }
    }

    fn error(&mut self, status: u16, body: &Value) {
        let msg = body["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {status}"));
        self.toast(msg, true);
    }

    pub fn toast(&mut self, text: String, error: bool) {
        let _ = self.ui.set_property("toast", SV::String(text.into()));
        let _ = self.ui.set_property("toast-error", SV::Bool(error));
        let weak = self.ui.as_weak();
        self.toast_timer
            .start(TimerMode::SingleShot, Duration::from_secs(4), move || {
                if let Some(ui) = weak.upgrade() {
                    let _ = ui.set_property("toast", SV::String(SharedString::new()));
                }
            });
    }

    fn act(&mut self, idx: usize, i: usize, path: &str) {
        self.read_binds(idx);
        if let Some((a, vars)) = self.sections[idx].action(i, path) {
            self.run(idx, a, vars);
        }
    }

    fn pick(&mut self, idx: usize, k: usize, i: usize) {
        if let Some((bind, v)) = self.sections[idx].option_value(k, i) {
            self.sections[idx].state.insert(bind, v);
            self.refresh(idx);
            self.sync(idx, None);
        }
    }

    pub fn run(&mut self, idx: usize, action: Action, vars: Map<String, Value>) {
        match action {
            Action::Reload(list) => {
                for name in list {
                    self.sections[idx].wanted.remove(&name);
                }
                self.sync(idx, None);
            }
            Action::Set(m) => {
                self.sections[idx].set(&m, &vars);
                self.refresh(idx);
                self.sync(idx, None);
            }
            Action::Open { dialog, set } => {
                self.sections[idx].set(&set, &vars);
                self.sections[idx].dialog = dialog;
                self.refresh(idx);
                self.sync(idx, None);
            }
            Action::Close => {
                self.sections[idx].dialog.clear();
                self.refresh(idx);
            }
            Action::Copy(v) => {
                let text = crate::section::raw(&self.sections[idx].eval(&v, &vars));
                match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
                    Ok(()) => {
                        let t = self.sections[idx].t("core.copied");
                        self.toast(t, false);
                    }
                    Err(e) => self.toast(e.to_string(), true),
                }
            }
            Action::Link(v) => {
                let url = crate::section::raw(&self.sections[idx].eval(&v, &vars));
                if url.starts_with("https://") || url.starts_with("http://") {
                    open_url(&url);
                }
            }
            Action::Section { code, set, open } => {
                // i valori si calcolano qui; vanno nello stato della sezione di destinazione
                let values: Map<String, Value> = set
                    .iter()
                    .map(|(k, v)| (k.clone(), self.sections[idx].eval(v, &vars)))
                    .collect();
                if let Some(j) = self.index(&code) {
                    let target = &mut self.sections[j];
                    target.state.extend(values);
                    if let Some(d) = open.filter(|d| target.ui.dialogs.contains_key(d)) {
                        target.dialog = d;
                    }
                    self.refresh(j);
                    self.sync(j, None);
                }
                (self.open_section)(code)
            }
            Action::Core(panel) => (self.open_section)(format!("\u{1}{panel}")),
            Action::Eyedropper(key) => {
                let hint = self.sections[idx].t("core.eyedropper.hint");
                crate::dropper::start(
                    self.ui.as_weak(),
                    hint,
                    move |hex| {
                        if let Some(hex) = hex {
                            with_rt(|rt| {
                                rt.web_reply(idx, json!({ "ui": { "set": { key: hex } } }))
                            });
                        }
                    },
                    move |error| {
                        with_rt(|rt| {
                            let mut p = Map::new();
                            p.insert("error".into(), json!(error));
                            let key = if cfg!(target_os = "macos") {
                                "core.eyedropper.failedMac"
                            } else {
                                "core.eyedropper.failed"
                            };
                            let t = rt.sections[idx].tp(key, &p);
                            rt.toast(t, true);
                        });
                    },
                );
            }
            Action::Web { id, message } => {
                let message = self.sections[idx].eval(&message, &vars);
                self.web_messages.push((idx, id, message));
            }
            Action::Do(list) => {
                for a in list {
                    self.run(idx, a, vars.clone());
                }
            }
            Action::Call { call, confirm } => match confirm {
                Some(c) => self.ask(idx, *call, *c, vars),
                None => self.call(idx, &call, vars),
            },
        }
    }

    fn ask(&mut self, idx: usize, call: Call, c: Confirm, vars: Map<String, Value>) {
        let s = &self.sections[idx];
        let (title, lines, buttons) = s.confirm_parts(&c, &vars);
        let cancel = s.t("core.action.cancel");
        let line = |(text, kind): (String, &str)| {
            SV::Struct(Struct::from_iter([
                ("text".to_string(), SV::String(text.into())),
                ("kind".to_string(), SV::String(kind.into())),
            ]))
        };
        let button = |(label, variant): (String, &str)| {
            SV::Struct(Struct::from_iter([
                ("label".to_string(), SV::String(label.into())),
                ("variant".to_string(), SV::String(variant.into())),
            ]))
        };
        let m = |v: Vec<SV>| SV::Model(ModelRc::new(VecModel::from(v)));
        let _ = self
            .ui
            .set_property("confirm-title", SV::String(title.into()));
        let _ = self
            .ui
            .set_property("confirm-lines", m(lines.into_iter().map(line).collect()));
        let _ = self.ui.set_property(
            "confirm-buttons",
            m(buttons.into_iter().map(button).collect()),
        );
        let _ = self
            .ui
            .set_property("confirm-cancel", SV::String(cancel.into()));
        let _ = self.ui.set_property("confirm-open", SV::Bool(true));
        self.pending = Some((idx, call, c, vars));
    }

    /// La risposta alla domanda: -1 annulla, l'ultimo pulsante conferma, gli altri sono le
    /// alternative (la stessa chiamata con i loro campi nel corpo)
    fn answer(&mut self, choice: i32) {
        let _ = self.ui.set_property("confirm-open", SV::Bool(false));
        let Some((idx, mut call, c, vars)) = self.pending.take() else {
            return;
        };
        let Ok(i) = usize::try_from(choice) else {
            return;
        };
        if let Some(alt) = c.alternatives.get(i) {
            for (k, v) in &alt.body {
                call.body.insert(k.clone(), v.clone());
            }
        } else if i != c.alternatives.len() {
            return;
        }
        self.call(idx, &call, vars);
    }

    pub fn answer_last(&mut self) {
        let last = self
            .pending
            .as_ref()
            .map(|(_, _, c, _)| c.alternatives.len() as i32);
        if let Some(l) = last {
            self.answer(l);
        }
    }

    fn call(&mut self, idx: usize, call: &Call, vars: Map<String, Value>) {
        let Some((method, url, body)) = self.sections[idx].request(call, &vars) else {
            return;
        };
        std::thread::spawn(move || {
            let r = http(&method, &url, body);
            let _ = slint::invoke_from_event_loop(move || {
                with_rt(|rt| match r {
                    Ok((s, v)) => rt.answered(idx, s, v),
                    Err(e) => rt.toast(e, true),
                });
            });
        });
    }

    /// La risposta di una chiamata: errore → toast; `ui` (toast, stato, dialoghi, domanda,
    /// sorgenti); senza `ui` si ricaricano tutte le sorgenti
    fn answered(&mut self, idx: usize, status: u16, body: Value) {
        if status >= 400 {
            self.error(status, &body);
            return;
        }
        let reply = match self.sections[idx].reply(&body) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("ui della risposta: {e}");
                self.toast(e, true);
                Default::default()
            }
        };
        let none = Map::new();
        if let Some(t) = &reply.toast {
            let s = &self.sections[idx];
            let mut text = s.text(&t.text, &none);
            if let Some(d) = &t.detail {
                text = format!("{text} · {}", s.text(d, &none));
            }
            self.toast(text, t.kind == "error");
        }
        // i valori della risposta sono già finali: niente percorsi
        for (k, v) in &reply.set {
            self.sections[idx].state.insert(k.clone(), v.clone());
        }
        if reply.close {
            self.sections[idx].dialog.clear();
        }
        if let Some(d) = reply.open {
            self.sections[idx].dialog = d;
        }
        let reload = reply
            .reload
            .unwrap_or_else(|| self.sections[idx].ui.data.keys().cloned().collect());
        for name in reload {
            self.sections[idx].wanted.remove(&name);
        }
        self.refresh(idx);
        self.sync(idx, None);
        if let (Some(q), Some(then)) = (reply.confirm, reply.then) {
            self.ask(idx, then, q, Map::new());
        }
    }
}

fn placeholder() -> Section {
    Section {
        code: String::new(),
        prefix: String::new(),
        ui: kelbo_ui_model::Ui {
            state: Map::new(),
            data: Default::default(),
            root: kelbo_ui_model::Node {
                kind: "spacer".into(),
                props: Map::new(),
                children: vec![],
                at: String::new(),
            },
            sidebar: None,
            dialogs: Default::default(),
        },
        ctx: Context::default(),
        plan: Default::default(),
        catalog: Map::new(),
        base: String::new(),
        lang: String::new(),
        state: Map::new(),
        data: Map::new(),
        wanted: HashMap::new(),
        vars: vec![],
        dialog: String::new(),
        widget: None,
    }
}

/// Apre un indirizzo nel browser del sistema
pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(url).spawn();
    if let Err(e) = r {
        eprintln!("{url}: {e}");
    }
}

/// Lo stream degli eventi di Kelbo (SSE), riga per riga, in un thread
pub fn listen(base: String) {
    std::thread::spawn(move || {
        loop {
            if let Ok(res) = ureq::get(&format!("{base}/api/core/events")).call() {
                use std::io::BufRead;
                let reader = std::io::BufReader::new(res.into_reader());
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    let Some(data) = line.strip_prefix("data: ") else {
                        continue;
                    };
                    let Ok(v) = serde_json::from_str::<Value>(data) else {
                        continue;
                    };
                    if let Some(name) = v["type"].as_str().map(str::to_string) {
                        let _ = slint::invoke_from_event_loop(move || {
                            with_rt(|rt| rt.event(&name));
                        });
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

/// Un passo di `--script` (prove e screenshot)
pub fn script(cmd: &str, select: &dyn Fn(String)) {
    if let Some(code) = cmd.strip_prefix("select=") {
        select(code.to_string());
        return;
    }
    with_rt(|rt| {
        if cmd == "answer" {
            rt.answer_last();
        } else if let Some(rest) = cmd.strip_prefix("set=") {
            let Some((target, value)) = rest.split_once('=') else {
                return;
            };
            let Some((code, name)) = target.split_once('.') else {
                return;
            };
            if let Some(i) = rt.index(code) {
                let v = serde_json::from_str(value).unwrap_or(json!(value));
                rt.sections[i].state.insert(name.to_string(), v);
                rt.refresh(i);
                rt.sync(i, None);
            }
        } else if let Some(rest) = cmd.strip_prefix("act=") {
            let mut parts = rest.splitn(3, '.');
            let (Some(code), Some(n)) = (parts.next(), parts.next()) else {
                return;
            };
            let path = parts.next().unwrap_or("");
            if let (Some(i), Ok(n)) = (rt.index(code), n.parse::<usize>()) {
                rt.act(i, n, path);
            }
        }
    });
}
