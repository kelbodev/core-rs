//! SemVer minimo come `lib/semver.js` di Kelbo 2: versioni "X.Y.Z" (con "-pre" e "+build"
//! opzionali) e intervalli come in npm: "^2.0", "~1.4.2", ">=2.1 <3", "2.x", "*", alternative
//! con "||". Le pre-release contano come la versione finale in `satisfies`.

use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

fn digits(s: &str) -> Option<u64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // come `+m[1]` in JavaScript: numeri enormi diventano comunque un numero
    Some(s.parse::<u64>().unwrap_or(u64::MAX))
}

fn ident_ok(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// `v?X.Y.Z(-pre)?(+build)?`
pub fn parse(v: &str) -> Option<Version> {
    let v = crate::js::trim(v);
    let v = v.strip_prefix('v').unwrap_or(v);
    let (v, build) = match v.split_once('+') {
        Some((a, b)) => (a, Some(b)),
        None => (v, None),
    };
    if let Some(b) = build
        && !ident_ok(b)
    {
        return None;
    }
    let (core, pre) = match v.split_once('-') {
        Some((a, p)) => (a, Some(p)),
        None => (v, None),
    };
    if let Some(p) = pre
        && !ident_ok(p)
    {
        return None;
    }
    let mut parts = core.split('.');
    let major = digits(parts.next()?)?;
    let minor = digits(parts.next()?)?;
    let patch = digits(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some(Version {
        major,
        minor,
        patch,
        pre: pre.map(str::to_string),
    })
}

pub fn valid(v: &str) -> bool {
    parse(v).is_some()
}

/// Le pre-release vengono prima della versione finale; tra pre-release si confrontano gli
/// identificatori separati da "." come in SemVer: i numerici per valore (alpha.10 > alpha.9),
/// un numerico prima di uno alfanumerico, a parità di prefisso la più corta prima
pub fn compare(x: &Version, y: &Version) -> Ordering {
    (x.major, x.minor, x.patch)
        .cmp(&(y.major, y.minor, y.patch))
        .then_with(|| match (&x.pre, &y.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => compare_pre(a, b),
        })
}

fn compare_pre(a: &str, b: &str) -> Ordering {
    let num = |s: &str| {
        (!s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
            .then(|| s.parse::<u64>().ok())
            .flatten()
    };
    let (mut ia, mut ib) = (a.split('.'), b.split('.'));
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) => {
                let o = match (num(p), num(q)) {
                    (Some(m), Some(n)) => m.cmp(&n),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => crate::js::cmp_utf16(p, q),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

pub fn compare_str(a: &str, b: &str) -> Option<Ordering> {
    Some(compare(&parse(a)?, &parse(b)?))
}

#[derive(Clone, Copy)]
struct Partial {
    major: Option<u64>,
    minor: Option<u64>,
    patch: Option<u64>,
}

fn partial(text: &str) -> Option<Partial> {
    let t = text.strip_prefix('v').unwrap_or(text);
    let (t, pre) = match t.split_once('-') {
        Some((a, p)) => (a, Some(p)),
        None => (t, None),
    };
    if let Some(p) = pre
        && !ident_ok(p)
    {
        return None;
    }
    let part = |s: &str| -> Option<Option<u64>> {
        if s == "x" || s == "X" || s == "*" {
            Some(None)
        } else {
            digits(s).map(Some)
        }
    };
    let parts: Vec<&str> = t.split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let major = part(parts[0])?;
    let minor = match parts.get(1) {
        Some(s) => part(s)?,
        None => None,
    };
    let patch = match parts.get(2) {
        Some(s) => part(s)?,
        None => None,
    };
    Some(Partial {
        major,
        minor,
        patch,
    })
}

type Check = Box<dyn Fn(&Version) -> bool>;

fn v3(major: u64, minor: u64, patch: u64) -> Version {
    Version {
        major,
        minor,
        patch,
        pre: None,
    }
}

fn comparator(text: &str) -> Option<Check> {
    let ops = [">=", "<=", "^", "~", ">", "<", "="];
    let (op, rest) = ops
        .iter()
        .find_map(|op| text.strip_prefix(op).map(|r| (*op, r)))
        .unwrap_or(("", text));
    let rest = rest.trim_start();
    if rest.is_empty() {
        return None;
    }
    let p = partial(rest)?;
    let lo = v3(
        p.major.unwrap_or(0),
        p.minor.unwrap_or(0),
        p.patch.unwrap_or(0),
    );
    let ge = {
        let lo = lo.clone();
        move |v: &Version| compare(v, &lo) != Ordering::Less
    };
    let below = |u: Version| move |v: &Version| compare(v, &u) == Ordering::Less;
    let all: Check = Box::new(|_| true);
    Some(match op {
        "^" => {
            if p.major.is_none() {
                return Some(all);
            }
            let upper = if lo.major > 0 || p.minor.is_none() {
                v3(lo.major + 1, 0, 0)
            } else if lo.minor > 0 || p.patch.is_none() {
                v3(0, lo.minor + 1, 0)
            } else {
                v3(0, 0, lo.patch + 1)
            };
            let b = below(upper);
            Box::new(move |v| ge(v) && b(v))
        }
        "~" => {
            if p.major.is_none() {
                return Some(all);
            }
            let upper = if p.minor.is_none() {
                v3(lo.major + 1, 0, 0)
            } else {
                v3(lo.major, lo.minor + 1, 0)
            };
            let b = below(upper);
            Box::new(move |v| ge(v) && b(v))
        }
        ">=" => Box::new(ge),
        ">" => {
            let from = if p.minor.is_none() {
                Some(v3(lo.major + 1, 0, 0))
            } else if p.patch.is_none() {
                Some(v3(lo.major, lo.minor + 1, 0))
            } else {
                None
            };
            match from {
                Some(f) => Box::new(move |v| compare(v, &f) != Ordering::Less),
                None => Box::new(move |v| compare(v, &lo) == Ordering::Greater),
            }
        }
        "<" => Box::new(below(lo)),
        "<=" => {
            if p.minor.is_none() {
                Box::new(below(v3(lo.major + 1, 0, 0)))
            } else if p.patch.is_none() {
                Box::new(below(v3(lo.major, lo.minor + 1, 0)))
            } else {
                Box::new(move |v| compare(v, &lo) != Ordering::Greater)
            }
        }
        _ => {
            if p.major.is_none() {
                all
            } else if p.minor.is_none() {
                Box::new(move |v| v.major == lo.major)
            } else if p.patch.is_none() {
                Box::new(move |v| v.major == lo.major && v.minor == lo.minor)
            } else {
                Box::new(move |v| compare(v, &lo) == Ordering::Equal)
            }
        }
    })
}

/// Toglie lo spazio dopo un operatore ("> = 2" resta non valido, ">= 2" diventa ">=2")
fn glue_ops(alt: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = alt.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        out.push(c);
        let is_op_end = matches!(c, '^' | '~' | '>' | '<' | '=')
            && !(matches!(c, '>' | '<') && chars.get(i + 1) == Some(&'='));
        i += 1;
        if is_op_end {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
        }
    }
    out
}

fn range(text: &str) -> Option<Vec<Vec<Check>>> {
    if crate::js::trim(text).is_empty() || crate::js::len(text) > 200 {
        return None;
    }
    let mut alts = Vec::new();
    for alt in text.split("||") {
        let glued = glue_ops(crate::js::trim(alt));
        let parts: Vec<&str> = glued.split_whitespace().collect();
        if parts.is_empty() {
            return None;
        }
        let mut fns = Vec::new();
        for p in parts {
            fns.push(comparator(p)?);
        }
        alts.push(fns);
    }
    Some(alts)
}

pub fn valid_range(text: &str) -> bool {
    range(text).is_some()
}

/// La versione (anche pre-release, contata come finale) è nell'intervallo?
pub fn satisfies(version: &str, text: &str) -> bool {
    let (Some(mut v), Some(alts)) = (parse(version), range(text)) else {
        return false;
    };
    v.pre = None;
    alts.iter().any(|fns| fns.iter().all(|f| f(&v)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn prerelease_numeric_identifiers() {
        use std::cmp::Ordering::*;
        assert_eq!(
            super::compare_str("3.0.0-alpha.10", "3.0.0-alpha.9"),
            Some(Greater)
        );
        assert_eq!(
            super::compare_str("3.0.0-beta.1", "3.0.0-alpha.10"),
            Some(Greater)
        );
        assert_eq!(
            super::compare_str("3.0.0-alpha", "3.0.0-alpha.1"),
            Some(Less)
        );
        assert_eq!(super::compare_str("3.0.0-1", "3.0.0-alpha"), Some(Less));
        assert_eq!(super::compare_str("3.0.0", "3.0.0-beta.1"), Some(Greater));
    }

    use super::*;

    #[test]
    fn ranges() {
        for (v, r, ok) in [
            ("2.59.0", "^2.0", true),
            ("2.59.0", "^2.60", false),
            ("3.0.0", "^2.0", false),
            ("2.0.0-dev", "^2.0", true),
            ("1.4.9", "~1.4.2", true),
            ("1.5.0", "~1.4.2", false),
            ("2.5.0", ">=2.1 <3", true),
            ("2.5.0", ">= 2.1 < 3", true),
            ("2.5.0", "2.x", true),
            ("2.5.0", "*", true),
            ("1.0.0", "^2 || ^1", true),
            ("0.2.5", "^0.2", true),
            ("0.3.0", "^0.2", false),
            ("0.0.4", "^0.0.3", false),
            ("2.1.0", ">2", false),
            ("3.0.0", ">2", true),
            ("2.9.9", "<=2", true),
        ] {
            assert_eq!(satisfies(v, r), ok, "{v} {r}");
        }
        assert!(!valid_range(""));
        assert!(!valid_range("abc"));
        assert!(!valid_range("^2 ||"));
        assert!(valid("v1.2.3-beta.1+b5"));
        assert!(!valid("1.2"));
        assert_eq!(compare_str("1.0.0-a", "1.0.0"), Some(Ordering::Less));
    }
}
