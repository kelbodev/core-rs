//! Prova: una sezione nativa in Slint (barra, tabella) con sotto un blocco web (wry, webview figlia
//! della stessa finestra), che segue l'area che il layout nativo gli dà quando la finestra cambia.
//! `--shot <secondi>`: si chiude da sola dopo quei secondi (per lo screenshot in CI o con Xvfb).

use slint::{Model, ModelRc, SharedString, StandardListViewItem, Timer, TimerMode, VecModel};
use std::rc::Rc;
use std::time::Duration;
use wry::{Rect, WebViewBuilder, dpi};

slint::slint! {
    #[edition = "1.19"]
    import { Button, CheckBox, LineEdit, StandardTableView, VerticalBox, HorizontalBox } from "std-widgets.slint";

    export component Section inherits Window {
        title: "Kelbo — prova Slint + webview";
        preferred-width: 1000px;
        preferred-height: 700px;
        in property <[[StandardListViewItem]]> rows;
        in-out property <string> search;
        in-out property <bool> mine: true;
        in property <string> status;
        // area del blocco web, in pixel logici rispetto alla finestra
        out property <length> web-x: web.absolute-position.x;
        out property <length> web-y: web.absolute-position.y;
        out property <length> web-w: web.width;
        out property <length> web-h: web.height;
        callback refresh();
        callback filter();
        callback stop(int);

        VerticalBox {
            HorizontalBox {
                padding: 0;
                LineEdit { placeholder-text: "Cerca porta, processo, progetto…"; text <=> root.search; edited => { root.filter(); } }
                CheckBox { text: "Solo i miei processi"; checked <=> root.mine; toggled => { root.filter(); } }
                Text { text: root.status; vertical-alignment: center; }
                Button { text: "Aggiorna"; clicked => { root.refresh(); } }
            }
            table := StandardTableView {
                min-height: 160px;
                columns: [{ title: "Porta" }, { title: "Processo" }, { title: "PID" }, { title: "Avviato da" }, { title: "Comando" }];
                rows: root.rows;
            }
            HorizontalBox {
                padding: 0;
                Text { text: "Terminale (blocco web)"; vertical-alignment: center; font-weight: 700; }
                Button { text: "Ferma la riga selezionata"; enabled: table.current-row >= 0; clicked => { root.stop(table.current-row); } }
            }
            web := Rectangle {
                min-height: 220px;
                background: #0d1117;
            }
        }
    }
}

const TERMINAL: &str = r#"<!doctype html><html><body style="margin:0;background:#0d1117;color:#c9d1d9;font:14px ui-monospace,monospace">
<pre id="t" style="margin:0;padding:10px;white-space:pre-wrap">$ npm run start
&gt; shop@1.0.0 start
&gt; ng serve --port 4200

✔ Browser application bundle generation complete.
** Angular Live Development Server is listening on localhost:4200 **
</pre><script>
let n = 0; setInterval(() => { document.getElementById('t').textContent += `[webview] tick ${++n} · ${innerWidth}×${innerHeight}\n`; }, 500);
</script></body></html>"#;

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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let shot = std::env::args()
        .skip_while(|a| a != "--shot")
        .nth(1)
        .and_then(|s| s.parse::<u64>().ok());

    #[cfg(target_os = "linux")]
    if std::env::var_os("KELBO_SPIKE_NO_WEB").is_none() {
        gtk::init()?;
    }

    let ui = Section::new()?;
    let all = Rc::new(port_rows());
    let model = Rc::new(VecModel::<ModelRc<StandardListViewItem>>::default());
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
                    let cells: Vec<StandardListViewItem> = r[..5]
                        .iter()
                        .map(|c| StandardListViewItem::from(SharedString::from(*c)))
                        .collect();
                    ModelRc::new(VecModel::from(cells))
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
                eprintln!(
                    "ferma: porta {}",
                    row.row_data(0)
                        .map(|c| c.text.to_string())
                        .unwrap_or_default()
                );
            }
        });
    }

    // La webview si crea quando la finestra esiste davvero (dopo show), come figlia della finestra Slint
    let holder: Rc<std::cell::RefCell<Option<wry::WebView>>> = Rc::default();
    let bounds = |ui: &Section| Rect {
        position: dpi::LogicalPosition::new(ui.get_web_x() as f64, ui.get_web_y() as f64).into(),
        size: dpi::LogicalSize::new(ui.get_web_w() as f64, ui.get_web_h() as f64).into(),
    };
    {
        let (weak, holder) = (ui.as_weak(), holder.clone());
        Timer::single_shot(Duration::from_millis(50), move || {
            let ui = weak.unwrap();
            // solo per misurare la parte nativa da sola
            if std::env::var_os("KELBO_SPIKE_NO_WEB").is_some() {
                return;
            }
            let handle = ui.window().window_handle();
            match WebViewBuilder::new()
                .with_html(TERMINAL)
                .with_bounds(bounds(&ui))
                .build_as_child(&handle)
            {
                Ok(w) => *holder.borrow_mut() = Some(w),
                Err(e) => eprintln!("webview: {e}"),
            }
        });
    }
    // Segue l'area del layout (ridimensionamenti) e, su Linux, fa girare il ciclo di GTK per WebKitGTK
    let follow = Timer::default();
    {
        let (weak, holder) = (ui.as_weak(), holder.clone());
        let mut last = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        follow.start(TimerMode::Repeated, Duration::from_millis(16), move || {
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
