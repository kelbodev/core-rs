// La sezione Porte descritta (tests/ports.ui.json) contro il manifest e il catalogo di ports:
// si legge, e gli errori tipici vengono trovati con il punto in cui sono.
use kelbo_ui_model::{Context, Node, load};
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
    let Node::Column { children, .. } = &ui.root else {
        panic!("colonna")
    };
    assert_eq!(children.len(), 2);
    assert!(matches!(children[1], Node::Table { .. }));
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
            "root.children[1].columns[6].cell",
            "POST /kill is not a route"
        ),
        "{got:#?}"
    );
    assert!(
        has("root.children[0].children[1]", "\"other\" is not in state"),
        "{got:#?}"
    );
    assert!(
        has(
            "root.children[1].columns[2]",
            "\"col.nope\" is not in the catalog"
        ),
        "{got:#?}"
    );
    assert!(
        has("root.children[1].columns[3].cell", "bad path $state.user"),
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
            .contains("not declared in frontend.web")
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
    assert_eq!(e.len(), 2, "{e:?}");
}
