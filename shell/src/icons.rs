//! Icone di Lucide dallo sprite che Kelbo serve alla pagina (`core/vendor/lucide/sprite.svg`):
//! un `<symbol id>` per icona, disegnato in bianco e colorato da Slint (`colorize`).

use std::collections::HashMap;

pub struct Sprite(
    HashMap<String, String>,
    std::cell::RefCell<HashMap<String, slint::Image>>,
);

impl Sprite {
    pub fn parse(svg: &str) -> Sprite {
        let mut out = HashMap::new();
        let mut rest = svg;
        while let Some(i) = rest.find("<symbol ") {
            rest = &rest[i..];
            let Some(head_end) = rest.find('>') else {
                break;
            };
            let head = &rest[..head_end];
            let Some(end) = rest.find("</symbol>") else {
                break;
            };
            if let Some(id) = attr(head, "id") {
                out.insert(id.to_string(), rest[head_end + 1..end].to_string());
            }
            rest = &rest[end + "</symbol>".len()..];
        }
        Sprite(out, Default::default())
    }

    /// L'icona `name` (nomi di Lucide: lettere minuscole, cifre e trattini)
    pub fn image(&self, name: &str) -> Option<slint::Image> {
        if !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return None;
        }
        if let Some(i) = self.1.borrow().get(name) {
            return Some(i.clone());
        }
        let inner = self.0.get(name)?;
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="#ffffff" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{inner}</svg>"##
        );
        let img = slint::Image::load_from_svg_data(svg.as_bytes()).ok()?;
        self.1.borrow_mut().insert(name.to_string(), img.clone());
        Some(img)
    }
}

fn attr<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let start = head.find(&key)? + key.len();
    let len = head[start..].find('"')?;
    Some(&head[start..start + len])
}

#[cfg(test)]
mod tests {
    #[test]
    fn simboli() {
        let s = super::Sprite::parse(
            r#"<svg><defs><symbol id="a-b" viewBox="0 0 24 24"><path d="M1 1" /></symbol><symbol id="c" viewBox="0 0 24 24"><circle r="2"/></symbol></defs></svg>"#,
        );
        assert_eq!(s.0.len(), 2);
        assert_eq!(s.0["a-b"], r#"<path d="M1 1" />"#);
        assert!(s.image("../x").is_none());
    }
}
