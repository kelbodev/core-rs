//! Regole di JavaScript che Kelbo 2 applica ai valori delle richieste e di config.json, rifatte
//! qui perché le risposte e i controlli restino uguali: veridicità, `String(v)`, `typeof`,
//! lunghezza in unità UTF-16, `trim()`, `Number(v)`.

use serde_json::{Map, Value};

/// `!!v`
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// `String(v)`; `None` (undefined) → "undefined"
pub fn string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) => "null".into(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| {
                if x.is_null() {
                    String::new()
                } else {
                    string(Some(x))
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
        Some(Value::Number(n)) => number_string(n),
        Some(Value::Bool(b)) => b.to_string(),
    }
}

fn number_string(n: &serde_json::Number) -> String {
    if n.is_f64() {
        let f = n.as_f64().unwrap_or(0.0);
        if f.fract() == 0.0 && f.abs() < 1e21 {
            return format!("{f:.0}");
        }
    }
    n.to_string()
}

/// `String(v)` di un valore presente
pub fn string_of(v: &Value) -> String {
    string(Some(v))
}

/// `typeof v` ("object" anche per null e liste)
pub fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => "object",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
    }
}

/// `s.length` (unità UTF-16)
pub fn len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.trim()`: gli spazi di Unicode più U+FEFF
pub fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// `isText(v, max)` di lib/validate.js: testo non vuoto (dopo trim) lungo al massimo `max`
pub fn is_text(v: Option<&Value>, max: usize) -> bool {
    matches!(v, Some(Value::String(s)) if !trim(s).is_empty() && len(s) <= max)
}

/// `Number(v)`: NaN come None
pub fn number(v: Option<&Value>) -> Option<f64> {
    match v {
        None => None,
        Some(Value::Null) => Some(0.0),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => {
            let t = trim(s);
            if t.is_empty() {
                Some(0.0)
            } else if t.contains(|c: char| c.is_ascii_alphabetic() && !"eE".contains(c))
                && t != "Infinity"
                && t != "-Infinity"
            {
                None
            } else {
                t.parse::<f64>().ok()
            }
        }
        Some(Value::Array(a)) if a.is_empty() => Some(0.0),
        Some(Value::Array(a)) if a.len() == 1 => number(Some(&Value::String(string(Some(&a[0]))))),
        Some(_) => None,
    }
}

/// Numero come valore JSON: intero se lo è (come JSON.stringify), altrimenti decimale; NaN → null
pub fn number_value(f: Option<f64>) -> Value {
    match f {
        Some(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.007_199_254_740_992e15 => {
            Value::from(f as i64)
        }
        Some(f) if f.is_finite() => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// `Number.isInteger(v)`
pub fn is_integer(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Number(n)) if n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0 && f.is_finite()))
}

/// Oggetto semplice (non null, non lista)
pub fn is_object(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Object(_)))
}

/// `{ ...a, ...b }`
pub fn spread(a: Option<&Value>, b: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for v in [a, b].into_iter().flatten() {
        if let Value::Object(m) = v {
            for (k, x) in m {
                out.insert(k.clone(), x.clone());
            }
        }
    }
    out
}

/// `JSON.stringify(v, null, 2)`
pub fn stringify_pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| "null".into())
}

/// Confronto di stringhe come `<` in JavaScript (unità UTF-16)
pub fn cmp_utf16(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

/// `s.slice(0, n)` di JavaScript: i primi `n` code unit UTF-16 (senza spezzare un carattere)
pub fn slice_utf16(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut end = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        end = i + c.len_utf8();
    }
    s[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn come_javascript() {
        assert!(
            !truthy(Some(&json!("")))
                && !truthy(Some(&json!(0)))
                && !truthy(None)
                && truthy(Some(&json!([])))
        );
        assert_eq!(string(Some(&json!([1, null, "a"]))), "1,,a");
        assert_eq!(string(Some(&json!(2.0))), "2");
        assert_eq!(string(Some(&json!({}))), "[object Object]");
        assert_eq!(len("😀"), 2);
        assert_eq!(number(Some(&json!(" 15 "))), Some(15.0));
        assert_eq!(number(Some(&json!("abc"))), None);
        assert_eq!(number(Some(&json!(true))), Some(1.0));
        assert_eq!(number_value(Some(15.0)), json!(15));
        assert!(
            is_integer(Some(&json!(3)))
                && !is_integer(Some(&json!(3.5)))
                && !is_integer(Some(&json!("3")))
        );
        assert_eq!(
            stringify_pretty(&json!({ "b": [], "a": { "x": 1 } })),
            "{\n  \"b\": [],\n  \"a\": {\n    \"x\": 1\n  }\n}"
        );
    }
}
