//! Contagocce su tutto lo schermo (azione `{ "eyedropper": "<chiave dello stato>" }`): la finestra
//! di Kelbo si riduce a icona, si fotografa lo schermo su cui era, e una finestra a tutto schermo
//! mostra la foto con una lente sotto il puntatore e il colore del pixel. Clic: il colore
//! (`#rrggbb`) va alla funzione data; Esc o clic destro: niente.
//!
//! La foto: `xcap` su macOS (serve il permesso Registrazione schermo) e Windows, X11 (`GetImage`
//! della finestra radice) su Linux, dove Kelbo gira comunque in X11 o XWayland.

use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer};
use slint_interpreter::{ComponentInstance, Value as SV};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Una foto dello schermo: pixel RGBA e dove sta lo schermo (in punti logici)
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub x: i32,
    pub y: i32,
    pub logical_w: f32,
    pub logical_h: f32,
}

impl Shot {
    /// Il colore del pixel sotto un punto della finestra (coordinate logiche della foto)
    pub fn hex_at(&self, lx: f32, ly: f32) -> Option<String> {
        if self.width == 0 || self.height == 0 || self.logical_w <= 0.0 || self.logical_h <= 0.0 {
            return None;
        }
        let px = ((lx / self.logical_w) * self.width as f32).floor();
        let py = ((ly / self.logical_h) * self.height as f32).floor();
        if px < 0.0 || py < 0.0 {
            return None;
        }
        let (px, py) = (px as u32, py as u32);
        if px >= self.width || py >= self.height {
            return None;
        }
        let i = ((py * self.width + px) * 4) as usize;
        let p = self.rgba.get(i..i + 3)?;
        Some(format!("#{:02x}{:02x}{:02x}", p[0], p[1], p[2]))
    }
}

#[cfg(any(target_os = "macos", windows))]
pub fn capture(x: i32, y: i32) -> Result<Shot, String> {
    let m = match xcap::Monitor::from_point(x, y) {
        Ok(m) => m,
        Err(_) => xcap::Monitor::all()
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .ok_or("no screen")?,
    };
    let img = m.capture_image().map_err(|e| e.to_string())?;
    let (mx, my) = (m.x().unwrap_or(0), m.y().unwrap_or(0));
    let scale = m.scale_factor().unwrap_or(1.0).max(0.1);
    let (w, h) = (img.width(), img.height());
    // su macOS x, y, larghezza e altezza del monitor sono in punti; su Windows in pixel
    let (lw, lh, lx, ly) = if cfg!(target_os = "macos") {
        (w as f32 / scale, h as f32 / scale, mx, my)
    } else {
        (
            w as f32 / scale,
            h as f32 / scale,
            (mx as f32 / scale) as i32,
            (my as f32 / scale) as i32,
        )
    };
    Ok(Shot {
        width: w,
        height: h,
        rgba: img.into_raw(),
        x: lx,
        y: ly,
        logical_w: lw,
        logical_h: lh,
    })
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn capture(_x: i32, _y: i32) -> Result<Shot, String> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
    let (conn, n) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let screen = &conn.setup().roots[n];
    let (w, h) = (screen.width_in_pixels, screen.height_in_pixels);
    let reply = conn
        .get_image(ImageFormat::Z_PIXMAP, screen.root, 0, 0, w, h, !0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    if reply.depth < 24 || reply.data.len() < (w as usize) * (h as usize) * 4 {
        return Err(format!("X11: depth {}", reply.depth));
    }
    // ZPixmap a 24/32 bit: B, G, R, X per pixel
    let mut rgba = Vec::with_capacity(reply.data.len());
    for p in reply.data.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    Ok(Shot {
        width: w as u32,
        height: h as u32,
        rgba,
        x: 0,
        y: 0,
        logical_w: w as f32,
        logical_h: h as f32,
    })
}

const SOURCE: &str = r#"
export component Dropper inherits Window {
    in property <image> shot;
    in property <string> hex;
    in property <color> swatch;
    in property <string> hint;
    in property <length> lens: 132px;
    in property <float> zoom: 8;
    callback hover(length, length);
    callback picked(length, length);
    callback cancel();
    no-frame: true;
    always-on-top: true;
    title: "Kelbo";
    forward-focus: keys;
    keys := FocusScope {
        key-pressed(e) => {
            if (e.text == Key.Escape) { root.cancel(); return accept; }
            reject
        }
    }
    Image { source: root.shot; width: root.width; height: root.height; image-fit: fill; }
    area := TouchArea {
        mouse-cursor: crosshair;
        pointer-event(e) => {
            if (e.kind == PointerEventKind.move) { root.hover(self.mouse-x, self.mouse-y); }
            if (e.kind == PointerEventKind.down && e.button == PointerEventButton.right) { root.cancel(); }
        }
        clicked => { root.picked(self.mouse-x, self.mouse-y); }
    }
    // la lente: la foto ingrandita intorno al puntatore, con il pixel al centro segnato
    lens := Rectangle {
        property <length> px: area.mouse-x;
        property <length> py: area.mouse-y;
        x: px + 24px + root.lens > root.width ? px - 24px - root.lens : px + 24px;
        y: py + 24px + root.lens + 30px > root.height ? py - 24px - root.lens - 30px : py + 24px;
        width: root.lens;
        height: root.lens + 30px;
        border-radius: 8px;
        background: #111;
        border-width: 1px;
        border-color: #fff8;
        clip: true;
        visible: area.has-hover;
        Rectangle {
            x: 0; y: 0; width: root.lens; height: root.lens; clip: true;
            Image {
                source: root.shot;
                image-rendering: pixelated;
                image-fit: fill;
                width: root.width * root.zoom;
                height: root.height * root.zoom;
                x: root.lens / 2 - lens.px * root.zoom;
                y: root.lens / 2 - lens.py * root.zoom;
            }
            Rectangle {
                x: root.lens / 2 - root.zoom * 1px / 2;
                y: root.lens / 2 - root.zoom * 1px / 2;
                width: root.zoom * 1px; height: root.zoom * 1px;
                border-width: 1px; border-color: white;
            }
        }
        HorizontalLayout {
            y: root.lens; height: 30px; padding: 6px; spacing: 6px;
            Rectangle { width: 18px; background: root.swatch; border-radius: 3px; border-width: 1px; border-color: #fff8; }
            Text { text: root.hex; color: white; vertical-alignment: center; font-family: "monospace"; }
        }
    }
    Rectangle {
        x: (root.width - self.width) / 2; y: 24px;
        width: tip.preferred-width + 24px; height: 32px;
        border-radius: 16px; background: #000c;
        tip := Text { text: root.hint; color: white; vertical-alignment: center; horizontal-alignment: center; }
    }
}
"#;

thread_local! {
    static OPEN: RefCell<Option<ComponentInstance>> = const { RefCell::new(None) };
}

/// Riduce `main` a icona, fotografa lo schermo dove stava e apre il contagocce; `done` riceve il
/// colore scelto o `None` (annullato), `failed` l'errore della foto. La finestra torna com'era.
pub fn start(
    weak: slint::Weak<ComponentInstance>,
    hint: String,
    done: impl FnOnce(Option<String>) + 'static,
    failed: impl FnOnce(String) + 'static,
) {
    if OPEN.with(|o| o.borrow().is_some()) {
        return;
    }
    let Some(ui) = weak.upgrade() else { return };
    let main = ui.window();
    // un punto della finestra di Kelbo, per lo schermo su cui sta: in punti su macOS, in pixel
    // su Windows (come li vuole xcap)
    let (pos, size, scale) = (main.position(), main.size(), main.scale_factor());
    let (cx, cy) = if cfg!(target_os = "macos") {
        let l = pos.to_logical(scale);
        (
            l.x as i32 + (size.width as f32 / scale / 2.0) as i32,
            l.y as i32 + 40,
        )
    } else {
        (pos.x + size.width as i32 / 2, pos.y + 40)
    };
    main.set_minimized(true);
    let timer = Timer::default();
    let keep = Rc::new(RefCell::new(None::<Timer>));
    let keep2 = keep.clone();
    let mut done = Some(done);
    let mut failed = Some(failed);
    // il tempo per togliere la finestra di Kelbo dallo schermo prima della foto
    timer.start(
        slint::TimerMode::SingleShot,
        Duration::from_millis(450),
        move || {
            keep2.borrow_mut().take();
            let restore = {
                let weak = weak.clone();
                move || {
                    if let Some(w) = weak.upgrade() {
                        w.window().set_minimized(false);
                        let _ = w.window().show();
                    }
                }
            };
            let shot = match capture(cx, cy) {
                Ok(s) => s,
                Err(e) => {
                    restore();
                    if let Some(f) = failed.take() {
                        f(e);
                    }
                    return;
                }
            };
            match open(shot, hint.clone(), restore, done.take()) {
                Ok(()) => {}
                Err(e) => {
                    if let Some(w) = weak.upgrade() {
                        w.window().set_minimized(false);
                    }
                    if let Some(f) = failed.take() {
                        f(e);
                    }
                }
            }
        },
    );
    *keep.borrow_mut() = Some(timer);
    // il timer vive finché non scatta
    std::mem::forget(keep);
}

fn open(
    shot: Shot,
    hint: String,
    restore: impl Fn() + Clone + 'static,
    done: Option<impl FnOnce(Option<String>) + 'static>,
) -> Result<(), String> {
    let compiler = slint_interpreter::Compiler::default();
    let result = crate::spin_on(compiler.build_from_source(SOURCE.into(), "dropper.slint".into()));
    let def = result.component("Dropper").ok_or("dropper.slint")?;
    let ui = def.create().map_err(|e| e.to_string())?;
    let buf =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&shot.rgba, shot.width, shot.height);
    let _ = ui.set_property("shot", SV::Image(Image::from_rgba8(buf)));
    let _ = ui.set_property("hint", SV::String(SharedString::from(hint)));
    let shot = Rc::new(shot);
    let done = Rc::new(RefCell::new(done));
    let finish = {
        let done = done.clone();
        let restore = restore.clone();
        move |hex: Option<String>| {
            OPEN.with(|o| {
                if let Some(ui) = o.borrow_mut().take() {
                    let _ = ui.hide();
                }
            });
            restore();
            if let Some(d) = done.borrow_mut().take() {
                d(hex);
            }
        }
    };
    {
        let (weak, shot) = (ui.as_weak(), shot.clone());
        let _ = ui.set_callback("hover", move |a| {
            if let ([SV::Number(x), SV::Number(y)], Some(ui)) = (a, weak.upgrade())
                && let Some(hex) = shot.hex_at(*x as f32, *y as f32)
            {
                let c = slint::Color::from_rgb_u8(
                    u8::from_str_radix(&hex[1..3], 16).unwrap_or(0),
                    u8::from_str_radix(&hex[3..5], 16).unwrap_or(0),
                    u8::from_str_radix(&hex[5..7], 16).unwrap_or(0),
                );
                let _ = ui.set_property("swatch", SV::Brush(c.into()));
                let _ = ui.set_property("hex", SV::String(hex.into()));
            }
            SV::Void
        });
    }
    {
        let (finish, shot) = (finish.clone(), shot.clone());
        let _ = ui.set_callback("picked", move |a| {
            if let [SV::Number(x), SV::Number(y)] = a {
                let hex = shot.hex_at(*x as f32, *y as f32);
                let f = finish.clone();
                // fuori dal callback: la finestra si chiude dopo l'evento
                slint::Timer::single_shot(Duration::from_millis(0), move || f(hex));
            }
            SV::Void
        });
    }
    {
        let finish = finish.clone();
        let _ = ui.set_callback("cancel", move |_| {
            let f = finish.clone();
            slint::Timer::single_shot(Duration::from_millis(0), move || f(None));
            SV::Void
        });
    }
    let w = ui.window();
    w.set_position(slint::LogicalPosition::new(shot.x as f32, shot.y as f32));
    w.set_size(slint::LogicalSize::new(shot.logical_w, shot.logical_h));
    ui.show().map_err(|e| e.to_string())?;
    w.set_fullscreen(true);
    OPEN.with(|o| *o.borrow_mut() = Some(ui));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_sotto_il_puntatore() {
        // 2×2 pixel su uno schermo di 1×1 punti (fattore 2)
        let s = Shot {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 18, 52, 86, 255,
            ],
            x: 0,
            y: 0,
            logical_w: 1.0,
            logical_h: 1.0,
        };
        assert_eq!(s.hex_at(0.1, 0.1).as_deref(), Some("#ff0000"));
        assert_eq!(s.hex_at(0.9, 0.1).as_deref(), Some("#00ff00"));
        assert_eq!(s.hex_at(0.9, 0.9).as_deref(), Some("#123456"));
        assert_eq!(s.hex_at(1.5, 0.1), None);
        assert_eq!(s.hex_at(-0.1, 0.1), None);
    }
}
