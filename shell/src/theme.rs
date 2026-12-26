//! Temi di Kelbo per le parti native: il blocco `:root` di un foglio di tema (o di shell.css per il
//! tema predefinito) letto come variabile → colore. I temi contengono solo variabili con colori
//! `#esadecimale` o `rgb()/rgba()` (docs/EXTENSIONS.md, Themes; `themeProblems` del testkit):
//! quello che non è un colore (font, raggio) si ignora.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

pub type Tokens = BTreeMap<String, Rgba>;

/// Le variabili del primo blocco `:root…{ }` del foglio
pub fn parse(css: &str) -> Tokens {
    let css = strip_comments(css);
    let mut out = Tokens::new();
    let Some(start) = css.find(":root") else {
        return out;
    };
    let rest = &css[start..];
    let (Some(open), Some(close)) = (rest.find('{'), rest.find('}')) else {
        return out;
    };
    for decl in rest[open + 1..close].split(';') {
        let Some((name, value)) = decl.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        if let (Some(n), Some(c)) = (name.strip_prefix("--"), color(value)) {
            out.insert(n.to_string(), c);
        }
    }
    out
}

fn strip_comments(css: &str) -> String {
    let mut s = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        s.push_str(&rest[..i]);
        rest = rest[i + 2..]
            .find("*/")
            .map_or("", |j| &rest[i + 2 + j + 2..]);
    }
    s.push_str(rest);
    s
}

/// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(r,g,b)`, `rgba(r,g,b,a)`
pub fn color(v: &str) -> Option<Rgba> {
    if let Some(h) = v.strip_prefix('#') {
        let d = |i: usize, n: usize| u8::from_str_radix(h.get(i..i + n)?, 16).ok();
        let x = |i: usize| d(i, 1).map(|v| v * 17);
        return match h.len() {
            3 => Some(Rgba(x(0)?, x(1)?, x(2)?, 255)),
            4 => Some(Rgba(x(0)?, x(1)?, x(2)?, x(3)?)),
            6 => Some(Rgba(d(0, 2)?, d(2, 2)?, d(4, 2)?, 255)),
            8 => Some(Rgba(d(0, 2)?, d(2, 2)?, d(4, 2)?, d(6, 2)?)),
            _ => None,
        };
    }
    let inner = v
        .strip_prefix("rgba(")
        .or_else(|| v.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let p: Vec<&str> = inner.split(',').map(str::trim).collect();
    let c = |s: &str| s.parse::<u8>().ok();
    let a = match p.get(3) {
        Some(a) => (a.parse::<f32>().ok()?.clamp(0.0, 1.0) * 255.0).round() as u8,
        None => 255,
    };
    (p.len() == 3 || p.len() == 4).then_some(())?;
    Some(Rgba(c(p[0])?, c(p[1])?, c(p[2])?, a))
}

/// Il foglio da dare ai blocchi web: le stesse variabili, su `:root` (vale con o senza data-theme)
pub fn web_css(tokens: &Tokens) -> String {
    let mut s = String::from(":root{");
    for (n, Rgba(r, g, b, a)) in tokens {
        s.push_str(&format!(
            "--{n}:rgba({r},{g},{b},{:.3});",
            *a as f32 / 255.0
        ));
    }
    s.push('}');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temi_veri() {
        let dark = parse(include_str!("../../public/core/shell.css"));
        assert_eq!(dark["bg"], Rgba(0x0d, 0x11, 0x17, 255));
        assert!(!dark.contains_key("font") && !dark.contains_key("radius"));
        let light = parse(include_str!("../../native-spike/themes/light.css"));
        assert_eq!(light["bg"], Rgba(255, 255, 255, 255));
        assert_eq!(light["overlay"], Rgba(31, 35, 40, 115));
        // un tema definisce tutti i colori del tema predefinito
        for k in dark.keys() {
            assert!(light.contains_key(k), "manca --{k} nel tema chiaro");
        }
        assert_eq!(color("#abc"), Some(Rgba(0xaa, 0xbb, 0xcc, 255)));
        assert_eq!(color("red"), None);
        assert_eq!(color("rgba(1,2,3)"), Some(Rgba(1, 2, 3, 255)));
    }
}
