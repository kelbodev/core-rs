// Sicurezza e frontend: stesse risposte di lib/security.js di Kelbo 2
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use kelbo::app::{AppState, router};
use std::path::PathBuf;
use tower::ServiceExt;

const PORT: u16 = 3555;

fn public() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("public")
}

async fn send(req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, String) {
    let res = router(AppState::new(PORT, &public()))
        .oneshot(req)
        .await
        .unwrap();
    let status = res.status();
    let headers = res.headers().clone();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

fn req(method: &str, uri: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap()
}

#[tokio::test]
async fn frontend_con_gli_header_di_sicurezza() {
    let (status, h, body) = send(req("GET", "/").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("<html"), "index.html");
    assert_eq!(h[header::CONTENT_SECURITY_POLICY], kelbo::security::CSP);
    assert_eq!(h[header::X_FRAME_OPTIONS], "DENY");
    assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(h[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(h["cross-origin-opener-policy"], "same-origin");
    let (status, h, _) = send(req("GET", "/core/shell.js").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        h[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .contains("javascript")
    );
    let (status, _, _) = send(
        req("GET", "/core/../../Cargo.toml")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn host_non_locale_rifiutato() {
    for host in ["evil.example:3555", "127.0.0.1:9999", "localhost", ""] {
        let r = Request::builder()
            .uri("/")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        let (status, h, body) = send(r).await;
        assert_eq!(status, StatusCode::MISDIRECTED_REQUEST, "{host}");
        assert_eq!(
            json(&body),
            serde_json::json!({ "error": "Host non consentito", "code": "core.host_not_allowed" })
        );
        assert_eq!(h[header::X_FRAME_OPTIONS], "DENY");
    }
    let r = Request::builder()
        .uri("/")
        .header(header::HOST, format!("LOCALHOST:{PORT}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(r).await.0, StatusCode::OK);
}

#[tokio::test]
async fn origine_e_referer() {
    let (status, _, body) = send(
        req("GET", "/")
            .header(header::ORIGIN, "http://evil.example")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(json(&body)["code"], "core.origin_not_allowed");
    let ok = format!("http://localhost:{PORT}");
    assert_eq!(
        send(
            req("GET", "/")
                .header(header::ORIGIN, &ok)
                .body(Body::empty())
                .unwrap()
        )
        .await
        .0,
        StatusCode::OK
    );
    // scrittura senza Origin: conta il Referer, se c'è
    let post = |referer: Option<&str>| {
        let mut b = req("DELETE", "/api/core/x");
        if let Some(r) = referer {
            b = b.header(header::REFERER, r);
        }
        b.body(Body::empty()).unwrap()
    };
    assert_eq!(
        send(post(Some("http://evil.example/pagina"))).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(post(Some("non un url"))).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(post(Some(&format!("http://127.0.0.1:{PORT}/#git"))))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(send(post(None)).await.0, StatusCode::NOT_FOUND); // curl e script locali
}

#[tokio::test]
async fn scritture_su_api_solo_json() {
    let r = req("POST", "/api/core/x")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("a=1"))
        .unwrap();
    let (status, _, body) = send(r).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(
        json(&body),
        serde_json::json!({ "error": "Content-Type deve essere application/json", "code": "core.json_required" })
    );
    // JSON senza corpo: come Express, non è JSON
    let r = req("PUT", "/api/core/x")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(r).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let r = req("POST", "/api/core/x")
        .header(header::CONTENT_TYPE, "Application/JSON; charset=utf-8")
        .header(header::CONTENT_LENGTH, "2")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(send(r).await.0, StatusCode::NOT_FOUND); // passa la sicurezza, la rotta non c'è ancora
    // fuori da /api e le DELETE non chiedono JSON
    let r = req("POST", "/index.html")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from("x"))
        .unwrap();
    assert_ne!(send(r).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn lingue_come_kelbo2() {
    let (status, _, body) = send(
        req("GET", "/api/core/i18n/languages")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // stesso risultato di languages() di Kelbo 2 sugli stessi cataloghi (senza estensioni)
    assert_eq!(
        json(&body),
        serde_json::json!({ "source": "it", "languages": [
            { "tag": "en", "name": "English", "nativeName": "English", "dir": "ltr", "core": true, "completeness": 100 },
            { "tag": "it", "name": "Italian", "nativeName": "Italiano", "dir": "ltr", "core": true, "completeness": 100 },
        ] })
    );
}
