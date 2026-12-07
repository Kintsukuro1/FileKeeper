use std::fs;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;

use filekeeper::api::build_app;
use filekeeper::config::Settings;

fn settings(dir: &Path) -> Settings {
    let downloads = dir.join("Descargas");
    fs::create_dir_all(&downloads).unwrap();
    Settings {
        data_dir: dir.to_path_buf(),
        db_path: dir.join("fk.db"),
        downloads_root: downloads,
        destination_root: None,
        review_root: None,
        rules_path: dir.join("rules.yaml"),
    }
}

fn token(settings: &Settings) -> String {
    fs::read_to_string(settings.data_dir.join("token"))
        .unwrap()
        .trim()
        .to_string()
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
    host: &str,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", host);
    if let Some(token) = token {
        builder = builder.header("x-filekeeper-token", token);
    }
    let body = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };

    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

async fn text(app: &Router, uri: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .uri(uri)
        .header("host", "127.0.0.1")
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn la_ui_sirve_el_token_y_los_assets() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let expected_token = token(&settings);

    let (status, html) = text(&app, "/").await;

    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<title>FileKeeper"));
    assert!(html.contains("name=\"filekeeper-token\""));
    assert!(html.contains(&expected_token));
    assert!(!html.contains("__TOKEN__"));

    let (js_status, js) = text(&app, "/static/app.js").await;
    assert_eq!(js_status, StatusCode::OK);
    assert!(js.contains("X-FileKeeper-Token"));

    let (css_status, css) = text(&app, "/static/style.css").await;
    assert_eq!(css_status, StatusCode::OK);
    assert!(css.contains("color-scheme: light dark"));
}

#[tokio::test]
async fn health_responde() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (status, body) = send(&app, "GET", "/health", None, None, "127.0.0.1").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
}

#[tokio::test]
async fn settings_expone_las_raices() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();

    let (status, body) = send(&app, "GET", "/api/settings", None, None, "127.0.0.1").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["downloads_root"],
        settings.downloads_root.to_string_lossy().as_ref()
    );
}

#[tokio::test]
async fn rechaza_un_host_desconocido() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (status, _) = send(&app, "GET", "/api/operations", None, None, "evil.example").await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn acepta_localhost_y_puerto() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (localhost, _) = send(&app, "GET", "/api/operations", None, None, "localhost:8765").await;
    let (loopback, _) = send(&app, "GET", "/api/operations", None, None, "127.0.0.1:8765").await;

    assert_eq!(localhost, StatusCode::OK);
    assert_eq!(loopback, StatusCode::OK);
}

#[tokio::test]
async fn plan_sin_token_da_401() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/plan",
        None,
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["detail"], "token inválido");
}

#[tokio::test]
async fn plan_con_token_no_mueve_nada() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let pdf = settings.downloads_root.join("factura.pdf");
    fs::write(&pdf, "pdf").unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert!(
        body["items"][0]["source"]
            .as_str()
            .unwrap()
            .ends_with("factura.pdf")
    );
    assert!(pdf.exists());
    assert!(!settings.downloads_root.join("Clasificado").exists());
}

#[tokio::test]
async fn apply_sin_confirmar_no_mueve() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let pdf = settings.downloads_root.join("factura.pdf");
    fs::write(&pdf, "pdf").unwrap();

    let (status, _) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(pdf.exists());
}

#[tokio::test]
async fn apply_y_undo() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let pdf = settings.downloads_root.join("factura.pdf");
    fs::write(&pdf, "pdf").unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({ "confirm": true })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["applied"], 1);
    let operation_id = body["operation_id"].as_i64().unwrap();

    let (_, detail) = send(
        &app,
        "GET",
        &format!("/api/operations/{operation_id}"),
        None,
        None,
        "127.0.0.1",
    )
    .await;
    let destination = PathBuf::from(detail["items"][0]["destination"].as_str().unwrap());
    assert!(destination.exists());
    assert!(!pdf.exists());

    let (undo_status, undo_body) = send(
        &app,
        "POST",
        &format!("/api/operations/{operation_id}/undo"),
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(undo_status, StatusCode::OK);
    assert_eq!(undo_body["undone"], 1);
    assert!(pdf.exists());
    assert!(!destination.exists());
}

#[tokio::test]
async fn plan_de_ruta_inexistente_da_404() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let missing = settings.downloads_root.join("nope.txt");

    let (status, _) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token),
        Some(json!({ "path": missing.to_string_lossy() })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn plan_fuera_de_raiz_devuelve_problema() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let outside = settings.data_dir.join("afuera.txt");
    fs::write(&outside, "x").unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token),
        Some(json!({ "path": outside.to_string_lossy() })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["problems"][0]["code"], "fuera_de_raiz");
    assert!(outside.exists());
}

#[tokio::test]
async fn apply_con_problemas_da_400() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let outside = settings.data_dir.join("afuera.txt");
    fs::write(&outside, "x").unwrap();

    let (status, _) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({ "path": outside.to_string_lossy(), "confirm": true })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(outside.exists());
}

#[tokio::test]
async fn review_lista_la_cola() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let review = settings.downloads_root.join("Revisar").join("Duplicados");
    fs::create_dir_all(&review).unwrap();
    fs::write(review.join("copia.txt"), "x").unwrap();
    let app = build_app(settings).unwrap();

    let (status, body) = send(&app, "GET", "/api/review", None, None, "127.0.0.1").await;

    assert_eq!(status, StatusCode::OK);
    let files = body["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["folder"], "Duplicados");
    assert!(files[0]["path"].as_str().unwrap().ends_with("copia.txt"));
}

#[tokio::test]
async fn undo_inexistente_da_404() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);

    let (status, _) = send(
        &app,
        "POST",
        "/api/operations/99/undo",
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn plans_concurrentes_no_se_pisan() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    fs::write(settings.downloads_root.join("a.pdf"), "a").unwrap();
    fs::write(settings.downloads_root.join("b.pdf"), "b").unwrap();

    let first = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    );
    let second = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    );
    let ((first_status, first_body), (second_status, second_body)) = tokio::join!(first, second);

    assert_eq!(first_status, StatusCode::OK);
    assert_eq!(second_status, StatusCode::OK);
    assert_eq!(first_body["items"].as_array().unwrap().len(), 2);
    assert_eq!(second_body["items"].as_array().unwrap().len(), 2);
}
