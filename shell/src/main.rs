//! Shell nativa di Kelbo 3 (in prova). Header, schede e barra a destra sono di Slint; la sezione
//! attiva, finché non è descritta (ui.json), è la shell web in modalità embed in una webview
//! figlia della finestra, che occupa l'area `content`. Tutto passa dall'HTTP di Kelbo, come per
//! la pagina: elenco delle estensioni, layout (ordine delle schede, tema), cataloghi, icone.
//!
//! `kelbo-shell [--url http://127.0.0.1:<porta>] [--lang it|en] [--shot <secondi>]
//! [--select <codice>@<secondi>] [--action <id>@<secondi>] [--parent]` (`--parent`: avviata da
//! `kelbo`, che la tiene legata a sé con lo stdin)

mod dropper;
mod icons;
mod native;
mod section;
mod theme;

use serde_json::{Map, Value, json};
use slint::{Color, ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};
use slint_interpreter::{ComponentInstance, Struct, Value as SV};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Mutex, mpsc};
use std::time::Duration;
use wry::{Rect, WebViewBuilder, dpi};

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

/// Kelbo è sempre locale: si accetta solo http su 127.0.0.1 o localhost (come la finestra web)
fn base_url() -> Result<String, String> {
    let url = arg("--url").unwrap_or_else(|| {
        let port = std::env::var("KELBO_PORT").unwrap_or_else(|_| "3500".into());
        format!("http://127.0.0.1:{port}")
    });
    let url = url.trim_end_matches('/').to_string();
    let rest = url.strip_prefix("http://").ok_or("solo http://")?;
    let (host, port) = rest.split_once(':').ok_or("porta mancante")?;
    if !matches!(host, "127.0.0.1" | "localhost") || port.parse::<u16>().is_err() {
        return Err(format!("{url}: solo Kelbo locale"));
    }
    Ok(url)
}

fn get(url: &str) -> Result<ureq::Response, String> {
    ureq::get(url)
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| format!("{url}: {e}"))
}

fn get_json(url: &str) -> Result<Value, String> {
    get(url)?.into_json().map_err(|e| format!("{url}: {e}"))
}

fn get_text(url: &str) -> Result<String, String> {
    get(url)?.into_string().map_err(|e| format!("{url}: {e}"))
}

/// Lingua: --lang, altrimenti quella del sistema se Kelbo la ha, altrimenti l'italiano (la fonte)
fn language(available: &[String]) -> String {
    let wanted = arg("--lang").or_else(|| {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
    });
    let tag = wanted
        .map(|v| v.split(['_', '.', '-']).next().unwrap_or("").to_lowercase())
        .unwrap_or_default();
    if available.contains(&tag) {
        tag
    } else {
        "it".into()
    }
}

/// `{ it, en }` → il testo nella lingua, poi in italiano
fn pick(v: &Value, lang: &str) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(m) => m
            .get(lang)
            .or_else(|| m.get("it"))
            .or_else(|| m.values().next())
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

/// `#rrggbb` del manifest; altrimenti l'accento del tema
fn ext_color(v: &Value, fallback: Color) -> Color {
    v.as_str()
        .and_then(theme::color)
        .map(|theme::Rgba(r, g, b, a)| Color::from_argb_u8(a, r, g, b))
        .unwrap_or(fallback)
}

/// La webview di un blocco web, con quello che le è stato dato per ultimo
struct Block {
    view: wry::WebView,
    params: Value,
    shown: bool,
    at: (f64, f64, f64, f64),
}

/// Lo script che la pagina di un blocco trova prima dei suoi: le variabili del tema e `kelbo`
/// (`params`, `reply(ui)` come la risposta di una rotta, `openSection(code, params?)`); poi gli eventi
/// `kelbo-params` (parametri cambiati) e `kelbo-message` (azione `web` della sezione)
fn block_script(css: &str, id: &str, params: &Value) -> String {
    let css = Value::String(css.to_string());
    let id = Value::String(id.to_string());
    format!(
        "(()=>{{const st=document.createElement('style');st.textContent={css};\
const add=()=>(document.head||document.documentElement).appendChild(st);\
if(document.head)add();else document.addEventListener('DOMContentLoaded',add);\
window.kelbo={{id:{id},params:{params},\
reply(ui){{window.ipc.postMessage('kelbo-ui\\n'+JSON.stringify(ui))}},\
openSection(code,params){{window.ipc.postMessage('kelbo-section\\n'+code+(params?'\\n'+JSON.stringify(params):''))}}}};}})();"
    )
}

struct Kelbo {
    base: String,
    lang: String,
    catalog: Map<String, Value>,
    extensions: Vec<Value>,
    layout: Value,
    icons: icons::Sprite,
    tokens: theme::Tokens,
}

impl Kelbo {
    fn load(base: &str) -> Result<Kelbo, String> {
        let langs = get_json(&format!("{base}/api/core/i18n/languages"))
            .ok()
            .and_then(|v| v["languages"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|l| l["tag"].as_str().map(str::to_string))
            .collect::<Vec<_>>();
        let lang = language(&langs);
        let catalog = get_json(&format!("{base}/core/i18n/{lang}.json"))
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        let extensions = get_json(&format!("{base}/api/core/extensions"))?
            .as_array()
            .cloned()
            .unwrap_or_default();
        let layout = get_json(&format!("{base}/api/core/layout")).unwrap_or(Value::Null);
        let icons = icons::Sprite::parse(
            &get_text(&format!("{base}/core/vendor/lucide/sprite.svg")).unwrap_or_default(),
        );
        let mut k = Kelbo {
            base: base.to_string(),
            lang,
            catalog,
            extensions,
            layout,
            icons,
            tokens: theme::Tokens::new(),
        };
        k.tokens = k.theme_tokens();
        Ok(k)
    }

    fn t(&self, key: &str) -> String {
        self.catalog
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or(key)
            .to_string()
    }

    /// Le variabili di shell.css (Kelbo Dark), con sopra quelle del tema scelto in layout.theme
    /// (un tema di un'estensione, `<codice>/<id>`; "segui il sistema" non ancora)
    fn theme_tokens(&self) -> theme::Tokens {
        let mut t =
            theme::parse(&get_text(&format!("{}/core/shell.css", self.base)).unwrap_or_default());
        let id = self.layout["theme"]["id"].as_str().unwrap_or_default();
        if let Some((code, theme_id)) = id.split_once('/')
            && let Some(m) = self.extensions.iter().find(|m| m["code"] == code)
            && let Some(th) = m["themes"]
                .as_array()
                .and_then(|a| a.iter().find(|th| th["id"] == theme_id))
            && let Some(css) = th["css"].as_str()
            && let Ok(text) = get_text(&format!("{}/ext/{code}/{css}", self.base))
        {
            t.extend(theme::parse(&text));
        }
        t
    }

    fn token(&self, name: &str) -> Option<Color> {
        self.tokens
            .get(name)
            .map(|theme::Rgba(r, g, b, a)| Color::from_argb_u8(*a, *r, *g, *b))
    }

    /// Estensioni con un posto nella shell: attive, con frontend (anche senza pannello: il loro
    /// pulsante le apre, una finestra mobile, invece di cambiare sezione)
    fn sections(&self) -> Vec<&Value> {
        let mut list: Vec<&Value> = self
            .extensions
            .iter()
            .filter(|m| matches!(m["state"].as_str(), Some("ok" | "warning")))
            .filter(|m| m["frontend"]["js"].is_string() || m["frontend"]["ui"].is_string())
            .collect();
        // ordine salvato (layout.tabs, poi layout.rail), poi "order" del manifest, poi il codice
        let saved: Vec<&str> = ["tabs", "rail"]
            .iter()
            .flat_map(|k| self.layout[*k].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .collect();
        list.sort_by_key(|m| {
            let code = m["code"].as_str().unwrap_or_default();
            (
                saved.iter().position(|c| *c == code).unwrap_or(usize::MAX),
                m["order"].as_i64().unwrap_or(100),
                code.to_string(),
            )
        });
        list
    }

    fn tab(&self, m: &Value) -> SV {
        let label = pick(&m["name"], &self.lang);
        let icon = m["icon"]
            .as_str()
            .and_then(|n| self.icons.image(n))
            .unwrap_or_default();
        let accent = self
            .token("accent")
            .unwrap_or(Color::from_rgb_u8(0x58, 0xa6, 0xff));
        SV::Struct(Struct::from_iter([
            (
                "code".to_string(),
                SV::String(m["code"].as_str().unwrap_or_default().into()),
            ),
            ("label".to_string(), SV::String(label.into())),
            ("icon".to_string(), SV::Image(icon)),
            (
                "color".to_string(),
                SV::Brush(ext_color(&m["color"], accent).into()),
            ),
            ("compact".to_string(), SV::Bool(m["position"] == "tab-icon")),
        ]))
    }
}

// le azioni dell'header: per ora aprono i dialoghi della shell web, nella webview
const ACTIONS: &[(&str, &str, &str, &str)] = &[
    (
        "projects",
        "folder-git-2",
        "core.projects.buttonTitle",
        "Projects.openPanel()",
    ),
    (
        "extensions",
        "puzzle",
        "core.ext.buttonTitle",
        "Extensions.open()",
    ),
    ("mcp", "bot", "core.mcp.buttonTitle", "Shell.openMcp()"),
    (
        "refresh",
        "refresh-cw",
        "core.action.refresh",
        "Shell.refresh()",
    ),
];

fn model(items: Vec<SV>) -> SV {
    SV::Model(ModelRc::new(VecModel::from(items)))
}

fn fill(ui: &ComponentInstance, k: &Kelbo) {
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
        "warning",
        "hover",
        "overlay",
        "shadow",
    ] {
        if let Some(c) = k.token(name) {
            let _ = ui.set_global_property("Theme", name, SV::Brush(c.into()));
        }
    }
    let sections = k.sections();
    let (rail, tabs): (Vec<&Value>, Vec<&Value>) = sections
        .into_iter()
        .filter(|m| m["position"] != "header")
        .partition(|m| m["position"] == "sidebar");
    let _ = ui.set_property("tabs", model(tabs.iter().map(|m| k.tab(m)).collect()));
    let _ = ui.set_property("rail", model(rail.iter().map(|m| k.tab(m)).collect()));
    let actions = ACTIONS
        .iter()
        .map(|(id, icon, label, _)| {
            SV::Struct(Struct::from_iter([
                ("id".to_string(), SV::String((*id).into())),
                ("label".to_string(), SV::String(k.t(label).into())),
                (
                    "icon".to_string(),
                    SV::Image(k.icons.image(icon).unwrap_or_default()),
                ),
            ]))
        })
        .collect();
    let _ = ui.set_property("actions", model(actions));
    if let Ok(svg) = get(&format!("{}/icons/kelbo.svg", k.base)).and_then(|r| {
        let mut b = vec![];
        std::io::Read::read_to_end(&mut r.into_reader(), &mut b).map_err(|e| e.to_string())?;
        Ok(b)
    }) && let Ok(img) = Image::load_from_svg_data(&svg)
    {
        let _ = ui.set_property("logo", SV::Image(img));
    }
}

fn spin_on<F: std::future::Future>(f: F) -> F::Output {
    use std::task::{Context, Poll, Waker};
    let mut f = std::pin::pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

/// Stringa JavaScript (JSON) per evaluate_script: mai testo incollato in un'espressione
fn js(s: &str) -> String {
    json!(s).to_string()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let base = base_url()?;
    // avviata da `kelbo` (`--parent`): lo stdin è un tubo che resta aperto finché Kelbo vive;
    // quando si chiude (Kelbo uscito, anche ucciso) la finestra si chiude con lui
    if std::env::args().any(|a| a == "--parent") {
        std::thread::spawn(|| {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            std::process::exit(0);
        });
    }
    #[cfg(target_os = "linux")]
    gtk::init()?;

    let kelbo = Kelbo::load(&base);
    // le sezioni descritte (frontend.ui), generate e compilate con la shell
    let mut sections = vec![];
    let mut sources = String::new();
    let mut problems = vec![];
    if let Ok(k) = &kelbo {
        // prima i widget descritti (widgets[].ui) delle estensioni attive: le sezioni che li
        // ospitano (nodo `widgets`) li conoscono già
        let mut hosted = vec![];
        for m in k
            .extensions
            .iter()
            .filter(|m| matches!(m["state"].as_str(), Some("ok" | "warning")))
        {
            for w in m["widgets"].as_array().into_iter().flatten() {
                if !w["ui"].is_string() {
                    continue;
                }
                let prefix = format!("W{}", hosted.len() + 1);
                match native::load(&base, m, &k.lang, &k.catalog, &prefix, &[], Some(w)) {
                    Ok((sec, src)) => {
                        sources.push_str(&src);
                        hosted.push(section::codegen::Hosted {
                            key: sec.widget.clone().unwrap_or_default(),
                            prefix,
                            code: sec.code.clone(),
                            title: pick(&w["title"], &k.lang),
                            icon: m["icon"].as_str().unwrap_or("").to_string(),
                        });
                        sections.push(sec);
                    }
                    Err(e) => problems.push(format!(
                        "{}:{}: {e}",
                        m["code"].as_str().unwrap_or("?"),
                        w["id"].as_str().unwrap_or("?")
                    )),
                }
            }
        }
        for m in k
            .sections()
            .into_iter()
            .filter(|m| m["frontend"]["ui"].is_string())
        {
            let prefix = format!("S{}", sections.len() + 1);
            match native::load(&base, m, &k.lang, &k.catalog, &prefix, &hosted, None) {
                Ok((sec, src)) => {
                    sources.push_str(&src);
                    sections.push(sec);
                }
                Err(e) => problems.push(format!("{}: {e}", m["code"].as_str().unwrap_or("?"))),
            }
        }
    }
    let icons: Vec<String> = {
        let mut all: Vec<String> = sections
            .iter()
            .flat_map(|s| s.plan.icons.iter().cloned())
            .collect();
        all.sort();
        all.dedup();
        all
    };
    let icons_global = format!(
        "export global Icons {{\n{}}}\n",
        icons
            .iter()
            .map(|i| format!(
                "    in property <image> {};\n",
                section::codegen::icon_prop(i)
            ))
            .collect::<String>()
    );
    let places: String = sections
        .iter()
        .filter(|s| s.widget.is_none())
        .map(|s| {
            format!(
                "                if root.active == {}: {}Section {{ width: parent.width; height: parent.height; }}\n",
                section::codegen::lit(&s.code),
                s.prefix
            )
        })
        .collect();
    let full = format!(
        "{}\n{icons_global}\n{sources}\n{}",
        section::LIB,
        include_str!("shell.slint").replace("/*SECTIONS*/", &places)
    );
    if std::env::args().any(|a| a == "--print") {
        println!("{full}");
        return Ok(());
    }
    let compiler = slint_interpreter::Compiler::default();
    let result = spin_on(compiler.build_from_source(full, "shell.slint".into()));
    let mut failed = false;
    for d in result.diagnostics() {
        if d.level() == slint_interpreter::DiagnosticLevel::Error {
            eprintln!("{d}");
            failed = true;
        }
    }
    if failed {
        return Err("sorgente generato non valido (--print per vederlo)".into());
    }
    let ui = result.component("Shell").ok_or("shell.slint")?.create()?;
    for p in &problems {
        eprintln!("ui.json {p}");
    }

    let kelbo = match kelbo {
        Ok(k) => Some(k),
        Err(e) => {
            ui.set_property("notice", SV::String(format!("Kelbo: {e}").into()))?;
            None
        }
    };
    let native_codes: Rc<Vec<String>> = Rc::new(
        sections
            .iter()
            .filter(|s| s.widget.is_none())
            .map(|s| s.code.clone())
            .collect(),
    );
    if let Some(k) = &kelbo {
        fill(&ui, k);
        if let Some(first) = k
            .sections()
            .into_iter()
            .find(|m| m["frontend"]["panel"] != false && m["position"] != "header")
            .and_then(|m| m["code"].as_str())
        {
            ui.set_property("active", SV::String(first.into()))?;
        }
    }

    let web: Rc<RefCell<Option<wry::WebView>>> = Rc::default();
    // la sezione scelta dalla pagina (un'estensione che ne apre un'altra): messaggio ipc
    let (tx, rx) = mpsc::channel::<String>();
    let tx = Mutex::new(tx);

    let panelless: Rc<Vec<String>> = Rc::new(
        kelbo
            .as_ref()
            .map(|k| {
                k.sections()
                    .into_iter()
                    .filter(|m| m["frontend"]["panel"] == false)
                    .filter_map(|m| m["code"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    );
    let select = {
        let (weak, web) = (ui.as_weak(), web.clone());
        move |code: String| {
            // `\u{1}<pannello>`: un pannello del core chiesto da una sezione nativa
            if let Some(panel) = code.strip_prefix('\u{1}') {
                // la master password chiesta dal core; sbloccato, le sezioni native si ricaricano
                if panel == "vault" {
                    if let Some(w) = web.borrow().as_ref() {
                        let _ = w.evaluate_script(
                            "Vault.ensure().then(ok => { if (ok) window.ipc?.postMessage('kelbo-refresh\\n'); })",
                        );
                    }
                    return;
                }
                if let Some((.., script)) = ACTIONS.iter().find(|a| a.0 == panel)
                    && let Some(w) = web.borrow().as_ref()
                {
                    let _ = w.evaluate_script(script);
                }
                return;
            }
            if !panelless.contains(&code)
                && let Some(ui) = weak.upgrade()
            {
                let _ = ui.set_property("active", SV::String(code.as_str().into()));
            }
            if let Some(w) = web.borrow().as_ref() {
                let _ = w.evaluate_script(&format!("window.Shell && Shell.open({})", js(&code)));
            }
        }
    };
    {
        let select = select.clone();
        ui.set_callback("select", move |args| {
            if let [SV::String(code)] = args {
                select(code.to_string());
            }
            SV::Void
        })?;
    }
    // le sezioni descritte: runtime sul ciclo di Slint, eventi di Kelbo
    {
        let open: Box<dyn Fn(String)> = Box::new(select.clone());
        let mut rt = native::Runtime::new(
            ui.clone_strong(),
            sections,
            icons::Sprite::parse(
                &get_text(&format!("{base}/core/vendor/lucide/sprite.svg")).unwrap_or_default(),
            ),
            open,
        );
        rt.fill_icons(&icons);
        let colors: Vec<(String, Color)> = kelbo
            .as_ref()
            .map(|k| {
                let accent = k
                    .token("accent")
                    .unwrap_or(Color::from_rgb_u8(0x58, 0xa6, 0xff));
                k.extensions
                    .iter()
                    .map(|m| {
                        (
                            m["code"].as_str().unwrap_or("").to_string(),
                            ext_color(&m["color"], accent),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        rt.wire(&|code| {
            colors
                .iter()
                .find(|(c, _)| c == code)
                .map(|(_, c)| *c)
                .unwrap_or(Color::from_rgb_u8(0x58, 0xa6, 0xff))
        });
        for i in 0..rt.sections.len() {
            rt.refresh(i);
        }
        native::install(rt);
        native::listen(base.clone());
    }
    let run_action = {
        let (web, weak, native_codes) = (web.clone(), ui.as_weak(), native_codes.clone());
        move |id: &str| {
            let active = weak
                .upgrade()
                .and_then(|ui| match ui.get_property("active") {
                    Ok(SV::String(s)) => Some(s.to_string()),
                    _ => None,
                });
            if id == "refresh"
                && let Some(code) = active.filter(|c| native_codes.contains(c))
            {
                native::with_rt(|rt| {
                    if let Some(i) = rt.index(&code) {
                        rt.trigger(i, "refresh", false);
                    }
                });
                return;
            }
            if let Some((.., script)) = ACTIONS.iter().find(|a| a.0 == id)
                && let Some(w) = web.borrow().as_ref()
            {
                let _ = w.evaluate_script(script);
            }
        }
    };
    {
        let run_action = run_action.clone();
        ui.set_callback("action", move |args| {
            if let [SV::String(id)] = args {
                run_action(id);
            }
            SV::Void
        })?;
    }

    let bounds = |ui: &ComponentInstance| {
        let f = |n: &str| match ui.get_property(n) {
            Ok(SV::Number(x)) => x,
            _ => 0.0,
        };
        Rect {
            position: dpi::LogicalPosition::new(f("content-x"), f("content-y")).into(),
            size: dpi::LogicalSize::new(f("content-w"), f("content-h")).into(),
        }
    };
    // la webview si crea appena la finestra ha il suo handle nativo (su macOS non subito)
    let mut create = {
        let (weak, web) = (ui.as_weak(), web.clone());
        let url = format!(
            "{base}/?embed=1&lang={}",
            kelbo.as_ref().map_or("it", |k| k.lang.as_str())
        );
        // --no-web: senza webview (per provare solo la parte nativa)
        let mut done = kelbo.is_none() || std::env::args().any(|a| a == "--no-web");
        move || {
            if done {
                return;
            }
            let Some(ui) = weak.upgrade() else { return };
            let handle = ui.window().window_handle();
            if wry::raw_window_handle::HasWindowHandle::window_handle(&handle).is_err() {
                return;
            }
            done = true;
            let tx = std::mem::replace(&mut *tx.lock().expect("ipc"), mpsc::channel().0);
            let tx = Mutex::new(tx);
            match WebViewBuilder::new()
                .with_url(&url)
                .with_bounds(bounds(&ui))
                .with_ipc_handler(move |req| {
                    if let Some(code) = req.body().strip_prefix("kelbo-section\n") {
                        let _ = tx.lock().map(|t| t.send(code.to_string()));
                    }
                    if let Some(open) = req.body().strip_prefix("kelbo-modal\n") {
                        let _ = tx.lock().map(|t| t.send(format!("\u{1}{open}")));
                    }
                    // un'estensione della pagina apre una sezione con dei parametri: `\u{3}code\njson`
                    if let Some(open) = req.body().strip_prefix("kelbo-open\n") {
                        let _ = tx.lock().map(|t| t.send(format!("\u{3}{open}")));
                    }
                    if req.body().starts_with("kelbo-refresh\n") {
                        let _ = tx.lock().map(|t| t.send("\u{2}".to_string()));
                    }
                })
                .build_as_child(&handle)
            {
                Ok(w) => *web.borrow_mut() = Some(w),
                Err(e) => eprintln!("webview: {e}"),
            }
        }
    };
    // i blocchi web delle sezioni descritte: una webview figlia ciascuno, sopra il posto che la
    // sezione dice (ogni 100 ms finché il blocco è mostrato)
    let web_css = kelbo
        .as_ref()
        .map(|k| theme::web_css(&k.tokens))
        .unwrap_or_default();
    let (btx, brx) = mpsc::channel::<(usize, String)>();
    let mut blocks: HashMap<(usize, usize), Block> = HashMap::new();
    let follow = Timer::default();
    {
        let (weak, web) = (ui.as_weak(), web.clone());
        let mut last = (0.0, 0.0, 0.0, 0.0);
        let mut repaint = 0u32;
        let mut last_active = String::new();
        let mut shown: Option<bool> = None;
        let mut modal = false;
        let mut modal_was = false;
        let native_codes = native_codes.clone();
        follow.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            create();
            #[cfg(target_os = "linux")]
            while gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            let Some(ui) = weak.upgrade() else { return };
            while let Ok(code) = rx.try_recv() {
                // un pannello del core aperto nella pagina (`\u{1}1`) o chiuso (`\u{1}0`)
                if let Some(open) = code.strip_prefix('\u{1}') {
                    modal = open == "1";
                    continue;
                }
                // parametri per una sezione descritta (le altre li ricevono già dalla pagina)
                if let Some(open) = code.strip_prefix('\u{3}') {
                    if let Some((code, params)) = open.split_once('\n')
                        && let Ok(params) = serde_json::from_str::<Value>(params)
                    {
                        native::with_rt(|rt| rt.open_with(code, params));
                    }
                    continue;
                }
                if code == "\u{2}" {
                    native::with_rt(|rt| rt.refresh_all());
                    continue;
                }
                let _ = ui.set_property("active", SV::String(SharedString::from(code.as_str())));
            }
            // una sezione descritta al posto della webview: nascosta, e la sezione si carica
            let active = match ui.get_property("active") {
                Ok(SV::String(s)) => s.to_string(),
                _ => String::new(),
            };
            let native = native_codes.contains(&active);
            if active != last_active {
                last_active = active.clone();
                if native {
                    native::with_rt(|rt| {
                        if let Some(i) = rt.index(&active) {
                            rt.trigger(i, "show", false);
                        }
                    });
                }
            }
            let visible = !native || modal;
            if let Some(w) = web.borrow().as_ref()
                && shown != Some(visible)
            {
                let _ = w.set_visible(visible);
                shown = Some(visible);
                repaint = 30;
                // chiuso il pannello, la sezione nativa riprende quello che può essere cambiato
                if !visible && modal_was {
                    native::with_rt(|rt| {
                        if let Some(i) = rt.index(&active) {
                            rt.trigger(i, "show", false);
                        }
                    });
                }
            }
            modal_was = modal;
            let b = bounds(&ui);
            let (p, s) = (
                b.position.to_logical::<f64>(1.0),
                b.size.to_logical::<f64>(1.0),
            );
            let now = (p.x, p.y, s.width, s.height);
            if now != last
                && let Some(w) = web.borrow().as_ref()
            {
                let _ = w.set_bounds(b);
                last = now;
                repaint = 30;
            }
            // le richieste delle pagine dei blocchi: `{ ui }` come una risposta, o una sezione
            while let Ok((idx, body)) = brx.try_recv() {
                if let Some(open) = body.strip_prefix("kelbo-section\n") {
                    // `code` o `code\njson`: la sezione, con i parametri per il suo focus
                    let (code, params) = match open.split_once('\n') {
                        Some((c, p)) => (c, serde_json::from_str::<Value>(p).ok()),
                        None => (open, None),
                    };
                    let _ = ui.set_property("active", SV::String(SharedString::from(code)));
                    if let Some(params) = params {
                        if native_codes.contains(&code.to_string()) {
                            native::with_rt(|rt| rt.open_with(code, params));
                        } else if let Some(w) = web.borrow().as_ref() {
                            let _ = w.evaluate_script(&format!(
                                "window.Shell && Shell.open({}, {params})",
                                js(code)
                            ));
                        }
                    }
                } else if let Some(json) = body.strip_prefix("kelbo-ui\n")
                    && let Ok(v) = serde_json::from_str::<Value>(json)
                {
                    native::with_rt(|rt| rt.web_reply(idx, json!({ "ui": v })));
                }
            }
            let since = std::time::Instant::now();
            let wanted = native::with_rt(|rt| {
                let list: Vec<_> = rt
                    .web_spots
                    .iter()
                    .map(|(&(idx, w), spot)| {
                        let s = &rt.sections[idx];
                        let live = since.duration_since(spot.seen) < Duration::from_millis(350);
                        let show = live
                            && !modal
                            && !rt.overlay_open(idx)
                            && (s.code == active || s.widget.is_some());
                        let id = s.plan.webs.get(w).map(|p| p.id.clone()).unwrap_or_default();
                        ((idx, w), *spot, show, id, rt.web_page(idx, w))
                    })
                    .collect();
                (list, std::mem::take(&mut rt.web_messages))
            });
            if let Some((list, messages)) = wanted {
                for ((idx, w), spot, show, id, page) in list {
                    let rect = Rect {
                        position: dpi::LogicalPosition::new(spot.x, spot.y).into(),
                        size: dpi::LogicalSize::new(spot.w.max(1.0), spot.h.max(1.0)).into(),
                    };
                    let Some((url, params)) = page else { continue };
                    if show && !blocks.contains_key(&(idx, w)) {
                        let handle = ui.window().window_handle();
                        if wry::raw_window_handle::HasWindowHandle::window_handle(&handle).is_err() {
                            continue;
                        }
                        let script = block_script(&web_css, &id, &params);
                        let tx = Mutex::new(btx.clone());
                        match WebViewBuilder::new()
                            .with_url(&url)
                            .with_bounds(rect)
                            .with_initialization_script(&script)
                            .with_ipc_handler(move |req| {
                                let _ = tx.lock().map(|t| t.send((idx, req.body().clone())));
                            })
                            .build_as_child(&handle)
                        {
                            Ok(view) => {
                                blocks.insert(
                                    (idx, w),
                                    Block { view, params: params.clone(), shown: true, at: (-1.0, -1.0, -1.0, -1.0) },
                                );
                                repaint = 30;
                            }
                            Err(e) => eprintln!("blocco web {id}: {e}"),
                        }
                        continue;
                    }
                    let Some(b) = blocks.get_mut(&(idx, w)) else { continue };
                    if b.shown != show {
                        let _ = b.view.set_visible(show);
                        b.shown = show;
                        repaint = 30;
                    }
                    let at = (spot.x, spot.y, spot.w, spot.h);
                    if show && b.at != at {
                        let _ = b.view.set_bounds(rect);
                        b.at = at;
                        repaint = 30;
                    }
                    // parametri cambiati: la pagina li riceve senza ricaricarsi
                    if b.params != params {
                        let _ = b.view.evaluate_script(&format!(
                            "window.kelbo&&(kelbo.params={p});window.dispatchEvent(new CustomEvent('kelbo-params',{{detail:{p}}}))",
                            p = params
                        ));
                        b.params = params;
                    }
                }
                for (idx, id, message) in messages {
                    let found = native::with_rt(|rt| {
                        rt.sections[idx].plan.webs.iter().position(|p| p.id == id)
                    })
                    .flatten();
                    if let Some(b) = found.and_then(|w| blocks.get(&(idx, w))) {
                        let _ = b.view.evaluate_script(&format!(
                            "window.dispatchEvent(new CustomEvent('kelbo-message',{{detail:{message}}}))"
                        ));
                    }
                }
            }
            // dopo che la webview nasce o si sposta, la finestra va ridipinta tutta: il
            // renderer di Slint ridisegna solo le zone cambiate, e il resto (X11) resta nero
            if repaint > 0 {
                repaint -= 1;
                if repaint % 10 == 0 {
                    let flip = matches!(ui.get_property("repaint"), Ok(SV::Bool(true)));
                    let _ = ui.set_property("repaint", SV::Bool(!flip));
                }
            }
        });
    }

    // per gli screenshot: --select <codice>@<secondi>, --action <id>@<secondi>, --shot <secondi>
    let mut timers = vec![];
    let at = |spec: Option<String>| {
        spec.and_then(|s| {
            let (what, secs) = s.split_once('@')?;
            Some((what.to_string(), secs.parse::<f64>().ok()?))
        })
    };
    if let Some((code, secs)) = at(arg("--select")) {
        let select = select.clone();
        let t = Timer::default();
        t.start(
            TimerMode::SingleShot,
            Duration::from_secs_f64(secs),
            move || select(code.clone()),
        );
        timers.push(t);
    }
    if let Some((id, secs)) = at(arg("--action")) {
        let t = Timer::default();
        t.start(
            TimerMode::SingleShot,
            Duration::from_secs_f64(secs),
            move || run_action(&id),
        );
        timers.push(t);
    }
    // --script "<secondi>:<comando>;…" per le prove: set=<codice>.<nome>=<valore>,
    // act=<codice>.<azione>.<indici>, answer (l'ultimo pulsante della domanda), select=<codice>
    for step in arg("--script")
        .unwrap_or_default()
        .split(';')
        .filter(|s| !s.is_empty())
    {
        let Some((secs, cmd)) = step.split_once(':') else {
            continue;
        };
        let Ok(secs) = secs.parse::<f64>() else {
            continue;
        };
        let cmd = cmd.to_string();
        let select = select.clone();
        let t = Timer::default();
        t.start(
            TimerMode::SingleShot,
            Duration::from_secs_f64(secs),
            move || {
                native::script(&cmd, &select);
            },
        );
        timers.push(t);
    }
    if let Some(secs) = arg("--shot").and_then(|s| s.parse::<f64>().ok()) {
        let web = web.clone();
        let t = Timer::default();
        t.start(
            TimerMode::SingleShot,
            Duration::from_secs_f64(secs),
            move || {
                // la webview figlia si chiude prima della finestra
                web.borrow_mut().take();
                let _ = slint::quit_event_loop();
            },
        );
        timers.push(t);
    }
    ui.run()?;
    web.borrow_mut().take();
    native::uninstall();
    Ok(())
}
