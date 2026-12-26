//! Prova: una sezione nativa in Slint (barra, tabella) con sotto un blocco web (wry, webview figlia
//! della stessa finestra), che segue l'area che il layout nativo gli dà. Componenti propri colorati
//! dal tema di Kelbo (theme.rs), lo stesso tema passato al blocco web e cambiato al volo.
//! `--theme dark|light|dim`: tema iniziale. `--switch <tema>@<secondi>`: cambio di tema durante
//! l'esecuzione. `--shot <secondi>`: si chiude da sola dopo quei secondi (per gli screenshot).

mod theme;

use slint::{Color, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use wry::{Rect, WebViewBuilder, dpi};

slint::slint! {
    #[edition = "1.19"]

    export global Theme {
        in-out property <color> bg: #0d1117;
        in-out property <color> surface: #161b22;
        in-out property <color> surface2: #1c2333;
        in-out property <color> border: #30363d;
        in-out property <color> border-strong: #6e7681;
        in-out property <color> text: #e6edf3;
        in-out property <color> muted: #7d8590;
        in-out property <color> accent: #58a6ff;
        in-out property <color> on-accent: #ffffff;
        in-out property <color> danger: #f85149;
        in-out property <color> hover: #ffffff0a;
        in-out property <color> terminal-bg: #0d1117;
        in-out property <length> radius: 6px;
        in-out property <length> font-size: 13px;
    }

    component KButton inherits Rectangle {
        in property <string> text;
        in property <string> variant: "ghost";
        in property <bool> enabled: true;
        callback clicked();
        height: 30px;
        min-width: label.preferred-width + 24px;
        border-radius: Theme.radius;
        border-width: 1px;
        border-color: variant == "primary" ? Theme.accent : variant == "danger" ? Theme.danger : Theme.border;
        background: !enabled ? transparent
            : variant == "primary" ? (touch.has-hover ? Theme.accent.darker(0.1) : Theme.accent)
            : touch.has-hover ? Theme.surface2 : Theme.surface;
        opacity: enabled ? 1 : 0.5;
        label := Text {
            text: root.text;
            font-size: Theme.font-size;
            color: variant == "primary" ? Theme.on-accent : variant == "danger" ? Theme.danger : Theme.text;
            vertical-alignment: center;
            horizontal-alignment: center;
        }
        touch := TouchArea {
            enabled: root.enabled;
            mouse-cursor: pointer;
            clicked => { root.clicked(); }
        }
    }

    component KInput inherits Rectangle {
        in property <string> placeholder;
        in-out property <string> text <=> input.text;
        callback edited();
        height: 30px;
        min-width: 220px;
        horizontal-stretch: 1;
        border-radius: Theme.radius;
        border-width: 1px;
        border-color: input.has-focus ? Theme.accent : Theme.border;
        background: Theme.bg;
        HorizontalLayout {
            padding-left: 10px;
            padding-right: 10px;
            input := TextInput {
                vertical-alignment: center;
                color: Theme.text;
                font-size: Theme.font-size;
                selection-background-color: Theme.accent.with-alpha(0.35);
                edited => { root.edited(); }
            }
        }
        Text {
            x: 10px;
            height: parent.height;
            visible: input.text == "";
            text: root.placeholder;
            color: Theme.muted;
            font-size: Theme.font-size;
            vertical-alignment: center;
        }
    }

    component KCheck inherits HorizontalLayout {
        in property <string> text;
        in-out property <bool> checked;
        callback toggled();
        spacing: 6px;
        horizontal-stretch: 0;
        Rectangle {
            width: 16px;
            height: 16px;
            y: (parent.height - self.height) / 2;
            border-radius: 3px;
            border-width: 1px;
            border-color: root.checked ? Theme.accent : Theme.border-strong;
            background: root.checked ? Theme.accent : Theme.bg;
            Text { text: "✓"; visible: root.checked; color: Theme.on-accent; font-size: 11px; }
            TouchArea { clicked => { root.checked = !root.checked; root.toggled(); } }
        }
        Text {
            text: root.text;
            color: Theme.text;
            font-size: Theme.font-size;
            vertical-alignment: center;
            TouchArea { clicked => { root.checked = !root.checked; root.toggled(); } }
        }
    }

    // Tabella: intestazione e righe con le stesse larghezze (frazioni), riga scelta col clic
    component KTable inherits Rectangle {
        in property <[string]> headers;
        in property <[float]> widths;
        in property <[[string]]> rows;
        in property <string> empty;
        in-out property <int> current: -1;
        border-radius: Theme.radius;
        border-width: 1px;
        border-color: Theme.border;
        background: Theme.surface;
        clip: true;
        VerticalLayout {
            Rectangle {
                height: 32px;
                background: Theme.surface2;
                HorizontalLayout {
                    padding-left: 12px;
                    padding-right: 12px;
                    for h[i] in root.headers: Text {
                        horizontal-stretch: root.widths[i];
                        min-width: 0px;
                        preferred-width: 1px;
                        text: h;
                        color: Theme.muted;
                        font-size: 12px;
                        font-weight: 600;
                        vertical-alignment: center;
                    }
                }
            }
            Rectangle { height: 1px; background: Theme.border; }
            if root.rows.length == 0: Text {
                height: 40px;
                text: root.empty;
                color: Theme.muted;
                font-size: Theme.font-size;
                horizontal-alignment: center;
                vertical-alignment: center;
            }
            Flickable {
                for row[r] in root.rows: Rectangle {
                    y: r * 30px;
                    width: root.width;
                    height: 30px;
                    background: r == root.current ? Theme.accent.with-alpha(0.18) : t.has-hover ? Theme.hover : transparent;
                    HorizontalLayout {
                        padding-left: 12px;
                        padding-right: 12px;
                        for cell[c] in row: Text {
                            horizontal-stretch: root.widths[c];
                            min-width: 0px;
                            preferred-width: 1px;
                            text: cell;
                            color: c == 0 ? Theme.text : Theme.muted;
                            font-size: Theme.font-size;
                            font-family: c == 0 || c == 4 ? "monospace" : "";
                            overflow: elide;
                            vertical-alignment: center;
                        }
                    }
                    t := TouchArea { clicked => { root.current = r; } }
                }
            }
        }
    }

    export component Section inherits Window {
        title: "Kelbo — prova Slint + webview";
        preferred-width: 1000px;
        preferred-height: 700px;
        background: Theme.bg;
        in property <[[string]]> rows;
        in-out property <string> search;
        in-out property <bool> mine: true;
        in property <string> status;
        in property <string> theme-name;
        out property <length> web-x: web.absolute-position.x;
        out property <length> web-y: web.absolute-position.y;
        out property <length> web-w: web.width;
        out property <length> web-h: web.height;
        callback refresh();
        callback filter();
        callback stop(int);
        callback next-theme();

        VerticalLayout {
            padding: 12px;
            spacing: 10px;
            HorizontalLayout {
                spacing: 10px;
                KInput { placeholder: "Cerca porta, processo, progetto…"; text <=> root.search; edited => { root.filter(); } }
                KCheck { text: "Solo i miei processi"; checked <=> root.mine; toggled => { root.filter(); } }
                Text { text: root.status; color: Theme.muted; font-size: Theme.font-size; vertical-alignment: center; }
                KButton { text: "Aggiorna"; clicked => { root.refresh(); } }
                KButton { text: "Tema: " + root.theme-name; variant: "primary"; clicked => { root.next-theme(); } }
            }
            table := KTable {
                min-height: 170px;
                headers: ["Porta", "Processo", "PID", "Avviato da", "Comando"];
                widths: [0.1, 0.13, 0.1, 0.22, 0.45];
                rows: root.rows;
                empty: "Nessuna porta corrisponde alla ricerca";
            }
            HorizontalLayout {
                spacing: 10px;
                Text { text: "Terminale (blocco web)"; color: Theme.text; font-weight: 700; font-size: Theme.font-size; vertical-alignment: center; }
                Rectangle {}
                KButton { text: "Ferma la riga selezionata"; variant: "danger"; enabled: table.current >= 0; clicked => { root.stop(table.current); } }
            }
            web := Rectangle {
                min-height: 220px;
                border-radius: Theme.radius;
                background: Theme.terminal-bg;
            }
        }
    }
}

const TERMINAL: &str = r#"<!doctype html><html><head><style id="theme">__THEME__</style><style>
body{margin:0;background:var(--terminal-bg);color:var(--terminal-text);font:14px ui-monospace,monospace}
pre{margin:0;padding:10px;white-space:pre-wrap} .g{color:var(--ansi-green)} .b{color:var(--ansi-blue)} .y{color:var(--ansi-yellow)} .m{color:var(--muted)}
</style></head><body><pre id="t"><span class="g">$</span> npm run start
<span class="m">&gt; shop@1.0.0 start
&gt; ng serve --port 4200</span>

<span class="g">✔</span> Browser application bundle generation complete.
<span class="y">**</span> Angular Live Development Server is listening on <span class="b">localhost:4200</span> <span class="y">**</span>
</pre><script>
let n = 0; setInterval(() => { document.getElementById('t').append(`[webview] tick ${++n} · ${innerWidth}×${innerHeight}\n`); }, 500);
</script></body></html>"#;

struct Named {
    id: &'static str,
    name: &'static str,
    tokens: theme::Tokens,
}

fn themes() -> Vec<Named> {
    let dark = theme::parse(include_str!("../../public/core/shell.css"));
    // un tema ridefinisce le variabili del tema predefinito: si parte da quelle
    let over = |css: &str| {
        let mut t = dark.clone();
        t.extend(theme::parse(css));
        t
    };
    vec![
        Named {
            id: "light",
            name: "Kelbo Light",
            tokens: over(include_str!("../themes/light.css")),
        },
        Named {
            id: "dim",
            name: "Kelbo Dim",
            tokens: over(include_str!("../themes/dim.css")),
        },
        Named {
            id: "dark",
            name: "Kelbo Dark",
            tokens: dark,
        },
    ]
}

fn apply(ui: &Section, t: &Named, web: Option<&wry::WebView>) {
    let g = ui.global::<Theme>();
    let c = |n: &str| {
        t.tokens
            .get(n)
            .map(|theme::Rgba(r, g, b, a)| Color::from_argb_u8(*a, *r, *g, *b))
    };
    macro_rules! set {
        ($($name:literal => $setter:ident),* $(,)?) => { $( if let Some(v) = c($name) { g.$setter(v); } )* };
    }
    set! {
        "bg" => set_bg, "surface" => set_surface, "surface2" => set_surface2, "border" => set_border,
        "border-strong" => set_border_strong, "text" => set_text, "muted" => set_muted, "accent" => set_accent,
        "on-accent" => set_on_accent, "danger" => set_danger, "hover" => set_hover, "terminal-bg" => set_terminal_bg,
    }
    ui.set_theme_name(t.name.into());
    if let Some(w) = web {
        let css = theme::web_css(&t.tokens);
        let _ = w.evaluate_script(&format!(
            "document.getElementById('theme').textContent={css:?};document.documentElement.dataset.theme={:?}",
            t.id
        ));
    }
}

fn port_rows() -> Vec<[&'static str; 6]> {
    // porta, processo, pid, avviato da, comando, mio
    vec![
        [
            "4200",
            "node",
            "41231",
            "npm: shop/start",
            "node ng serve --port 4200",
            "1",
        ],
        [
            "3000",
            "node",
            "41877",
            "PM2: api",
            "node dist/main.js",
            "1",
        ],
        [
            "5432",
            "postgres",
            "812",
            "",
            "/usr/lib/postgresql/16/bin/postgres",
            "",
        ],
        ["8080", "java", "9921", "", "java -jar gateway.jar", "1"],
        [
            "13306",
            "ssh",
            "50211",
            "Tunnel: db-prod",
            "ssh -N -L 13306:db:3306 prod.invalid",
            "1",
        ],
    ]
}

fn arg(name: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != name).nth(1)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shot = arg("--shot").and_then(|s| s.parse::<u64>().ok());
    let switch = arg("--switch").and_then(|s| {
        let (id, secs) = s.split_once('@')?;
        Some((id.to_string(), secs.parse::<u64>().ok()?))
    });

    #[cfg(target_os = "linux")]
    if std::env::var_os("KELBO_SPIKE_NO_WEB").is_none() {
        gtk::init()?;
    }

    let ui = Section::new()?;
    let themes = Rc::new(themes());
    let current = Rc::new(RefCell::new(
        themes
            .iter()
            .position(|t| Some(t.id) == arg("--theme").as_deref())
            .unwrap_or(2),
    ));
    apply(&ui, &themes[*current.borrow()], None);

    let all = Rc::new(port_rows());
    let model = Rc::new(VecModel::<ModelRc<SharedString>>::default());
    ui.set_rows(model.clone().into());
    let render = {
        let (ui, all, model) = (ui.as_weak(), all.clone(), model.clone());
        move || {
            let ui = ui.unwrap();
            let q = ui.get_search().to_lowercase();
            let mine = ui.get_mine();
            let rows: Vec<_> = all
                .iter()
                .filter(|r| {
                    (!mine || r[5] == "1")
                        && (q.is_empty() || r[..5].iter().any(|c| c.to_lowercase().contains(&q)))
                })
                .map(|r| {
                    ModelRc::new(VecModel::from(
                        r[..5]
                            .iter()
                            .map(|c| SharedString::from(*c))
                            .collect::<Vec<_>>(),
                    ))
                })
                .collect();
            ui.set_status(format!("{} porte", rows.len()).into());
            model.set_vec(rows);
        }
    };
    render();
    ui.on_filter(render.clone());
    ui.on_refresh(render.clone());
    {
        let model = model.clone();
        ui.on_stop(move |i| {
            if let Some(row) = model.row_data(i as usize) {
                eprintln!("ferma: porta {}", row.row_data(0).unwrap_or_default());
            }
        });
    }

    let holder: Rc<RefCell<Option<wry::WebView>>> = Rc::default();
    let set_theme = {
        let (weak, themes, current, holder) = (
            ui.as_weak(),
            themes.clone(),
            current.clone(),
            holder.clone(),
        );
        move |i: usize| {
            *current.borrow_mut() = i;
            apply(&weak.unwrap(), &themes[i], holder.borrow().as_ref());
        }
    };
    {
        let (set_theme, current, n) = (set_theme.clone(), current.clone(), themes.len());
        ui.on_next_theme(move || {
            let next = (*current.borrow() + 1) % n;
            set_theme(next);
        });
    }

    let bounds = |ui: &Section| Rect {
        position: dpi::LogicalPosition::new(ui.get_web_x() as f64, ui.get_web_y() as f64).into(),
        size: dpi::LogicalSize::new(ui.get_web_w() as f64, ui.get_web_h() as f64).into(),
    };
    // La webview si crea appena la finestra nativa esiste (su macOS non subito dopo l'avvio: prima
    // Slint non ha ancora l'handle di winit), come figlia della finestra Slint
    let create = {
        let (weak, holder, themes, current) = (
            ui.as_weak(),
            holder.clone(),
            themes.clone(),
            current.clone(),
        );
        let mut done = std::env::var_os("KELBO_SPIKE_NO_WEB").is_some();
        move || {
            if done {
                return;
            }
            let ui = weak.unwrap();
            let handle = ui.window().window_handle();
            if wry::raw_window_handle::HasWindowHandle::window_handle(&handle).is_err() {
                return;
            }
            done = true;
            let t = &themes[*current.borrow()];
            let html = TERMINAL.replace("__THEME__", &theme::web_css(&t.tokens));
            match WebViewBuilder::new()
                .with_html(html)
                .with_bounds(bounds(&ui))
                .build_as_child(&handle)
            {
                Ok(w) => *holder.borrow_mut() = Some(w),
                Err(e) => eprintln!("webview: {e}"),
            }
        }
    };
    let follow = Timer::default();
    {
        let (weak, holder) = (ui.as_weak(), holder.clone());
        let mut last = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut create = create;
        follow.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            create();
            #[cfg(target_os = "linux")]
            while gtk::is_initialized() && gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            let ui = weak.unwrap();
            let now = (
                ui.get_web_x(),
                ui.get_web_y(),
                ui.get_web_w(),
                ui.get_web_h(),
            );
            if now != last
                && let Some(w) = holder.borrow().as_ref()
            {
                let _ = w.set_bounds(bounds(&ui));
                last = now;
            }
        });
    }
    let switcher = Timer::default();
    if let Some((id, secs)) = switch
        && let Some(i) = themes.iter().position(|t| t.id == id)
    {
        let set_theme = set_theme.clone();
        switcher.start(
            TimerMode::SingleShot,
            Duration::from_secs(secs),
            move || set_theme(i),
        );
    }
    let quit = Timer::default();
    if let Some(secs) = shot {
        let holder = holder.clone();
        quit.start(
            TimerMode::SingleShot,
            Duration::from_secs(secs),
            move || {
                // la webview figlia va chiusa prima della finestra che la contiene
                holder.borrow_mut().take();
                let _ = slint::quit_event_loop();
            },
        );
    }
    ui.window().on_close_requested({
        let holder = holder.clone();
        move || {
            holder.borrow_mut().take();
            slint::CloseRequestResponse::HideWindow
        }
    });
    ui.run()?;
    Ok(())
}
