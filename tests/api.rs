use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use filekeeper::api::build_app;
use filekeeper::config::Settings;

mod common;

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
        recursive: false,
        stable_seconds: 3,
        duplicate_policy: Default::default(),
        suspicious_policy: Default::default(),
        unpack_archives: false,
        settings_path: dir.join("settings.json"),
    }
}

fn token(settings: &Settings) -> String {
    fs::read_to_string(settings.data_dir.join("token"))
        .unwrap()
        .trim()
        .to_string()
}

fn create_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let file = fs::File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    for (name, content) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
}

fn create_7z(path: &Path, entries: &[(&str, &[u8])]) {
    common::create_7z(path, entries);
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
async fn la_api_agrega_headers_de_seguridad() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    for uri in ["/", "/static/app.js", "/api/status"] {
        let request = Request::builder()
            .uri(uri)
            .header("host", "127.0.0.1")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let headers: &HeaderMap = response.headers();
        let csp = headers
            .get("content-security-policy")
            .unwrap()
            .to_str()
            .unwrap();
        assert!(csp.contains("default-src 'self'"), "{uri}");
        assert!(csp.contains("frame-ancestors 'none'"), "{uri}");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        assert_eq!(headers["x-frame-options"], "DENY");
        assert_eq!(headers["referrer-policy"], "no-referrer");
        assert_eq!(headers["cache-control"], "no-store");
    }

    let request = Request::builder()
        .method("POST")
        .uri("/api/organize/plan")
        .header("host", "127.0.0.1")
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(response.headers().contains_key("content-security-policy"));

    let request = Request::builder()
        .uri("/")
        .header("host", "evil.example")
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(response.headers().contains_key("content-security-policy"));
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
async fn token_incorrecto_da_401() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some("token-que-no-existe"),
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
    assert_eq!(body["applied"], 1, "{body}");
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
async fn apply_usa_el_plan_mostrado_y_no_toca_archivos_nuevos() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let first = settings.downloads_root.join("primero.pdf");
    let extra = settings.downloads_root.join("extra.pdf");
    fs::write(&first, "uno").unwrap();
    fs::write(&extra, "dos").unwrap();
    let destination = settings
        .downloads_root
        .join("Clasificado")
        .join("documentos")
        .join("primero.pdf");
    let hash = filekeeper::core::hashing::sha256_file(&first)
        .unwrap()
        .sha256;

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": first.to_string_lossy(),
                "destination": destination.to_string_lossy(),
                "sha256": hash,
                "size": 3
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["applied"], 1, "{body}");
    assert!(destination.exists());
    assert!(!first.exists());
    assert!(extra.exists());
}

#[tokio::test]
async fn apply_rechaza_archivo_que_cambio_de_tamano() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let source = settings.downloads_root.join("factura.pdf");
    fs::write(&source, "pdf").unwrap();
    let destination = settings
        .downloads_root
        .join("Clasificado")
        .join("documentos")
        .join("factura.pdf");

    let (status, _) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": source.to_string_lossy(),
                "destination": destination.to_string_lossy(),
                "size": 999
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::CONFLICT);
    assert!(source.exists());
    assert!(!destination.exists());
}

#[tokio::test]
async fn apply_rechaza_destino_fuera_de_las_raices() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let source = settings.downloads_root.join("factura.pdf");
    fs::write(&source, "pdf").unwrap();
    let outside = settings.data_dir.join("afuera.pdf");

    let (status, _) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": source.to_string_lossy(),
                "destination": outside.to_string_lossy()
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(source.exists());
    assert!(!outside.exists());
}

#[tokio::test]
async fn apply_unpack_archives_extrae_y_undo_limpia_la_salida() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = settings(dir.path());
    settings.unpack_archives = true;
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let archive = settings.downloads_root.join("paquete.zip");
    create_zip(&archive, &[("docs/hola.txt", b"hola")]);
    let size = fs::metadata(&archive).unwrap().len();
    let destination = settings
        .downloads_root
        .join("Clasificado")
        .join("comprimidos")
        .join("2026")
        .join("paquete.zip");
    let extracted = destination.with_file_name("paquete");

    let (plan_status, plan_body) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;
    assert_eq!(plan_status, StatusCode::OK);
    assert_eq!(plan_body["archives_to_unpack"], 1);
    assert_eq!(plan_body["unpack_archives"], true);

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": archive.to_string_lossy(),
                "destination": destination.to_string_lossy(),
                "size": size
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["applied"], 1, "{body}");
    assert!(destination.exists());
    assert_eq!(fs::read(extracted.join("docs/hola.txt")).unwrap(), b"hola");
    let operation_id = body["operation_id"].as_i64().unwrap();

    let (status, undo) = send(
        &app,
        "POST",
        &format!("/api/operations/{operation_id}/undo"),
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(undo["undone"], 1);
    assert!(archive.exists());
    assert!(!destination.exists());
    assert!(!extracted.exists());
}

#[tokio::test]
async fn apply_unpack_7z_extrae_y_undo_limpia_la_salida() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = settings(dir.path());
    settings.unpack_archives = true;
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let archive = settings.downloads_root.join("paquete.7z");
    create_7z(
        &archive,
        &[
            ("docs/hola.txt", b"hola 7z"),
            ("foto.jpg", b"jpeg"),
            ("programa.exe", b"exe"),
        ],
    );
    let size = fs::metadata(&archive).unwrap().len();
    let destination = settings
        .downloads_root
        .join("Clasificado")
        .join("comprimidos")
        .join("2026")
        .join("paquete.7z");
    let extracted = destination.with_file_name("paquete");

    let (plan_status, plan_body) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;
    assert_eq!(plan_status, StatusCode::OK);
    assert_eq!(plan_body["archives_to_unpack"], 1);

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": archive.to_string_lossy(),
                "destination": destination.to_string_lossy(),
                "size": size
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["applied"], 1, "{body}");
    assert!(destination.exists());
    assert_eq!(
        fs::read(extracted.join("docs/hola.txt")).unwrap(),
        b"hola 7z"
    );
    let operation_id = body["operation_id"].as_i64().unwrap();

    let (status, detail) = send(
        &app,
        "GET",
        &format!("/api/operations/{operation_id}"),
        Some(&token),
        None,
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["unpack"][0]["files"], 3);
    assert_eq!(detail["unpack"][0]["categories"]["documentos"], 1);
    assert_eq!(detail["unpack"][0]["categories"]["imagenes"], 1);
    assert_eq!(detail["unpack"][0]["categories"]["ejecutables"], 1);
    let entries = detail["unpack"][0]["entries"].as_array().unwrap();
    let executable = entries
        .iter()
        .find(|entry| entry["path"].as_str().unwrap().ends_with("programa.exe"))
        .unwrap();
    assert_eq!(executable["category"], "ejecutables");
    assert_eq!(executable["flags"][0], "ejecutable");

    let (status, undo) = send(
        &app,
        "POST",
        &format!("/api/operations/{operation_id}/undo"),
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(undo["undone"], 1);
    assert!(archive.exists());
    assert!(!destination.exists());
    assert!(!extracted.exists());

    let (status, detail) = send(
        &app,
        "GET",
        &format!("/api/operations/{operation_id}"),
        Some(&token),
        None,
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["unpack"][0]["files"], 3);
    assert_eq!(detail["unpack"][0]["categories"]["documentos"], 1);
}

#[tokio::test]
async fn apply_unpack_rar_extrae_y_undo_limpia_la_salida() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = settings(dir.path());
    settings.unpack_archives = true;
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let archive = settings.downloads_root.join("paquete.rar");
    common::create_rar5(&archive, "docs/hola.txt", b"hola rar");
    let size = fs::metadata(&archive).unwrap().len();
    let destination = settings
        .downloads_root
        .join("Clasificado")
        .join("comprimidos")
        .join("2026")
        .join("paquete.rar");
    let extracted = destination.with_file_name("paquete");

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": archive.to_string_lossy(),
                "destination": destination.to_string_lossy(),
                "size": size
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["applied"], 1, "{body}");
    assert!(destination.exists());
    assert_eq!(
        fs::read(extracted.join("docs/hola.txt")).unwrap(),
        b"hola rar"
    );
    let operation_id = body["operation_id"].as_i64().unwrap();

    let (status, detail) = send(
        &app,
        "GET",
        &format!("/api/operations/{operation_id}"),
        Some(&token),
        None,
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["unpack"][0]["files"], 1);
    assert_eq!(detail["unpack"][0]["categories"]["documentos"], 1);

    let (status, undo) = send(
        &app,
        "POST",
        &format!("/api/operations/{operation_id}/undo"),
        Some(&token),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(undo["undone"], 1);
    assert!(archive.exists());
    assert!(!destination.exists());
    assert!(!extracted.exists());
}

#[tokio::test]
async fn apply_unpack_rechaza_zip_slip_y_lo_manda_a_revisar() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = settings(dir.path());
    settings.unpack_archives = true;
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let archive = settings.downloads_root.join("malo.zip");
    create_zip(&archive, &[("../fuera.txt", b"malo")]);
    let size = fs::metadata(&archive).unwrap().len();
    let destination = settings
        .downloads_root
        .join("Clasificado")
        .join("comprimidos")
        .join("2026")
        .join("malo.zip");

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": archive.to_string_lossy(),
                "destination": destination.to_string_lossy(),
                "size": size
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["applied"], 1);
    assert_eq!(body["failed"], 0);
    assert!(!archive.exists());
    assert!(!destination.exists());
    assert!(!destination.with_file_name("fuera.txt").exists());
    assert!(!destination.with_file_name("malo").exists());
    let review = settings
        .downloads_root
        .join("Revisar")
        .join("Sospechosos")
        .join("malo.zip");
    assert!(review.exists());
    assert!(
        body["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("entrada insegura")
    );

    let operation_id = body["operation_id"].as_i64().unwrap();
    let (status, detail) = send(
        &app,
        "GET",
        &format!("/api/operations/{operation_id}"),
        Some(&token),
        None,
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(detail["unpack"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn apply_unpack_corrupto_lo_manda_a_errores() {
    let dir = tempfile::tempdir().unwrap();
    let mut settings = settings(dir.path());
    settings.unpack_archives = true;
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let archive = settings.downloads_root.join("malo.7z");
    fs::write(&archive, b"no es un 7z").unwrap();
    let size = fs::metadata(&archive).unwrap().len();
    let destination = settings
        .downloads_root
        .join("Clasificado")
        .join("comprimidos")
        .join("2026")
        .join("malo.7z");

    let (status, body) = send(
        &app,
        "POST",
        "/api/organize/apply",
        Some(&token),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": archive.to_string_lossy(),
                "destination": destination.to_string_lossy(),
                "size": size
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["applied"], 1);
    assert_eq!(body["failed"], 0);
    assert!(!archive.exists());
    assert!(!destination.exists());
    let review = settings
        .downloads_root
        .join("Revisar")
        .join("Errores")
        .join("malo.7z");
    assert!(review.exists());
    assert!(
        body["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("7z inválido")
    );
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
    assert_eq!(files[0]["kind"], "duplicado");
    assert!(files[0]["path"].as_str().unwrap().ends_with("copia.txt"));
}

#[tokio::test]
async fn review_marca_el_keeper_de_un_duplicado() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let review = settings.downloads_root.join("Revisar").join("Duplicados");
    let archive = settings
        .downloads_root
        .join("Clasificado")
        .join("documentos")
        .join("2026");
    fs::create_dir_all(&review).unwrap();
    fs::create_dir_all(&archive).unwrap();
    fs::write(review.join("copia.txt"), "mismo contenido").unwrap();
    fs::write(archive.join("original.txt"), "mismo contenido").unwrap();
    let app = build_app(settings).unwrap();

    let (status, body) = send(&app, "GET", "/api/review", None, None, "127.0.0.1").await;

    assert_eq!(status, StatusCode::OK);
    let files = body["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["kind"], "duplicado");
    assert!(
        files[0]["keeper"]
            .as_str()
            .unwrap()
            .ends_with("original.txt")
    );
}

#[tokio::test]
async fn job_planifica_y_expone_el_resultado() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    fs::write(settings.downloads_root.join("factura.pdf"), "pdf").unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/jobs/organize-plan",
        Some(&token(&settings)),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let job_id = body["job_id"].as_str().unwrap().to_string();

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let (status, job) = send(
            &app,
            "GET",
            &format!("/api/jobs/{job_id}"),
            None,
            None,
            "127.0.0.1",
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        if job["state"] == "done" {
            assert_eq!(job["result"]["items"].as_array().unwrap().len(), 1);
            break;
        }
        assert!(job["state"] != "failed", "{job}");
        assert!(
            tokio::time::Instant::now() < deadline,
            "el job no terminó: {job}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn job_cleanup_escanea_sin_modificar() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let scan_root = dir.path().join("Perfil");
    fs::create_dir_all(scan_root.join("node_modules")).unwrap();
    fs::write(scan_root.join("grande.bin"), vec![1_u8; 64]).unwrap();
    fs::write(
        scan_root.join("node_modules").join("dep.js"),
        vec![1_u8; 16],
    )
    .unwrap();
    let app = build_app(settings.clone()).unwrap();
    let before = fs::read(scan_root.join("grande.bin")).unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/jobs/cleanup-scan",
        Some(&token(&settings)),
        Some(json!({
            "root": scan_root.to_string_lossy(),
            "include_duplicates": false,
            "include_docker": true
        })),
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let job_id = body["job_id"].as_str().unwrap().to_string();

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(12);
    loop {
        let (_, job) = send(
            &app,
            "GET",
            &format!("/api/jobs/{job_id}"),
            None,
            None,
            "127.0.0.1",
        )
        .await;
        if job["state"] == "done" {
            assert_eq!(job["result"]["files"], 2);
            assert!(
                job["result"]["categories"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|category| category["name"] == "caches")
            );
            assert_eq!(job["result"]["docker"]["requested"], true);
            break;
        }
        assert!(job["state"] != "failed", "{job}");
        assert!(
            tokio::time::Instant::now() < deadline,
            "el escaneo no terminó: {job}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(fs::read(scan_root.join("grande.bin")).unwrap(), before);
}

#[tokio::test]
async fn cuarentena_mueve_y_undo_restaura() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let file = settings.downloads_root.join("temporal.bin");
    fs::write(&file, vec![1_u8; 16]).unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/cleanup/quarantine",
        Some(&token(&settings)),
        Some(json!({
            "confirm": true,
            "root": settings.downloads_root.to_string_lossy(),
            "items": [{
                "path": file.to_string_lossy(),
                "size": 16
            }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["applied"], 1, "{body}");
    let operation_id = body["operation_id"].as_i64().unwrap();
    let quarantine = PathBuf::from(body["quarantine"].as_str().unwrap());
    assert!(!file.exists());
    assert!(quarantine.exists());

    let (status, undo) = send(
        &app,
        "POST",
        &format!("/api/operations/{operation_id}/undo"),
        Some(&token(&settings)),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(undo["undone"], 1);
    assert!(file.exists());
}

#[tokio::test]
async fn cuarentena_no_borra_la_ultima_copia_de_un_duplicado() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let first = settings.downloads_root.join("a.txt");
    let second = settings.downloads_root.join("b.txt");
    fs::write(&first, "mismo").unwrap();
    fs::write(&second, "mismo").unwrap();

    let (status, _) = send(
        &app,
        "POST",
        "/api/cleanup/quarantine",
        Some(&token(&settings)),
        Some(json!({
            "confirm": true,
            "root": settings.downloads_root.to_string_lossy(),
            "items": [
                { "path": first.to_string_lossy(), "size": 5 },
                { "path": second.to_string_lossy(), "size": 5 }
            ]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(first.exists());
    assert!(second.exists());
}

#[tokio::test]
async fn cuarentena_rechaza_archivo_fuera_de_la_raiz() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let outside = dir.path().join("afuera.bin");
    fs::write(&outside, "x").unwrap();

    let (status, _) = send(
        &app,
        "POST",
        "/api/cleanup/quarantine",
        Some(&token(&settings)),
        Some(json!({
            "confirm": true,
            "root": settings.downloads_root.to_string_lossy(),
            "items": [{ "path": outside.to_string_lossy() }]
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(outside.exists());
}

#[tokio::test]
async fn watcher_pausa_y_reanuda() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/watcher/pause",
        Some(&token(&settings)),
        Some(json!({ "paused": true })),
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["paused"], true);
    assert!(settings.data_dir.join("watcher.pause").exists());
    let (_, status_body) = send(&app, "GET", "/api/status", None, None, "127.0.0.1").await;
    assert_eq!(status_body["watcher"]["paused"], true);

    let (status, _) = send(
        &app,
        "POST",
        "/api/watcher/pause",
        Some(&token(&settings)),
        Some(json!({ "paused": false })),
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!settings.data_dir.join("watcher.pause").exists());
}

#[tokio::test]
async fn watcher_pausa_requiere_token() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (status, _) = send(
        &app,
        "POST",
        "/api/watcher/pause",
        None,
        Some(json!({ "paused": true })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn job_apply_mueve_y_expone_resultado() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let source = settings.downloads_root.join("job.pdf");
    fs::write(&source, "pdf").unwrap();
    let destination = settings
        .downloads_root
        .join("Clasificado")
        .join("documentos")
        .join("job.pdf");

    let (status, body) = send(
        &app,
        "POST",
        "/api/jobs/organize-apply",
        Some(&token(&settings)),
        Some(json!({
            "confirm": true,
            "items": [{
                "source": source.to_string_lossy(),
                "destination": destination.to_string_lossy(),
                "size": 3
            }]
        })),
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let job_id = body["job_id"].as_str().unwrap().to_string();

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let (_, job) = send(
            &app,
            "GET",
            &format!("/api/jobs/{job_id}"),
            None,
            None,
            "127.0.0.1",
        )
        .await;
        if job["state"] == "done" {
            assert_eq!(job["result"]["applied"], 1);
            assert_eq!(job["result"]["cancelled"], false);
            break;
        }
        assert!(job["state"] != "failed", "{job}");
        assert!(
            tokio::time::Instant::now() < deadline,
            "el apply no terminó: {job}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(!source.exists());
    assert!(destination.exists());
}

#[tokio::test]
async fn job_inexistente_da_404() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (status, _) = send(&app, "GET", "/api/jobs/job-nope", None, None, "127.0.0.1").await;

    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn status_inicial_watcher_detenido() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (status, body) = send(&app, "GET", "/api/status", None, None, "127.0.0.1").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["watcher"]["running"], false);
    assert_eq!(body["watcher"]["lock_held"], false);
    assert!(body["watcher"]["last_tick"].is_null());
}

#[tokio::test]
async fn status_detecta_watcher_en_otro_proceso() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(settings.data_dir.join("watcher.lock"))
        .unwrap();
    assert!(fs4::fs_std::FileExt::try_lock_exclusive(&lock).unwrap());

    let (status, body) = send(&app, "GET", "/api/status", None, None, "127.0.0.1").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["watcher"]["running"], false);
    assert_eq!(body["watcher"]["lock_held"], true);
}

#[tokio::test]
async fn rules_put_valida_y_persiste_sin_perder_el_anterior() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let token = token(&settings);
    let yaml = "categories:\n  documentos: [\".pdf\"]\nexecutables: [\".exe\"]\nmacros: []\nsuspicious_flags: []\nignored_suffixes: [\".part\"]\n";

    let (status, body) = send(
        &app,
        "PUT",
        "/api/rules",
        Some(&token),
        Some(json!({ "yaml": yaml })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["current"]["categories"]["documentos"], json!([".pdf"]));
    assert!(body["yaml"].as_str().unwrap().contains(".pdf"));
    assert!(settings.rules_path.exists());

    let (status, _) = send(
        &app,
        "PUT",
        "/api/rules",
        Some(&token),
        Some(json!({ "yaml": yaml })),
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(settings.rules_path.with_extension("yaml.bak").exists());

    let before = fs::read_to_string(&settings.rules_path).unwrap();
    let (status, _) = send(
        &app,
        "PUT",
        "/api/rules",
        Some(&token),
        Some(json!({ "yaml": "categorias: [\"roto\"]\n" })),
        "127.0.0.1",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(fs::read_to_string(&settings.rules_path).unwrap(), before);
    assert!(settings.rules_path.with_extension("yaml.bak").exists());
}

#[tokio::test]
async fn rules_put_requiere_token() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();

    let (status, _) = send(
        &app,
        "PUT",
        "/api/rules",
        None,
        Some(json!({ "yaml": "categories: {}\n" })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rules_expone_actuales_y_ejemplo() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings).unwrap();

    let (status, body) = send(&app, "GET", "/api/rules", None, None, "127.0.0.1").await;

    assert_eq!(status, StatusCode::OK);
    assert!(body["example"].as_str().unwrap().contains("categories:"));
    assert!(
        body["current"]["categories"]["documentos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == ".pdf")
    );
}

#[tokio::test]
async fn reglas_invalidas_arrancan_con_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    fs::write(&settings.rules_path, "categorias: [\"typo\"]\n").unwrap();
    let app = build_app(settings.clone()).unwrap();
    fs::write(settings.downloads_root.join("a.pdf"), "x").unwrap();

    let (settings_status, body) = send(&app, "GET", "/api/settings", None, None, "127.0.0.1").await;
    let (plan_status, plan_body) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token(&settings)),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;

    assert_eq!(settings_status, StatusCode::OK);
    assert!(body["rules_error"].as_str().unwrap().contains("YAML"));
    assert_eq!(plan_status, StatusCode::OK);
    assert_eq!(plan_body["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn settings_put_requiere_token() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();

    let (status, _) = send(
        &app,
        "PUT",
        "/api/settings",
        None,
        Some(json!({ "downloads_root": settings.downloads_root.to_string_lossy(), "recursive": false })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn settings_put_cambia_la_raiz_y_persiste() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let nueva = dir.path().join("Otra");
    fs::create_dir_all(&nueva).unwrap();
    fs::write(nueva.join("nota.pdf"), "x").unwrap();

    let (status, body) = send(
        &app,
        "PUT",
        "/api/settings",
        Some(&token(&settings)),
        Some(json!({ "downloads_root": nueva.to_string_lossy(), "recursive": false })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert!(body["downloads_root"].as_str().unwrap().ends_with("Otra"));
    let saved = fs::read_to_string(&settings.settings_path).unwrap();
    assert!(saved.contains("Otra"));

    let (_, plan) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token(&settings)),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;
    assert_eq!(plan["items"].as_array().unwrap().len(), 1);
    assert!(
        plan["items"][0]["source"]
            .as_str()
            .unwrap()
            .ends_with("nota.pdf")
    );
}

#[tokio::test]
async fn settings_put_guarda_destino_politicas_y_estabilidad() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let destination = dir.path().join("Destino");
    let review = dir.path().join("Revision");
    fs::create_dir_all(&destination).unwrap();
    fs::create_dir_all(&review).unwrap();

    let (status, body) = send(
        &app,
        "PUT",
        "/api/settings",
        Some(&token(&settings)),
        Some(json!({
            "downloads_root": settings.downloads_root.to_string_lossy(),
            "destination_root": destination.to_string_lossy(),
            "review_root": review.to_string_lossy(),
            "recursive": true,
            "stable_seconds": 7,
            "duplicate_policy": "keep",
            "suspicious_policy": "keep"
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert!(
        body["destination_root"]
            .as_str()
            .unwrap()
            .ends_with("Destino")
    );
    assert!(body["review_root"].as_str().unwrap().ends_with("Revision"));
    assert_eq!(body["stable_seconds"], 7);
    assert_eq!(body["duplicate_policy"], "keep");
    assert_eq!(body["suspicious_policy"], "keep");
    assert_eq!(body["recursive"], true);

    let saved: Value =
        serde_json::from_str(&fs::read_to_string(&settings.settings_path).unwrap()).unwrap();
    assert!(
        saved["destination_root"]
            .as_str()
            .unwrap()
            .ends_with("Destino")
    );
    assert_eq!(saved["stable_seconds"], 7);
    assert_eq!(saved["duplicate_policy"], "keep");
}

#[tokio::test]
async fn settings_put_rechaza_destino_dentro_de_revision() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let destination = dir.path().join("Destino");
    let review = destination.join("Revision");
    fs::create_dir_all(&review).unwrap();

    let (status, _) = send(
        &app,
        "PUT",
        "/api/settings",
        Some(&token(&settings)),
        Some(json!({
            "downloads_root": settings.downloads_root.to_string_lossy(),
            "destination_root": destination.to_string_lossy(),
            "review_root": review.to_string_lossy()
        })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn settings_put_rechaza_raiz_inexistente() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();

    let (status, _) = send(
        &app,
        "PUT",
        "/api/settings",
        Some(&token(&settings)),
        Some(json!({ "downloads_root": dir.path().join("nope").to_string_lossy(), "recursive": false })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn review_accept_mueve_a_clasificado() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let suspicious = settings
        .downloads_root
        .join("Revisar")
        .join("Sospechosos")
        .join("factura.pdf.exe");
    fs::create_dir_all(suspicious.parent().unwrap()).unwrap();
    fs::write(&suspicious, "trampa").unwrap();

    let (status, body) = send(
        &app,
        "POST",
        "/api/review/accept",
        Some(&token(&settings)),
        Some(json!({ "path": suspicious.to_string_lossy() })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    let destination = PathBuf::from(body["destination"].as_str().unwrap());
    assert!(destination.exists());
    assert!(!suspicious.exists());
    assert!(destination.starts_with(settings.downloads_root.join("Clasificado")));
}

#[tokio::test]
async fn review_accept_rechaza_fuera_de_revisar() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    fs::create_dir_all(settings.downloads_root.join("Revisar")).unwrap();
    let outside = settings.downloads_root.join("suelto.txt");
    fs::write(&outside, "x").unwrap();

    let (status, _) = send(
        &app,
        "POST",
        "/api/review/accept",
        Some(&token(&settings)),
        Some(json!({ "path": outside.to_string_lossy() })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(outside.exists());
}

#[tokio::test]
async fn plan_recursivo_y_carpetas_omitidas() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let sub = settings.downloads_root.join("sub");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("adentro.txt"), "x").unwrap();

    let (_, flat) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token(&settings)),
        Some(json!({})),
        "127.0.0.1",
    )
    .await;
    let (_, recursive) = send(
        &app,
        "POST",
        "/api/organize/plan",
        Some(&token(&settings)),
        Some(json!({ "recursive": true })),
        "127.0.0.1",
    )
    .await;

    assert_eq!(flat["items"].as_array().unwrap().len(), 0);
    assert_eq!(flat["folders_skipped"], 1);
    assert_eq!(recursive["items"].as_array().unwrap().len(), 1);
    assert_eq!(recursive["folders_skipped"], 0);
}

#[tokio::test]
async fn operations_pagina_con_offset() {
    let dir = tempfile::tempdir().unwrap();
    let settings = settings(dir.path());
    let app = build_app(settings.clone()).unwrap();
    let mut conn = filekeeper::core::journal::connect(&settings.db_path).unwrap();
    let first = filekeeper::core::journal::create_operation(&mut conn, "move", &[], None).unwrap();
    let second = filekeeper::core::journal::create_operation(&mut conn, "move", &[], None).unwrap();
    let third = filekeeper::core::journal::create_operation(&mut conn, "move", &[], None).unwrap();
    conn.close().unwrap();
    assert!(first < second && second < third);

    let (status, body) = send(
        &app,
        "GET",
        "/api/operations?limit=1&offset=1",
        None,
        None,
        "127.0.0.1",
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().unwrap().len(), 1);
    assert_eq!(body[0]["id"], second);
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
