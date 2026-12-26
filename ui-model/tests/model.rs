// La sezione Porte descritta (tests/ports.ui.json) contro il manifest e il catalogo di ports:
// si legge, e gli errori tipici vengono trovati con il punto in cui sono.
use kelbo_ui_model::{Context, load};
use serde_json::json;

fn ctx() -> Context {
    let manifest = json!({
        "backend": { "routes": [
            { "method": "GET", "path": "/list", "handler": "list" },
            { "method": "POST", "path": "/stop", "handler": "stop" }
        ] }
    });
    let mut catalog = serde_json::Map::new();
    for k in [
        "search",
        "onlyMine",
        "count",
        "refresh",
        "none",
        "col.port",
        "col.process",
        "col.pid",
        "col.user",
        "col.startedBy",
        "col.command",
        "noMatch",
        "stop",
        "confirm.title",
        "confirm.text",
        "confirm.via",
        "confirm.forceHint",
        "confirm.forceHintWin",
        "forceStop",
    ] {
        catalog.insert(k.into(), json!(k));
    }
    Context::from_manifest(&manifest, &serde_json::Value::Object(catalog))
}

const PORTS: &str = include_str!("ports.ui.json");

#[test]
fn la_sezione_porte_si_legge() {
    let ui = load(PORTS, &ctx()).unwrap_or_else(|p| panic!("{p:#?}"));
    assert_eq!(ui.root.kind, "column");
    assert_eq!(ui.root.children.len(), 2);
    assert_eq!(ui.root.children[1].kind, "table");
}

#[test]
fn errori_con_il_punto() {
    let broken = PORTS
        .replace("\"/stop\"", "\"/kill\"")
        .replace("\"bind\": \"mine\"", "\"bind\": \"other\"")
        .replace("\"col.pid\"", "\"col.nope\"")
        .replace("\"$row.user\"", "\"$state.user\"");
    let problems = load(&broken, &ctx()).unwrap_err();
    let got: Vec<(String, String)> = problems.into_iter().map(|p| (p.at, p.what)).collect();
    let has = |at: &str, what: &str| got.iter().any(|(a, w)| a == at && w.contains(what));
    assert!(
        has(
            "root.children[1].columns[6].cell.action",
            "POST /kill is not a route"
        ),
        "{got:#?}"
    );
    assert!(
        has(
            "root.children[0].children[1].bind",
            "\"other\" is not in state"
        ),
        "{got:#?}"
    );
    assert!(
        has(
            "root.children[1].columns[2].header",
            "\"col.nope\" is not in the catalog"
        ),
        "{got:#?}"
    );
    assert!(
        has(
            "root.children[1].columns[3].cell.value",
            "\"user\" is not in state"
        ),
        "{got:#?}"
    );
    assert_eq!(got.len(), 4, "{got:#?}");
}

#[test]
fn componenti_e_campi_sconosciuti() {
    let e = load(
        &PORTS.replace("\"type\": \"toolbar\"", "\"type\": \"ribbon\""),
        &ctx(),
    )
    .unwrap_err();
    assert!(e[0].what.contains("ribbon"), "{e:?}");
    let e = load(
        &PORTS.replace(
            "\"style\": \"mono\"",
            "\"style\": \"mono\", \"onclick\": \"x()\"",
        ),
        &ctx(),
    )
    .unwrap_err();
    assert!(e[0].what.contains("onclick"), "{e:?}");
}

#[test]
fn blocchi_web_dichiarati() {
    let ui = r#"{ "version": 1, "root": { "type": "split", "direction": "vertical", "id": "main", "children": [
        { "type": "toolbar", "children": [] },
        { "type": "web", "id": "term", "src": "terminal.html" } ] } }"#;
    let mut c = ctx();
    assert!(
        load(ui, &c).unwrap_err()[0]
            .what
            .contains("declared in frontend.web")
    );
    c.web_files.insert("terminal.html".into());
    load(ui, &c).unwrap();
}

#[test]
fn operatori_dei_valori() {
    let e = load(
        &PORTS.replace("{ \"$not\": { \"$eq\"", "{ \"$nope\": { \"$eq\""),
        &ctx(),
    )
    .unwrap_err();
    assert!(e[0].what.contains("operator"), "{e:?}");
    let e = load(
        &PORTS.replace(
            "[\"$data.list.platform\", \"win32\"] } }",
            "[\"$data.list.platform\"] } }",
        ),
        &ctx(),
    )
    .unwrap_err();
    assert!(e[0].what.contains("operator"), "{e:?}");
}

#[test]
fn risposta_con_ui() {
    use kelbo_ui_model::Reply;
    let ui = load(PORTS, &ctx()).unwrap();
    let ok = json!({
        "reload": ["list"],
        "confirm": { "title": { "key": "confirm.title", "params": { "port": "8080" } }, "ok": "forceStop", "variant": "danger" },
        "then": { "method": "POST", "path": "/stop", "body": { "port": 8080, "pid": 1, "force": true } }
    });
    assert!(Reply::read(&ok, &ui, &ctx()).is_ok());
    let mut bad = ok.clone();
    bad["then"]["path"] = json!("/kill");
    let e = Reply::read(&bad, &ui, &ctx()).unwrap_err();
    assert!(e[0].what.contains("POST /kill is not a route"), "{e:?}");
    let e = Reply::read(&json!({ "then": ok["then"] }), &ui, &ctx()).unwrap_err();
    assert!(e[0].what.contains("go together"), "{e:?}");
    let e = Reply::read(
        &json!({ "toast": { "text": "nope" }, "reload": ["x"] }),
        &ui,
        &ctx(),
    )
    .unwrap_err();
    assert_eq!(e.len(), 1, "{e:?}");
    // sorgenti e stato che questa interfaccia non ha (il backend serve anche un widget): ignorati
    let r = Reply::read(
        &json!({ "reload": ["x", "list"], "set": { "nope": 1 } }),
        &ui,
        &ctx(),
    )
    .unwrap();
    assert_eq!(r.reload, Some(vec!["list".to_string()]));
    assert!(r.set.is_empty());
}

#[test]
fn liste_annidate_dialoghi_e_parametri() {
    let ui = json!({
        "version": 1,
        "state": { "sel": "", "name": "" },
        "data": { "list": { "get": "/list" }, "one": { "get": "/item/:id", "params": { "id": "$state.sel" }, "when": "$state.sel" } },
        "sidebar": { "type": "each", "items": "$data.list.items", "as": "it", "children": [
            { "type": "item", "title": "$it.name", "active": { "$eq": ["$it.id", "$state.sel"] }, "action": { "set": { "sel": "$it.id" } } }
        ] },
        "root": { "type": "table", "rows": "$data.one.rows", "columns": [
            { "header": "col.port", "cell": { "type": "value", "value": "$row.a" } },
            { "each": "$data.one.files", "as": "f", "header": "$f.name", "cell": { "type": "button", "label": "stop", "action": { "open": "edit", "set": { "name": "$f.name" } } } }
        ] },
        "dialogs": { "edit": { "title": "stop", "body": { "type": "input", "bind": "name" }, "buttons": [
            { "label": "stop", "variant": "primary", "action": { "call": { "method": "POST", "path": "/stop", "body": { "n": "$state.name" } } } }
        ] } }
    });
    let mut c = ctx();
    c.routes.insert(("GET".into(), "/item/:id".into()));
    kelbo_ui_model::from_value(&ui, &c).unwrap_or_else(|p| panic!("{p:#?}"));
    // $it fuori dalla sua lista, parametro mancante, dialogo che non c'è
    let mut bad = ui.clone();
    bad["root"]["columns"][0]["cell"]["value"] = json!("$it.a");
    bad["data"]["one"]["params"] = json!({});
    bad["dialogs"]["edit"]["buttons"][0]["action"] = json!({ "open": "nope" });
    let e = kelbo_ui_model::from_value(&bad, &c).unwrap_err();
    let all: Vec<String> = e.iter().map(|p| format!("{}: {}", p.at, p.what)).collect();
    assert!(
        all.iter().any(|w| w.contains("$it is not defined here")),
        "{all:#?}"
    );
    assert!(
        all.iter().any(|w| w.contains("missing params.id")),
        "{all:#?}"
    );
    assert!(
        all.iter().any(|w| w.contains("\"nope\" is not a dialog")),
        "{all:#?}"
    );
    assert_eq!(all.len(), 3, "{all:#?}");
}

#[test]
fn campi_dai_dati_e_testo_di_un_errore() {
    let manifest = json!({ "backend": { "routes": [
        { "method": "GET", "path": "/fields", "handler": "fields" }
    ] } });
    let mut catalog = serde_json::Map::new();
    catalog.insert("none".into(), json!("—"));
    let ctx = Context::from_manifest(&manifest, &serde_json::Value::Object(catalog));
    let ui = |root: serde_json::Value| {
        json!({ "version": 1, "state": { "values": {} }, "data": { "f": { "get": "/fields" } }, "root": root })
            .to_string()
    };
    let ok = ui(json!({ "type": "column", "children": [
        { "type": "fields", "items": "$data.f.fields", "bind": "values" },
        { "type": "text", "text": { "error": "$data.f.error" } }
    ] }));
    load(&ok, &ctx).unwrap_or_else(|p| panic!("{p:#?}"));
    // il valore va in un oggetto dello stato dichiarato, e l'errore è un percorso
    let bad = ui(json!({ "type": "column", "children": [
        { "type": "fields", "items": "$data.f.fields", "bind": "nope" },
        { "type": "text", "text": { "error": "literal" } }
    ] }));
    let problems = format!("{:?}", load(&bad, &ctx).unwrap_err());
    assert!(problems.contains("nope"), "{problems}");
    assert!(problems.contains("text"), "{problems}");
}

#[test]
fn testo_con_se_e_sezione_di_un_altra_estensione() {
    let mut catalog = serde_json::Map::new();
    catalog.insert("yes".into(), json!("sì"));
    let ctx = Context::from_manifest(&json!({}), &serde_json::Value::Object(catalog));
    let ui = |node: serde_json::Value| {
        json!({ "version": 1, "state": { "on": false }, "root": node }).to_string()
    };
    let ok = ui(json!({ "type": "column", "children": [
        { "type": "text", "text": { "$if": ["$state.on", "yes", ""] } },
        { "type": "button", "label": "yes", "action": { "section": "tunnels", "open": "server", "set": { "sKey": "$state.on" } } }
    ] }));
    load(&ok, &ctx).unwrap_or_else(|p| panic!("{p:#?}"));
    // i due testi si controllano; i valori di set sono percorsi validi
    let bad = ui(json!({ "type": "column", "children": [
        { "type": "text", "text": { "$if": ["$state.on", "yes", "nope"] } },
        { "type": "button", "label": "yes", "action": { "section": "tunnels", "set": { "k": "$state.missing" } } }
    ] }));
    let problems = format!("{:?}", load(&bad, &ctx).unwrap_err());
    assert!(problems.contains("nope"), "{problems}");
    assert!(problems.contains("missing"), "{problems}");
}

#[test]
fn contagocce_in_una_chiave_dello_stato() {
    let mut catalog = serde_json::Map::new();
    catalog.insert("pick".into(), json!("prendi"));
    let ctx = Context::from_manifest(&json!({}), &serde_json::Value::Object(catalog));
    let ui = |action: serde_json::Value| {
        json!({ "version": 1, "state": { "color": "" }, "root": {
            "type": "button", "label": "pick", "action": action
        } })
        .to_string()
    };
    load(&ui(json!({ "eyedropper": "color" })), &ctx).unwrap_or_else(|p| panic!("{p:#?}"));
    let problems = format!(
        "{:?}",
        load(&ui(json!({ "eyedropper": "other" })), &ctx).unwrap_err()
    );
    assert!(
        problems.contains("\\\"other\\\" is not in state"),
        "{problems}"
    );
    assert!(load(&ui(json!({ "eyedropper": "" })), &ctx).is_err());
    assert!(load(&ui(json!({ "eyedropper": "color", "x": 1 })), &ctx).is_err());
}
