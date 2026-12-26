//! `setting.json` delle estensioni: validazione e normalizzazione come `validateManifest` di
//! `lib/extensions.js` di Kelbo 2. I messaggi sono quelli di Kelbo 2 (testo per chi scrive
//! l'estensione, non per l'interfaccia), e il manifest normalizzato ha le stesse chiavi.

use crate::js;
use crate::semver;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

fn ascii_re(s: &str, first: impl Fn(u8) -> bool, rest: impl Fn(u8) -> bool, max: usize) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= max && first(b[0]) && b[1..].iter().all(|&c| rest(c))
}
const LOW: fn(u8) -> bool = |c| c.is_ascii_lowercase();
const LOWNUM: fn(u8) -> bool = |c| c.is_ascii_lowercase() || c.is_ascii_digit();
const LOWNUM_DASH: fn(u8) -> bool = |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';

/// `^[a-z0-9][a-z0-9-]{0,39}$`
pub fn code_ok(s: &str) -> bool {
    ascii_re(s, LOWNUM, LOWNUM_DASH, 40)
}
/// `^[a-z][a-z0-9-]{0,39}$` (tratti, capacità, punti degli add-on)
fn id_ok(s: &str) -> bool {
    ascii_re(s, LOW, LOWNUM_DASH, 40)
}
fn config_key_ok(s: &str) -> bool {
    ascii_re(
        s,
        |c| c.is_ascii_alphabetic(),
        |c| c.is_ascii_alphanumeric() || c == b'_',
        64,
    )
}
fn color_ok(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|c| c.is_ascii_hexdigit())
}
fn handler_ok(s: &str) -> bool {
    let w = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    ascii_re(
        s,
        |c| c.is_ascii_alphabetic() || c == b'_' || c == b'$',
        w,
        64,
    )
}
fn mcp_name_ok(s: &str) -> bool {
    ascii_re(
        s,
        LOW,
        |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_',
        48,
    )
}
fn npm_pkg_ok(s: &str) -> bool {
    let first = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'~';
    let rest = |c: u8| first(c) || c == b'.' || c == b'_';
    let part = |p: &str| ascii_re(p, first, rest, usize::MAX);
    match s.strip_prefix('@') {
        Some(scoped) => match scoped.split_once('/') {
            Some((scope, name)) => part(scope) && part(name),
            None => false,
        },
        None => part(s),
    }
}

/// `^[A-Za-z0-9_.-]+(\/[A-Za-z0-9_.-]+)*$` senza segmenti "..": un file nella cartella
pub fn is_file(v: Option<&Value>) -> bool {
    let Some(Value::String(f)) = v else {
        return false;
    };
    f.split('/').all(|seg| {
        !seg.is_empty()
            && seg != ".."
            && seg
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'-')
    })
}

/// Una voce di `frontend.web`: un file, o una cartella con `/` alla fine (`vendor/xterm/`), i cui
/// file servono alla pagina di un blocco web
fn is_web_entry(v: &Value) -> bool {
    match v.as_str() {
        Some(f) => is_file(Some(&Value::String(
            f.strip_suffix('/').unwrap_or(f).to_string(),
        ))),
        None => false,
    }
}

/// `RE.test(v || '')`: il valore convertito in testo come fa `RegExp.test`
fn re_text(v: Option<&Value>) -> String {
    if js::truthy(v) {
        js::string(v)
    } else {
        String::new()
    }
}

/// Testo o mappa per lingua `{ "<tag>": "testo" }` (`isLocalizedText` di Kelbo 2)
pub fn is_localized_text(v: Option<&Value>) -> bool {
    match v {
        Some(Value::String(s)) => !js::trim(s).is_empty(),
        Some(Value::Object(m)) => {
            !m.is_empty()
                && m.iter().all(|(tag, s)| {
                    crate::i18n::valid_tag(tag)
                        && s.as_str().is_some_and(|s| !js::trim(s).is_empty())
                })
        }
        _ => false,
    }
}

fn present(v: Option<&Value>) -> bool {
    !matches!(v, None | Some(Value::Null))
}
fn is_bool(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Bool(_)))
}
fn obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}
fn get<'a>(v: Option<&'a Value>, k: &str) -> Option<&'a Value> {
    obj(v).and_then(|m| m.get(k))
}
fn s(v: Option<&Value>) -> String {
    js::string(v)
}
/// `x ?? []`: None se presente e non una lista
fn list_or_empty(v: Option<&Value>) -> Option<Vec<Value>> {
    match v {
        None | Some(Value::Null) => Some(vec![]),
        Some(Value::Array(a)) => Some(a.clone()),
        _ => None,
    }
}

const POSITIONS: [&str; 4] = ["tab", "tab-icon", "header", "sidebar"];
const METHODS: [&str; 4] = ["GET", "POST", "PUT", "DELETE"];

/// Controlla un setting.json e restituisce il manifest normalizzato
pub fn validate(m: &Value, folder: &str) -> Result<Value, String> {
    let fail =
        |msg: String| -> Result<Value, String> { Err(format!("{folder}/setting.json: {msg}")) };
    macro_rules! fail {
        ($($t:tt)*) => { return fail(format!($($t)*)) };
    }
    let Some(mo) = m.as_object() else {
        fail!("deve essere un oggetto JSON");
    };
    let f = |k: &str| mo.get(k);
    if !is_localized_text(f("name")) {
        fail!("\"name\" obbligatorio (testo o mappa per lingua)");
    }
    if present(f("description")) && !is_localized_text(f("description")) {
        fail!("\"description\" deve essere un testo o una mappa per lingua");
    }
    if !code_ok(&re_text(f("code"))) {
        fail!("\"code\" non valido (minuscole, numeri e -)");
    }
    let code = s(f("code"));
    if code == "core" {
        fail!("\"core\" è riservato (namespace delle traduzioni del core)");
    }
    if f("code").and_then(Value::as_str) != Some(folder) {
        fail!("\"code\" ({code}) deve coincidere con il nome della cartella");
    }
    if !color_ok(&re_text(f("color"))) {
        fail!("\"color\" deve essere #rrggbb");
    }
    let frontend_js = js::truthy(get(f("frontend"), "js"));
    let position_ok = f("position")
        .and_then(Value::as_str)
        .is_some_and(|p| POSITIONS.contains(&p));
    if (frontend_js || present(f("position"))) && !position_ok {
        fail!("\"position\" deve essere \"tab\", \"tab-icon\", \"header\" o \"sidebar\"");
    }
    if present(f("order"))
        && !f("order")
            .and_then(Value::as_f64)
            .is_some_and(f64::is_finite)
    {
        fail!("\"order\" deve essere un numero");
    }
    if present(f("reloadable")) && !is_bool(f("reloadable")) {
        fail!("\"reloadable\" deve essere true o false");
    }
    let version_ok = present(f("version")) && semver::valid(&s(f("version")));
    if !version_ok {
        fail!("\"version\" obbligatoria, in formato SemVer (es. 1.0.0)");
    }
    if present(f("kelbo")) && present(f("devdock")) && f("kelbo") != f("devdock") {
        fail!("\"kelbo\" e \"devdock\" indicano versioni diverse: tieni solo \"kelbo\"");
    }
    let range = if present(f("kelbo")) {
        f("kelbo")
    } else {
        f("devdock")
    };
    let range_s = range
        .and_then(Value::as_str)
        .filter(|r| semver::valid_range(r));
    let Some(range_s) = range_s else {
        fail!("\"kelbo\" obbligatorio: le versioni di Kelbo compatibili, es. \"^2.0\"");
    };

    if present(f("dependencies")) && !f("dependencies").is_some_and(Value::is_array) {
        fail!("\"dependencies\" deve essere una lista");
    }
    let mut deps: Vec<Value> = list_or_empty(f("dependencies")).unwrap_or_default();
    for d in &deps {
        if !js::truthy(Some(d)) || !code_ok(&re_text(d.get("code"))) {
            fail!("dipendenza senza \"code\" valido");
        }
        let dc = s(d.get("code"));
        if !is_bool(d.get("required")) {
            fail!("dipendenza \"{dc}\": \"required\" deve essere true o false");
        }
        if dc == code {
            fail!("un'estensione non può dipendere da sé stessa");
        }
    }

    // "kelbo3": range sulla versione di Kelbo 3, per le estensioni solo per Kelbo 3
    if present(f("kelbo3"))
        && !f("kelbo3").is_some_and(|v| v.as_str().is_some_and(|r| !r.trim().is_empty()))
    {
        fail!("\"kelbo3\" deve essere un intervallo di versioni");
    }

    let config = match list_or_empty(f("config")) {
        Some(c) if c.iter().all(|k| config_key_ok(&js::string_of(k))) => c,
        _ => fail!("\"config\" deve essere una lista di chiavi"),
    };

    let backend = f("backend");
    if present(backend) {
        // "native": true → backend in Rust compilato nel core (crate::native), senza modulo;
        // "executable": "<nome>" → eseguibile a parte in bin/ (crate::process), estensioni installate
        let executable = get(backend, "executable");
        if let Some(x) = executable
            && !x
                .as_str()
                .is_some_and(|n| crate::process::path_of(std::path::Path::new(""), n).is_some())
        {
            fail!("\"backend.executable\" deve essere il nome di un file in bin/");
        }
        if get(backend, "native") != Some(&Value::Bool(true))
            && executable.is_none()
            && !is_file(get(backend, "module"))
        {
            fail!("\"backend.module\" deve essere un file nella cartella");
        }
        let Some(routes) = list_or_empty(get(backend, "routes")) else {
            fail!("\"backend.routes\" deve essere una lista");
        };
        let mut seen = HashSet::new();
        for r in &routes {
            let method = r.get("method");
            if !method
                .and_then(Value::as_str)
                .is_some_and(|x| METHODS.contains(&x))
            {
                fail!("route con metodo non valido: {}", s(method));
            }
            let method = s(method);
            let path = r.get("path").and_then(Value::as_str);
            if !path.is_some_and(|p| p.starts_with('/')) {
                fail!("route {method}: \"path\" deve iniziare con /");
            }
            let path = path.unwrap_or_default();
            if !r
                .get("handler")
                .and_then(Value::as_str)
                .is_some_and(|h| !h.is_empty())
            {
                fail!("route {method} {path}: \"handler\" obbligatorio");
            }
            let id = format!("{method} {path}");
            if !seen.insert(id.clone()) {
                fail!("route duplicata: {id}");
            }
        }
    }

    let frontend = f("frontend");
    if present(frontend) {
        for k in ["html", "sidebar", "js", "css", "ui"] {
            if present(get(frontend, k)) && !is_file(get(frontend, k)) {
                fail!("\"frontend.{k}\" deve essere un file nella cartella");
            }
        }
        // i blocchi web di una sezione descritta (docs/NATIVE-UI.md)
        if present(get(frontend, "web"))
            && !get(frontend, "web")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().all(is_web_entry))
        {
            fail!(
                "\"frontend.web\" deve essere una lista di file o cartelle (con / alla fine) nella cartella"
            );
        }
        if present(get(frontend, "panel")) && !is_bool(get(frontend, "panel")) {
            fail!("\"frontend.panel\" deve essere true o false");
        }
    }

    let projects = f("projects");
    if present(projects) {
        if !projects.is_some_and(Value::is_object) {
            fail!("\"projects\" deve essere un oggetto");
        }
        let tr = get(projects, "traits");
        if present(tr) {
            let ok = tr
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty() && a.iter().all(|x| id_ok(&js::string_of(x))));
            if !ok {
                fail!(
                    "\"projects.traits\" deve essere una lista di tratti (minuscole, numeri e -)"
                );
            }
        }
    }
    let Some(project_traits) = list_or_empty(f("projectTraits")) else {
        fail!("\"projectTraits\" deve essere una lista");
    };
    let mut traits_out = Vec::new();
    for tr in &project_traits {
        if !js::truthy(Some(tr)) || !id_ok(&re_text(tr.get("id"))) {
            fail!("tratto senza \"id\" valido (minuscole, numeri e -)");
        }
        let id = s(tr.get("id"));
        if !is_localized_text(tr.get("label")) {
            fail!("tratto \"{id}\": \"label\" obbligatoria (testo o mappa per lingua)");
        }
        let files = list_or_empty(tr.get("files"));
        if !files
            .as_ref()
            .is_some_and(|l| l.iter().all(|x| is_file(Some(x))))
        {
            fail!("tratto \"{id}\": \"files\" deve essere una lista di file del progetto");
        }
        let deps_tr = list_or_empty(tr.get("dependencies"));
        if !deps_tr
            .as_ref()
            .is_some_and(|l| l.iter().all(|x| x.as_str().is_some_and(npm_pkg_ok)))
        {
            fail!("tratto \"{id}\": \"dependencies\" deve essere una lista di pacchetti npm");
        }
        let detect = tr.get("detect");
        if detect.is_some() && !is_bool(detect) {
            fail!("tratto \"{id}\": \"detect\" deve essere true o false");
        }
        let detect = detect == Some(&Value::Bool(true));
        if detect && !js::truthy(backend) {
            fail!("tratto \"{id}\": \"detect\" richiede un backend (detectTrait)");
        }
        let (files, deps_tr) = (files.unwrap_or_default(), deps_tr.unwrap_or_default());
        if files.is_empty() && deps_tr.is_empty() && !detect {
            fail!("tratto \"{id}\": serve almeno un file, una dipendenza o \"detect\"");
        }
        traits_out.push(json!({ "id": id, "label": tr["label"], "files": files, "dependencies": deps_tr, "detect": detect }));
    }

    let Some(widgets) = list_or_empty(f("widgets")) else {
        fail!("\"widgets\" deve essere una lista");
    };
    let mut ids = HashSet::new();
    let mut widgets_out = Vec::new();
    for w in &widgets {
        if !js::truthy(Some(w)) || !code_ok(&re_text(w.get("id"))) {
            fail!("widget senza \"id\" valido (minuscole, numeri e -)");
        }
        let id = s(w.get("id"));
        if !ids.insert(id.clone()) {
            fail!("widget \"{id}\" duplicato");
        }
        if !is_localized_text(w.get("title")) {
            fail!("widget \"{id}\": \"title\" obbligatorio (testo o mappa per lingua)");
        }
        if present(w.get("description")) && !is_localized_text(w.get("description")) {
            fail!("widget \"{id}\": \"description\" deve essere un testo o una mappa per lingua");
        }
        let scope = w.get("scope").filter(|v| !v.is_null());
        if scope.is_some_and(|v| v.as_str() != Some("project")) {
            fail!("widget \"{id}\": \"scope\" può essere solo \"project\"");
        }
        let size = w.get("size");
        if present(size)
            && !size
                .and_then(Value::as_str)
                .is_some_and(|x| ["s", "m", "l"].contains(&x))
        {
            fail!("widget \"{id}\": \"size\" deve essere \"s\", \"m\" o \"l\"");
        }
        // un widget nativo (`ui`, docs/NATIVE-UI.md) o una pagina (`js`)
        if present(w.get("ui")) {
            if !is_file(w.get("ui")) {
                fail!("widget \"{id}\": \"ui\" deve essere un file nella cartella");
            }
        } else if !is_file(w.get("js")) {
            fail!("widget \"{id}\": \"js\" deve essere un file nella cartella");
        }
        let mut out = w.as_object().cloned().unwrap_or_default();
        out.insert("scope".into(), json!("project"));
        let size = if js::truthy(size) {
            size.cloned().unwrap()
        } else {
            json!("m")
        };
        out.insert("size".into(), size);
        widgets_out.push(Value::Object(out));
    }

    let Some(themes) = list_or_empty(f("themes")) else {
        fail!("\"themes\" deve essere una lista");
    };
    let mut ids = HashSet::new();
    let mut themes_out = Vec::new();
    for th in &themes {
        if !js::truthy(Some(th)) || !code_ok(&re_text(th.get("id"))) {
            fail!("tema senza \"id\" valido (minuscole, numeri e -)");
        }
        let id = s(th.get("id"));
        if !ids.insert(id.clone()) {
            fail!("tema \"{id}\" duplicato");
        }
        if !is_localized_text(th.get("name")) {
            fail!("tema \"{id}\": \"name\" obbligatorio (testo o mappa per lingua)");
        }
        if !th
            .get("scheme")
            .and_then(Value::as_str)
            .is_some_and(|x| x == "dark" || x == "light")
        {
            fail!("tema \"{id}\": \"scheme\" deve essere \"dark\" o \"light\"");
        }
        if !is_file(th.get("css")) || !s(th.get("css")).ends_with(".css") {
            fail!("tema \"{id}\": \"css\" deve essere un file .css nella cartella");
        }
        themes_out.push(
            json!({ "id": id, "name": th["name"], "scheme": th["scheme"], "css": th["css"] }),
        );
    }

    let Some(provides) = list_or_empty(f("provides")) else {
        fail!("\"provides\" deve essere una lista");
    };
    let mut provided = HashSet::new();
    let mut provides_out = Vec::new();
    for pr in &provides {
        if !js::truthy(Some(pr)) || !id_ok(&re_text(pr.get("capability"))) {
            fail!("\"provides\": \"capability\" non valida (minuscole, numeri e -)");
        }
        let cap = s(pr.get("capability"));
        if !code_ok(&re_text(pr.get("id"))) {
            fail!("\"provides\" {cap}: \"id\" non valido (minuscole, numeri e -)");
        }
        let id = s(pr.get("id"));
        if !provided.insert(format!("{cap}/{id}")) {
            fail!("\"provides\" {cap}/{id} duplicato");
        }
        if !is_localized_text(pr.get("title")) {
            fail!("\"provides\" {cap}/{id}: \"title\" obbligatorio (testo o mappa per lingua)");
        }
        if !pr
            .get("handler")
            .and_then(Value::as_str)
            .is_some_and(handler_ok)
        {
            fail!("\"provides\" {cap}/{id}: \"handler\" obbligatorio");
        }
        provides_out.push(
            json!({ "capability": cap, "id": id, "title": pr["title"], "handler": pr["handler"] }),
        );
    }
    if !provides.is_empty() && !js::truthy(backend) {
        fail!("\"provides\" richiede un backend (instance.providers)");
    }

    let Some(points) = list_or_empty(f("addonPoints")) else {
        fail!("\"addonPoints\" deve essere una lista");
    };
    let mut ids = HashSet::new();
    let mut points_out = Vec::new();
    for pt in &points {
        if !js::truthy(Some(pt)) || !id_ok(&re_text(pt.get("id"))) {
            fail!("\"addonPoints\": \"id\" non valido (minuscole, numeri e -)");
        }
        let id = s(pt.get("id"));
        if !ids.insert(id.clone()) {
            fail!("\"addonPoints\" \"{id}\" duplicato");
        }
        if present(pt.get("description")) && !is_localized_text(pt.get("description")) {
            fail!(
                "\"addonPoints\" \"{id}\": \"description\" deve essere un testo o una mappa per lingua"
            );
        }
        let desc = if js::truthy(pt.get("description")) {
            pt["description"].clone()
        } else {
            json!("")
        };
        points_out.push(json!({ "id": id, "description": desc }));
    }

    let mut addons: Vec<Value> = Vec::new();
    if present(f("addon")) {
        let a0 = f("addon").unwrap();
        let list = match a0 {
            Value::Array(l) => l.clone(),
            other => vec![other.clone()],
        };
        if list.is_empty() || list.len() > 8 {
            fail!("\"addon\" deve essere un oggetto o una lista di 1-8 oggetti");
        }
        for a in &list {
            if !a.is_object() {
                fail!("\"addon\" deve essere un oggetto (o una lista di oggetti)");
            }
            let host = re_text(a.get("host"));
            if !code_ok(&host) || a.get("host").and_then(Value::as_str) == Some(code.as_str()) {
                fail!("\"addon.host\" deve essere il codice di un'altra estensione");
            }
            let host = s(a.get("host"));
            if addons.iter().any(|x| x["host"] == host) {
                fail!("\"addon.host\" \"{host}\" ripetuto");
            }
            if !a
                .get("version")
                .and_then(Value::as_str)
                .is_some_and(semver::valid_range)
            {
                fail!(
                    "\"addon.version\" obbligatorio: le versioni dell'estensione host compatibili, es. \">=1.1\""
                );
            }
            for k in ["js", "css"] {
                if present(a.get(k)) && !is_file(a.get(k)) {
                    fail!("\"addon.{k}\" deve essere un file nella cartella");
                }
            }
            let pts = list_or_empty(a.get("points"));
            let Some(pts) = pts.filter(|l| l.iter().all(|x| id_ok(&js::string_of(x)))) else {
                fail!("\"addon.points\" deve essere una lista di punti dell'host");
            };
            if !pts.is_empty() && !js::truthy(a.get("js")) {
                fail!("\"addon.points\" richiede \"addon.js\" (il modulo che li usa)");
            }
            if present(a.get("optional")) && !is_bool(a.get("optional")) {
                fail!("\"addon.optional\" deve essere true o false");
            }
            let mut uniq: Vec<Value> = Vec::new();
            for p in pts {
                if !uniq.contains(&p) {
                    uniq.push(p);
                }
            }
            let optional = js::truthy(a.get("optional"));
            let or_null = |k: &str| {
                if js::truthy(a.get(k)) {
                    a[k].clone()
                } else {
                    Value::Null
                }
            };
            let entry = json!({ "host": host, "version": a["version"], "js": or_null("js"), "css": or_null("css"), "points": uniq, "optional": optional });
            if !optional {
                match deps
                    .iter()
                    .find(|d| d.get("code").and_then(Value::as_str) == Some(host.as_str()))
                {
                    Some(d) if d.get("required") != Some(&Value::Bool(true)) => {
                        fail!(
                            "\"addon.host\" \"{host}\" è anche tra le dipendenze facoltative: deve essere obbligatoria"
                        );
                    }
                    Some(_) => {}
                    None => deps.push(json!({ "code": host, "required": true })),
                }
            }
            addons.push(entry);
        }
    }
    let addon = addons.first().cloned().unwrap_or(Value::Null);

    let Some(exports) = list_or_empty(f("export")) else {
        fail!("\"export\" deve essere una lista");
    };
    let mut ids = HashSet::new();
    for x in &exports {
        if !js::truthy(Some(x)) || !code_ok(&re_text(x.get("id"))) {
            fail!("voce di \"export\" senza \"id\" valido (minuscole, numeri e -)");
        }
        let id = s(x.get("id"));
        if !ids.insert(id.clone()) {
            fail!("export \"{id}\" duplicato");
        }
        if !is_localized_text(x.get("label")) {
            fail!("export \"{id}\": \"label\" obbligatoria (testo o mappa per lingua)");
        }
        if present(x.get("description")) && !is_localized_text(x.get("description")) {
            fail!("export \"{id}\": \"description\" deve essere un testo o una mappa per lingua");
        }
        let Some(secs) = x
            .get("sections")
            .and_then(Value::as_array)
            .filter(|l| !l.is_empty())
        else {
            fail!("export \"{id}\": \"sections\" deve essere una lista non vuota");
        };
        let foreign: Vec<String> = secs
            .iter()
            .filter(|k| !config.contains(k) && k.as_str() != Some("vault"))
            .map(js::string_of)
            .collect();
        if !foreign.is_empty() {
            fail!(
                "export \"{id}\": sezioni non dichiarate in \"config\": {}",
                foreign.join(", ")
            );
        }
    }

    let mcp = match f("mcp") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(v) => v.clone(),
    };
    if !mcp.is_object() {
        fail!("\"mcp\" deve essere un oggetto");
    }
    let Some(tools) = list_or_empty(mcp.get("tools")) else {
        fail!("\"mcp.tools\" deve essere una lista");
    };
    let mut names = HashSet::new();
    for tool in &tools {
        if !mcp_name_ok(&re_text(tool.get("name"))) {
            fail!("strumento MCP senza \"name\" valido (minuscole, numeri e _)");
        }
        let name = s(tool.get("name"));
        if !names.insert(name.clone()) {
            fail!("strumento MCP \"{name}\" duplicato");
        }
        if !tool
            .get("description")
            .and_then(Value::as_str)
            .is_some_and(|d| !js::trim(d).is_empty())
        {
            fail!("strumento MCP \"{name}\": \"description\" obbligatoria");
        }
        if !tool
            .get("handler")
            .and_then(Value::as_str)
            .is_some_and(|h| !h.is_empty())
        {
            fail!("strumento MCP \"{name}\": \"handler\" obbligatorio");
        }
        let schema = tool.get("inputSchema").filter(|v| !v.is_null());
        if schema.is_some_and(|sc| {
            !js::truthy(Some(sc)) || sc.get("type").and_then(Value::as_str) != Some("object")
        }) {
            fail!(
                "strumento MCP \"{name}\": \"inputSchema\" deve essere uno schema JSON di tipo object"
            );
        }
        let ro = tool.get("readOnly").filter(|v| !v.is_null());
        if ro.is_some_and(|v| !v.is_boolean()) {
            fail!("strumento MCP \"{name}\": \"readOnly\" deve essere true o false");
        }
    }
    if !tools.is_empty() && !js::truthy(backend) {
        fail!("\"mcp.tools\" richiede un backend");
    }

    // { order: 100, dependencies: deps, config, ...m, kelbo, devdock, export, mcp, … }
    let mut out = Map::new();
    out.insert("order".into(), json!(100));
    out.insert("dependencies".into(), Value::Array(deps));
    out.insert("config".into(), Value::Array(config));
    for (k, v) in mo {
        out.insert(k.clone(), v.clone());
    }
    out.insert("kelbo".into(), json!(range_s));
    out.insert("devdock".into(), json!(range_s));
    out.insert("export".into(), Value::Array(exports));
    out.insert("mcp".into(), json!({ "tools": tools }));
    let ptraits = get(projects, "traits")
        .filter(|v| js::truthy(Some(v)))
        .cloned()
        .unwrap_or(Value::Null);
    out.insert("projects".into(), json!({ "traits": ptraits }));
    out.insert("projectTraits".into(), Value::Array(traits_out));
    out.insert("widgets".into(), Value::Array(widgets_out));
    out.insert("themes".into(), Value::Array(themes_out));
    out.insert("provides".into(), Value::Array(provides_out));
    out.insert("addonPoints".into(), Value::Array(points_out));
    out.insert("addon".into(), addon);
    out.insert("addons".into(), Value::Array(addons));
    Ok(Value::Object(out))
}

/// Tipi di un'estensione ricavati dal manifest (`extensionKinds` di Kelbo 2)
pub fn kinds(m: &Value) -> Vec<&'static str> {
    // una sezione web (`js`) o nativa (`ui`, descritta per la shell)
    let fe_js = js::truthy(m.pointer("/frontend/js")) || js::truthy(m.pointer("/frontend/ui"));
    let panel_false = m.pointer("/frontend/panel") == Some(&Value::Bool(false));
    let nonempty = |k: &str| {
        m.get(k)
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    };
    let mut out = Vec::new();
    if fe_js && !panel_false {
        out.push("component");
    }
    if nonempty("provides") {
        out.push("provider");
    }
    if nonempty("themes") {
        out.push("theme");
    }
    if nonempty("addons") || js::truthy(m.pointer("/addon/host")) || (fe_js && panel_false) {
        out.push("addon");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voci_dei_blocchi_web() {
        assert!(is_web_entry(&json!("page.html")));
        assert!(is_web_entry(&json!("vendor/xterm/")));
        for bad in [
            json!("../x/"),
            json!("/abs/"),
            json!("a//b"),
            json!("/"),
            json!(3),
        ] {
            assert!(!is_web_entry(&bad), "{bad}");
        }
    }

    fn base() -> Value {
        json!({ "code": "sample", "name": "Sample", "color": "#112233", "version": "1.0.0", "kelbo": "^2.0" })
    }

    #[test]
    fn normalizes_like_kelbo2() {
        let mut m = base();
        m["addon"] =
            json!({ "host": "editor", "version": ">=1", "js": "a.js", "points": ["dock", "dock"] });
        m["widgets"] = json!([{ "id": "w", "title": "W", "js": "w.js" }]);
        let out = validate(&m, "sample").unwrap();
        let keys: Vec<&str> = out
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            &keys[..8],
            [
                "order",
                "dependencies",
                "config",
                "code",
                "name",
                "color",
                "version",
                "kelbo"
            ]
        );
        assert_eq!(
            out["dependencies"],
            json!([{ "code": "editor", "required": true }])
        );
        assert_eq!(out["addon"]["points"], json!(["dock"]));
        assert_eq!(out["widgets"][0]["size"], "m");
        assert_eq!(out["projects"], json!({ "traits": null }));
        assert_eq!(kinds(&out), ["addon"]);
    }

    #[test]
    fn errors() {
        let mut m = base();
        m["code"] = json!("other");
        assert_eq!(
            validate(&m, "sample").unwrap_err(),
            "sample/setting.json: \"code\" (other) deve coincidere con il nome della cartella"
        );
        let mut m = base();
        m["frontend"] = json!({ "js": "../x.js" });
        m["position"] = json!("tab");
        assert!(validate(&m, "sample").unwrap_err().contains("frontend.js"));
        let mut m = base();
        m["kelbo"] = json!("boh");
        assert!(
            validate(&m, "sample")
                .unwrap_err()
                .contains("\"kelbo\" obbligatorio")
        );
        assert!(npm_pkg_ok("@angular/core") && !npm_pkg_ok("@x") && !npm_pkg_ok("A"));
    }
}
