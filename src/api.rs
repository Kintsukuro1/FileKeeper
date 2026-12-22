//! API local. Lectura abierta con Host validado; escritura con token local.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use axum::extract::{Path as AxumPath, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use fs4::fs_std::FileExt;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::{Policy, Settings, SettingsUpdate, write_settings_file};
use crate::core::duplicates::find_duplicates;
use crate::core::inventory::{DEFAULT_SKIP_DIRS, FileEntry, is_link_like, scan};
use crate::core::journal::{self, JournalError};
use crate::core::logging;
use crate::core::rules::{RulesError, save_rules};
use crate::core::safe_ops::{
    ApplyResult, MoveRequest, Plan, PlanProblem, SafeOpsError, apply_plan,
    apply_plan_with_progress, is_within, plan_moves, strip_verbatim, undo_operation,
};
use crate::jobs::Jobs;
use crate::modules::cleanup::{CleanupOptions, scan as cleanup_scan};
use crate::modules::downloads::organize::{
    OrganizeConfig, OrganizeError, OrganizePlan, entry_for, keeper_map, plan_organize,
};
use crate::modules::downloads::watcher::{self, WatcherError, WatcherStatus};
use crate::tray;

const INDEX_HTML: &str = include_str!("../frontend/index.html");
const APP_JS: &str = include_str!("../frontend/app.js");
const STYLE_CSS: &str = include_str!("../frontend/style.css");
const RULES_EXAMPLE: &str = include_str!("../docs/rules.example.yaml");

#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    detail: Value,
}

impl ApiError {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            detail: json!({ "detail": message.into() }),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "token inválido")
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }

    fn with_problems(message: impl Into<String>, problems: Value) -> Self {
        Self::with_problems_status(StatusCode::BAD_REQUEST, message, problems)
    }

    fn conflict_with_problems(message: impl Into<String>, problems: Value) -> Self {
        Self::with_problems_status(StatusCode::CONFLICT, message, problems)
    }

    fn with_problems_status(
        status: StatusCode,
        message: impl Into<String>,
        problems: Value,
    ) -> Self {
        Self {
            status,
            detail: json!({ "detail": { "message": message.into(), "problems": problems } }),
        }
    }

    fn from_io(error: std::io::Error) -> Self {
        Self::internal(error.to_string())
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.detail)
    }
}

impl std::error::Error for ApiError {}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.detail)).into_response()
    }
}

impl From<JournalError> for ApiError {
    fn from(error: JournalError) -> Self {
        match &error {
            JournalError::NotFound(_) => Self::new(StatusCode::NOT_FOUND, error.to_string()),
            _ => Self::internal(error.to_string()),
        }
    }
}

impl From<RulesError> for ApiError {
    fn from(error: RulesError) -> Self {
        match &error {
            RulesError::Io { .. } => Self::internal(error.to_string()),
            RulesError::Yaml { .. } | RulesError::YamlText(_) | RulesError::Invalid(_) => {
                Self::bad_request(error.to_string())
            }
        }
    }
}

impl From<SafeOpsError> for ApiError {
    fn from(error: SafeOpsError) -> Self {
        match &error {
            SafeOpsError::PlanRejected(problems) => Self::with_problems(
                "el plan tiene problemas",
                json!(problems.iter().map(problem_json).collect::<Vec<_>>()),
            ),
            SafeOpsError::Journal(JournalError::NotFound(id)) => Self::new(
                StatusCode::NOT_FOUND,
                format!("No existe la operación {id}"),
            ),
            SafeOpsError::Journal(_) | SafeOpsError::Io(_) => Self::internal(error.to_string()),
            SafeOpsError::PendingDelete { .. } => {
                Self::new(StatusCode::CONFLICT, error.to_string())
            }
            SafeOpsError::EmptyPlan | SafeOpsError::Rule(_) => Self::bad_request(error.to_string()),
        }
    }
}

impl From<OrganizeError> for ApiError {
    fn from(error: OrganizeError) -> Self {
        match error {
            OrganizeError::SafeOps(inner) => Self::from(inner),
            other => {
                let status = match &other {
                    OrganizeError::Managed(_) | OrganizeError::NotADirectory(_) => {
                        StatusCode::BAD_REQUEST
                    }
                    OrganizeError::NotFound(_) => StatusCode::NOT_FOUND,
                    OrganizeError::Io { .. } => StatusCode::INTERNAL_SERVER_ERROR,
                    OrganizeError::SafeOps(_) => unreachable!(),
                };
                Self::new(status, other.to_string())
            }
        }
    }
}

struct AppState {
    settings: Settings,
    organize: Arc<RwLock<OrganizeConfig>>,
    token: String,
    watcher: Arc<Mutex<WatcherStatus>>,
    jobs: Jobs,
}

impl AppState {
    fn check_token(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        let provided = headers
            .get("x-filekeeper-token")
            .and_then(|value| value.to_str().ok());
        match provided {
            Some(token) if token == self.token => Ok(()),
            _ => Err(ApiError::unauthorized()),
        }
    }
}

fn current_config(state: &AppState) -> OrganizeConfig {
    state
        .organize
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
}

#[derive(Debug, Deserialize)]
struct OrganizeRequest {
    path: Option<String>,
    recursive: Option<bool>,
    #[serde(default = "default_true")]
    include_archive: bool,
    #[serde(default)]
    confirm: bool,
    /// Plan exacto que el usuario vio en la UI. Si falta, se re-planifica.
    items: Option<Vec<RequestedMove>>,
}

#[derive(Debug, Deserialize)]
struct RequestedMove {
    source: String,
    destination: String,
    sha256: Option<String>,
    size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct OperationsQuery {
    limit: Option<u32>,
    offset: Option<u32>,
    status: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SettingsRequest {
    downloads_root: String,
    #[serde(default)]
    destination_root: Option<String>,
    #[serde(default)]
    review_root: Option<String>,
    #[serde(default)]
    recursive: Option<bool>,
    #[serde(default)]
    stable_seconds: Option<u64>,
    #[serde(default)]
    duplicate_policy: Option<Policy>,
    #[serde(default)]
    suspicious_policy: Option<Policy>,
    #[serde(default)]
    unpack_archives: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct ReviewRequest {
    path: String,
}

#[derive(Debug, Deserialize)]
struct RulesRequest {
    yaml: String,
}

#[derive(Debug, Deserialize)]
struct CleanupRequest {
    root: Option<String>,
    #[serde(default)]
    include_duplicates: bool,
    #[serde(default)]
    include_docker: bool,
    max_files: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct QuarantineItem {
    path: String,
    size: Option<u64>,
    sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
struct QuarantineRequest {
    root: String,
    items: Vec<QuarantineItem>,
    #[serde(default)]
    confirm: bool,
}

#[derive(Debug, Deserialize)]
struct PauseRequest {
    paused: bool,
}

fn default_true() -> bool {
    true
}

fn env_locked(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

fn same_path(left: &Path, right: &Path) -> bool {
    is_within(left, std::slice::from_ref(&right.to_path_buf()))
        && is_within(right, std::slice::from_ref(&left.to_path_buf()))
}

fn optional_directory(value: &Option<String>, label: &str) -> Result<Option<PathBuf>, ApiError> {
    let Some(raw) = value
        .as_deref()
        .map(str::trim)
        .filter(|raw| !raw.is_empty())
    else {
        return Ok(None);
    };
    let path = PathBuf::from(raw);
    if path.exists() {
        if !path.is_dir() {
            return Err(ApiError::bad_request(format!(
                "{label} {} no es una carpeta",
                path.display()
            )));
        }
        let canonical = fs::canonicalize(&path).map_err(|error| {
            ApiError::bad_request(format!("No se pudo resolver {label}: {error}"))
        })?;
        return Ok(Some(strip_verbatim(&canonical)));
    }
    let absolute = std::path::absolute(&path).unwrap_or(path);
    if let Some(parent) = absolute.parent()
        && !parent.as_os_str().is_empty()
        && !parent.is_dir()
    {
        return Err(ApiError::bad_request(format!(
            "La carpeta padre de {label} no existe: {}",
            parent.display()
        )));
    }
    Ok(Some(strip_verbatim(&absolute)))
}

fn validate_optional_roots(
    root: &Path,
    destination: Option<&Path>,
    review: Option<&Path>,
) -> Result<(), ApiError> {
    for (label, path) in [("destino", destination), ("revisión", review)] {
        if let Some(path) = path
            && same_path(root, path)
        {
            return Err(ApiError::bad_request(format!(
                "La raíz y {label} no pueden ser la misma carpeta"
            )));
        }
    }
    if let (Some(destination), Some(review)) = (destination, review)
        && (is_within(destination, &[review.to_path_buf()])
            || is_within(review, &[destination.to_path_buf()]))
    {
        return Err(ApiError::bad_request(
            "Las carpetas de destino y revisión no pueden estar una dentro de otra",
        ));
    }
    Ok(())
}

pub fn build_app(settings: Settings) -> Result<Router, ApiError> {
    Ok(router(build_state(settings)?))
}

fn build_state(settings: Settings) -> Result<Arc<AppState>, ApiError> {
    let organize = OrganizeConfig::from_settings(&settings, None);
    let token = load_or_create_token(&settings.data_dir.join("token"))?;
    let startup = journal::open_journal(&settings)?;
    drop(startup);

    Ok(Arc::new(AppState {
        settings,
        organize: Arc::new(RwLock::new(organize)),
        token,
        watcher: Arc::new(Mutex::new(WatcherStatus::default())),
        jobs: Jobs::new(),
    }))
}

fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/static/app.js", get(app_js))
        .route("/static/style.css", get(style_css))
        .route("/health", get(health))
        .route("/api/status", get(api_status))
        .route("/api/watcher/pause", post(set_watcher_paused))
        .route("/api/jobs/{id}", get(get_job))
        .route("/api/jobs/{id}/cancel", post(cancel_job))
        .route("/api/jobs/organize-plan", post(organize_plan_job))
        .route("/api/jobs/organize-apply", post(organize_apply_job))
        .route("/api/jobs/cleanup-scan", post(cleanup_scan_job))
        .route("/api/cleanup/quarantine", post(cleanup_quarantine))
        .route("/api/settings", get(api_settings).put(update_settings))
        .route("/api/rules", get(api_rules).put(update_rules))
        .route("/api/operations", get(list_operations))
        .route("/api/operations/{id}", get(get_operation))
        .route("/api/review", get(review))
        .route("/api/review/accept", post(review_accept))
        .route("/api/organize/plan", post(organize_plan))
        .route("/api/organize/apply", post(organize_apply))
        .route("/api/operations/{id}/undo", post(operation_undo))
        .layer(middleware::from_fn(validate_host))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

pub async fn serve(settings: Settings, port: u16) -> Result<(), ApiError> {
    serve_with(settings, port, false, false, false).await
}

pub async fn serve_with_watcher(settings: Settings, port: u16) -> Result<(), ApiError> {
    serve_with(settings, port, true, false, false).await
}

pub async fn serve_with_watcher_tray(settings: Settings, port: u16) -> Result<(), ApiError> {
    serve_with(settings, port, true, true, true).await
}

pub async fn serve_with_watcher_ui(
    settings: Settings,
    port: u16,
    tray: bool,
    open_ui: bool,
) -> Result<(), ApiError> {
    serve_with(settings, port, true, tray, open_ui).await
}

async fn serve_with(
    settings: Settings,
    port: u16,
    with_watcher: bool,
    with_tray: bool,
    open_ui: bool,
) -> Result<(), ApiError> {
    let token_path = settings.data_dir.join("token");
    let state = build_state(settings)?;
    let shutdown = Arc::new(AtomicBool::new(false));

    if with_tray
        && let Err(error) = tray::spawn(port, state.settings.data_dir.clone(), shutdown.clone())
    {
        logging::append(
            &state.settings.data_dir,
            "error",
            &format!("tray no disponible: {error}"),
        );
    }

    if with_watcher {
        let watcher_settings = state.settings.clone();
        let watcher_config = state.organize.clone();
        let watcher_status = state.watcher.clone();
        let stable_seconds = state
            .organize
            .read()
            .map(|config| config.stable_seconds)
            .unwrap_or(3);
        std::thread::spawn(move || {
            let status = watcher_status.clone();
            if let Err(error) = watcher::run(
                &watcher_settings,
                watcher_config,
                false,
                stable_seconds,
                Duration::from_secs(2),
                status.clone(),
            ) {
                let mut current = status
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                current.running = false;
                current.error = match error {
                    WatcherError::AlreadyRunning(_) => None,
                    other => {
                        logging::append(
                            &watcher_settings.data_dir,
                            "error",
                            &format!("watcher: {other}"),
                        );
                        Some(other.to_string())
                    }
                };
            }
        });
    }

    logging::append(
        &state.settings.data_dir,
        "info",
        &format!("servidor inicio puerto={port} watcher={with_watcher}"),
    );
    let app = router(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|error| {
            ApiError::internal(format!("no se pudo abrir el puerto {port}: {error}"))
        })?;

    println!("FileKeeper en http://127.0.0.1:{port}");
    println!("Token local: {}", token_path.display());
    if with_watcher {
        println!("Watcher activo sobre Descargas.");
    } else {
        println!("Watcher apagado: usá `filekeeper start` o `filekeeper watch`.");
    }
    if open_ui {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            tray::open_ui(port);
        });
    }

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = async {
                    while !shutdown.load(Ordering::Relaxed) {
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                } => {}
            }
        })
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok(())
}

async fn validate_host(request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let host = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().map(|value| format!("[{value}]"))
    } else {
        host.split(':').next().map(str::to_string)
    }
    .unwrap_or_default();

    let allowed = matches!(
        host.to_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "[::1]"
    );
    if !allowed {
        return (StatusCode::BAD_REQUEST, "Invalid host header").into_response();
    }
    next.run(request).await
}

async fn security_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self'; \
             img-src 'self' data:; connect-src 'self'; base-uri 'none'; \
             frame-ancestors 'none'; form-action 'self'",
        ),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=()"),
    );
    headers.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    response
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok", "app": "FileKeeper" }))
}

async fn index(State(state): State<Arc<AppState>>) -> Response {
    let html = INDEX_HTML.replace("__TOKEN__", &state.token);
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response()
}

async fn app_js() -> Response {
    static_text("application/javascript; charset=utf-8", APP_JS)
}

async fn style_css() -> Response {
    static_text("text/css; charset=utf-8", STYLE_CSS)
}

fn static_text(content_type: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, content_type)], body).into_response()
}

fn settings_json(settings: &Settings, config: &OrganizeConfig) -> Value {
    json!({
        "app": "FileKeeper",
        "downloads_root": config.watch_root.to_string_lossy(),
        "destination_root": config.destination_root.to_string_lossy(),
        "review_root": config.review_root.to_string_lossy(),
        "data_dir": settings.data_dir.to_string_lossy(),
        "recursive": config.recursive,
        "stable_seconds": config.stable_seconds,
        "duplicate_policy": config.duplicate_policy,
        "suspicious_policy": config.suspicious_policy,
        "unpack_archives": config.unpack_archives,
        "rules_path": settings.rules_path.to_string_lossy(),
        "settings_path": settings.settings_path.to_string_lossy(),
        "rules_error": config.rules_error,
        "env_locked": {
            "downloads_root": env_locked("FILEKEEPER_DOWNLOADS_ROOT"),
            "destination_root": env_locked("FILEKEEPER_DESTINATION_ROOT"),
            "review_root": env_locked("FILEKEEPER_REVIEW_ROOT"),
            "recursive": env_locked("FILEKEEPER_RECURSIVE"),
            "stable_seconds": env_locked("FILEKEEPER_STABLE_SECONDS"),
            "duplicate_policy": env_locked("FILEKEEPER_DUPLICATE_POLICY"),
            "suspicious_policy": env_locked("FILEKEEPER_SUSPICIOUS_POLICY"),
            "unpack_archives": env_locked("FILEKEEPER_UNPACK_ARCHIVES"),
        },
    })
}

fn watcher_json(status: &WatcherStatus, lock_held: bool) -> Value {
    json!({
        "running": status.running,
        "paused": status.paused,
        "lock_held": lock_held,
        "started_at": status.started_at,
        "last_tick": status.last_tick,
        "last_operation": status.last_operation,
        "error": status.error,
    })
}

/// Si otro proceso (`watch`) tiene el lock, la UI debe mostrarlo activo aunque
/// este proceso sea solo `serve`.
fn watcher_lock_held(data_dir: &Path) -> bool {
    let path = data_dir.join("watcher.lock");
    let Ok(file) = fs::OpenOptions::new().read(true).write(true).open(path) else {
        return false;
    };
    match file.try_lock_exclusive() {
        Ok(acquired) => {
            if acquired {
                let _ = FileExt::unlock(&file);
            }
            !acquired
        }
        Err(_) => false,
    }
}

async fn api_settings(State(state): State<Arc<AppState>>) -> Json<Value> {
    let config = current_config(&state);
    Json(settings_json(&state.settings, &config))
}

async fn api_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let config = current_config(&state);
    let status = state
        .watcher
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
    let lock_held = watcher_lock_held(&state.settings.data_dir);
    let mut watcher = watcher_json(&status, lock_held);
    watcher["paused"] = json!(watcher::paused_path(&state.settings.data_dir).exists());
    if lock_held
        && !status.running
        && let Some(external) = watcher::read_heartbeat(&state.settings.data_dir)
    {
        watcher["external"] = json!(true);
        for key in [
            "started_at",
            "last_tick",
            "last_operation",
            "paused",
            "root",
            "error",
        ] {
            if let Some(value) = external.get(key) {
                watcher[key] = value.clone();
            }
        }
    }
    Json(json!({
        "watcher": watcher,
        "rules_error": config.rules_error,
        "recursive": config.recursive,
    }))
}

async fn get_job(
    State(state): State<Arc<AppState>>,
    AxumPath(job_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    match state.jobs.get(&job_id) {
        Some(job) => Ok(Json(json!(job))),
        None => Err(ApiError::new(StatusCode::NOT_FOUND, "No existe el job")),
    }
}

async fn set_watcher_paused(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<PauseRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    watcher::set_paused(&state.settings.data_dir, body.paused).map_err(ApiError::from_io)?;
    if let Ok(mut status) = state.watcher.lock() {
        status.paused = body.paused;
    }
    Ok(Json(json!({ "paused": body.paused })))
}

async fn cancel_job(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(job_id): AxumPath<String>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let cancelled = state.jobs.cancel(&job_id);
    if !cancelled {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "No existe el job"));
    }
    Ok(Json(json!({ "job_id": job_id, "cancelled": true })))
}

async fn organize_plan_job(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<OrganizeRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let job_state = state.clone();
    let job_id = state.jobs.start("organize-plan", None, move |context| {
        context.set_phase("planificando");
        let snapshot = plan_for(&job_state, &body).map_err(|error| error.to_string())?;
        context.check_cancelled()?;
        let config = current_config(&job_state);
        Ok(plan_payload(&snapshot, &config))
    });
    Ok(Json(json!({ "job_id": job_id })))
}

async fn cleanup_scan_job(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<CleanupRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let root = body
        .root
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| current_config(&state).watch_root.clone());
    if !root.is_dir() {
        return Err(ApiError::bad_request(format!(
            "La raíz {} no existe o no es una carpeta",
            root.display()
        )));
    }
    let mut options = CleanupOptions::new(root, body.include_duplicates);
    options.include_docker = body.include_docker;
    if let Some(max_files) = body.max_files {
        options.max_files = max_files.clamp(1, 1_000_000);
    }
    let job_id = state.jobs.start("cleanup-scan", None, move |context| {
        context.set_phase("recorriendo");
        let report = cleanup_scan(&context, &options)?;
        serde_json::to_value(report).map_err(|error| error.to_string())
    });
    Ok(Json(json!({ "job_id": job_id })))
}

async fn cleanup_quarantine(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<QuarantineRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    if !body.confirm {
        return Err(ApiError::bad_request(
            "confirmá la cuarentena para mover los archivos",
        ));
    }
    if body.items.is_empty() {
        return Err(ApiError::bad_request("no hay archivos seleccionados"));
    }
    let root = fs::canonicalize(&body.root)
        .map_err(|error| ApiError::bad_request(format!("No existe la raíz: {error}")))?;
    let root = strip_verbatim(&root);
    if !root.is_dir() {
        return Err(ApiError::bad_request("La raíz no es una carpeta"));
    }
    let quarantine_root = std::path::absolute(&state.settings.data_dir)
        .unwrap_or_else(|_| state.settings.data_dir.clone())
        .join("quarantine");
    let batch = quarantine_root.join(batch_name());
    let mut requests = Vec::with_capacity(body.items.len());
    for item in &body.items {
        let source = fs::canonicalize(&item.path)
            .map_err(|error| ApiError::bad_request(format!("No existe {}: {error}", item.path)))?;
        let source = strip_verbatim(&source);
        if !is_within(&source, std::slice::from_ref(&root)) {
            return Err(ApiError::bad_request(
                "Todos los archivos deben estar dentro de la raíz escaneada",
            ));
        }
        if is_link_like(&source) {
            return Err(ApiError::bad_request("No se mueven links a cuarentena"));
        }
        let name = source
            .file_name()
            .map(|name| name.to_os_string())
            .unwrap_or_else(|| "archivo".into());
        requests.push(MoveRequest {
            source,
            destination: batch.join(name),
            sha256: item.sha256.clone(),
        });
        if let Some(expected) = item.size
            && let Ok(metadata) = fs::metadata(&item.path)
            && metadata.len() != expected
        {
            return Err(ApiError::bad_request(format!(
                "{} cambió de tamaño; volvé a escanear",
                item.path
            )));
        }
    }

    let plan = plan_moves(&requests, &[root.clone(), quarantine_root.clone()], false)?;
    if !plan.problems.is_empty() {
        return Err(ApiError::with_problems(
            "no se puede mover todo a cuarentena",
            json!(plan.problems.iter().map(problem_json).collect::<Vec<_>>()),
        ));
    }
    if plan.items.is_empty() {
        return Err(ApiError::bad_request("no hay archivos para mover"));
    }

    // Nunca dejar un grupo de duplicados sin ninguna copia. Se escanean solo
    // los tamaños seleccionados para no hashear el disco entero.
    let selected: HashSet<PathBuf> = requests
        .iter()
        .map(|request| request.source.clone())
        .collect();
    let selected_sizes: HashSet<u64> = requests
        .iter()
        .filter_map(|request| fs::metadata(&request.source).ok().map(|meta| meta.len()))
        .filter(|size| *size > 0)
        .collect();
    if !selected_sizes.is_empty() {
        let candidates: Vec<FileEntry> = scan(&root, DEFAULT_SKIP_DIRS)
            .map_err(|error| ApiError::internal(error.to_string()))?
            .into_iter()
            .filter(|entry| selected_sizes.contains(&entry.size))
            .collect();
        let duplicates = find_duplicates(&candidates, &[]);
        for group in duplicates.groups {
            if group
                .files
                .iter()
                .all(|path| selected.contains(path.as_path()))
            {
                return Err(ApiError::bad_request(format!(
                    "No se puede mover la última copia del duplicado {}",
                    group.keeper.display()
                )));
            }
        }
    }

    let mut conn = journal::open_journal(&state.settings)?;
    let note = format!("cuarentena {}", root.display());
    let result = apply_plan(&mut conn, &plan, "quarantine", Some(&note))?;
    let mut payload = apply_json(&result);
    payload["quarantine"] = json!(batch.to_string_lossy());
    Ok(Json(payload))
}

fn batch_name() -> String {
    let mut bytes = [0_u8; 4];
    let _ = getrandom::fill(&mut bytes);
    format!(
        "batch-{}-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        hex::encode(bytes)
    )
}

async fn update_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<SettingsRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let root = PathBuf::from(&body.downloads_root);
    if !root.is_dir() {
        return Err(ApiError::bad_request(format!(
            "La raíz {} no existe o no es una carpeta",
            root.display()
        )));
    }
    let root = fs::canonicalize(&root)
        .map_err(|error| ApiError::bad_request(format!("No se pudo resolver la raíz: {error}")))?;
    let root = strip_verbatim(&root);

    let current = current_config(&state);
    if env_locked("FILEKEEPER_DOWNLOADS_ROOT") && !same_path(&root, &current.watch_root) {
        return Err(ApiError::bad_request(
            "La raíz está fijada por FILEKEEPER_DOWNLOADS_ROOT. \
             Quitá esa variable de entorno para cambiarla desde la UI.",
        ));
    }

    let recursive = body.recursive.unwrap_or(current.recursive);
    let stable_seconds = body.stable_seconds.unwrap_or(current.stable_seconds);
    if !(1..=3600).contains(&stable_seconds) {
        return Err(ApiError::bad_request(
            "La estabilidad debe estar entre 1 y 3600 segundos",
        ));
    }
    let duplicate_policy = body.duplicate_policy.unwrap_or(current.duplicate_policy);
    let suspicious_policy = body.suspicious_policy.unwrap_or(current.suspicious_policy);
    let unpack_archives = body.unpack_archives.unwrap_or(current.unpack_archives);

    if env_locked("FILEKEEPER_RECURSIVE") && recursive != current.recursive {
        return Err(ApiError::bad_request(
            "El modo recursivo está fijado por FILEKEEPER_RECURSIVE. \
             Quitá esa variable de entorno para cambiarlo desde la UI.",
        ));
    }
    if env_locked("FILEKEEPER_STABLE_SECONDS") && stable_seconds != current.stable_seconds {
        return Err(ApiError::bad_request(
            "La estabilidad está fijada por FILEKEEPER_STABLE_SECONDS. \
             Quitá esa variable de entorno para cambiarla desde la UI.",
        ));
    }
    if env_locked("FILEKEEPER_DUPLICATE_POLICY") && duplicate_policy != current.duplicate_policy {
        return Err(ApiError::bad_request(
            "La política de duplicados está fijada por FILEKEEPER_DUPLICATE_POLICY. \
             Quitá esa variable de entorno para cambiarla desde la UI.",
        ));
    }
    if env_locked("FILEKEEPER_SUSPICIOUS_POLICY") && suspicious_policy != current.suspicious_policy
    {
        return Err(ApiError::bad_request(
            "La política de sospechosos está fijada por FILEKEEPER_SUSPICIOUS_POLICY. \
             Quitá esa variable de entorno para cambiarla desde la UI.",
        ));
    }
    if env_locked("FILEKEEPER_UNPACK_ARCHIVES") && unpack_archives != current.unpack_archives {
        return Err(ApiError::bad_request(
            "La extracción de archivos está fijada por FILEKEEPER_UNPACK_ARCHIVES. \
             Quitá esa variable de entorno para cambiarla desde la UI.",
        ));
    }

    let requested_destination = optional_directory(&body.destination_root, "el destino")?;
    let requested_review = optional_directory(&body.review_root, "la revisión")?;

    let destination = if env_locked("FILEKEEPER_DESTINATION_ROOT") {
        if let Some(requested) = requested_destination.as_deref()
            && !same_path(requested, &current.destination_root)
        {
            return Err(ApiError::bad_request(
                "El destino está fijado por FILEKEEPER_DESTINATION_ROOT. \
                     Quitá esa variable de entorno para cambiarlo desde la UI.",
            ));
        }
        Some(current.destination_root.clone())
    } else {
        requested_destination.clone()
    };
    let review = if env_locked("FILEKEEPER_REVIEW_ROOT") {
        if let Some(requested) = requested_review.as_deref()
            && !same_path(requested, &current.review_root)
        {
            return Err(ApiError::bad_request(
                "La revisión está fijada por FILEKEEPER_REVIEW_ROOT. \
                     Quitá esa variable de entorno para cambiarla desde la UI.",
            ));
        }
        Some(current.review_root.clone())
    } else {
        requested_review.clone()
    };
    validate_optional_roots(&root, destination.as_deref(), review.as_deref())?;

    let mut updated = state.settings.clone();
    updated.downloads_root = root.clone();
    updated.destination_root = destination;
    updated.review_root = review;
    updated.recursive = recursive;
    updated.stable_seconds = stable_seconds;
    updated.duplicate_policy = duplicate_policy;
    updated.suspicious_policy = suspicious_policy;
    updated.unpack_archives = unpack_archives;
    let config = OrganizeConfig::from_settings(&updated, None);
    let mut organize = state
        .organize
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    write_settings_file(
        &state.settings.settings_path,
        &SettingsUpdate {
            downloads_root: root,
            destination_root: requested_destination,
            review_root: requested_review,
            recursive,
            stable_seconds,
            duplicate_policy,
            suspicious_policy,
            unpack_archives,
        },
    )
    .map_err(ApiError::from_io)?;
    *organize = config.clone();
    drop(organize);
    logging::append(
        &state.settings.data_dir,
        "info",
        &format!("settings root={}", config.watch_root.display()),
    );

    Ok(Json(settings_json(&state.settings, &config)))
}

fn rules_payload(settings: &Settings, config: &OrganizeConfig) -> Value {
    let yaml = fs::read_to_string(&settings.rules_path)
        .unwrap_or_else(|_| serde_yaml::to_string(&config.rules).unwrap_or_default());
    json!({
        "path": settings.rules_path.to_string_lossy(),
        "yaml": yaml,
        "current": {
            "categories": config.rules.categories,
            "executables": config.rules.executables,
            "macros": config.rules.macros,
            "suspicious_flags": config.rules.suspicious_flags,
            "ignored_suffixes": config.rules.ignored_suffixes,
        },
        "example": RULES_EXAMPLE,
        "error": config.rules_error,
    })
}

async fn api_rules(State(state): State<Arc<AppState>>) -> Json<Value> {
    let config = current_config(&state);
    Json(rules_payload(&state.settings, &config))
}

async fn update_rules(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<RulesRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let rules = save_rules(&state.settings.rules_path, &body.yaml)?;
    {
        let mut organize = state
            .organize
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        organize.rules = rules;
        organize.rules_error = None;
    }
    logging::append(
        &state.settings.data_dir,
        "info",
        "reglas actualizadas desde la UI",
    );
    let config = current_config(&state);
    Ok(Json(rules_payload(&state.settings, &config)))
}

async fn list_operations(
    State(state): State<Arc<AppState>>,
    Query(query): Query<OperationsQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = journal::connect(&state.settings.db_path)?;
    let limit = query.limit.unwrap_or(50).clamp(1, 500) as usize;
    let offset = query.offset.unwrap_or(0) as usize;
    let operations = journal::list_operations(&conn, limit, offset, query.status.as_deref())?;
    Ok(Json(json!(
        operations.iter().map(operation_json).collect::<Vec<_>>()
    )))
}

async fn get_operation(
    State(state): State<Arc<AppState>>,
    AxumPath(operation_id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    let conn = journal::connect(&state.settings.db_path)?;
    let operation = journal::get_operation(&conn, operation_id)?;
    let items = journal::list_items(&conn, operation_id, None)?;
    let mut payload = operation_json(&operation);
    payload["items"] = json!(items.iter().map(item_json).collect::<Vec<_>>());
    payload["unpack"] = unpack_json(&conn, operation_id)?;
    Ok(Json(payload))
}

async fn review(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let config = current_config(&state);
    let root = &config.review_root;
    let entries = if root.is_dir() {
        scan(root, DEFAULT_SKIP_DIRS).map_err(|error| ApiError::internal(error.to_string()))?
    } else {
        Vec::new()
    };
    let archive = if config.destination_root.is_dir() {
        scan(&config.destination_root, DEFAULT_SKIP_DIRS)
            .map_err(|error| ApiError::internal(error.to_string()))?
    } else {
        Vec::new()
    };
    let keepers = keeper_map(&find_duplicates(&entries, &archive));
    let files: Vec<Value> = entries
        .iter()
        .filter(|entry| entry.ok())
        .map(|entry| {
            let folder = entry
                .path
                .parent()
                .and_then(|parent| parent.strip_prefix(root).ok())
                .map(|parent| parent.to_string_lossy().into_owned())
                .unwrap_or_default();
            let kind = match folder.to_lowercase().as_str() {
                "duplicados" => "duplicado",
                "sospechosos" => "sospechoso",
                "errores" => "error",
                _ => "revisar",
            };
            json!({
                "folder": folder,
                "path": entry.path.to_string_lossy(),
                "size": entry.size,
                "kind": kind,
                "keeper": keepers
                    .get(&entry.path)
                    .map(|keeper| keeper.to_string_lossy().into_owned()),
            })
        })
        .collect();
    Ok(Json(json!({
        "root": root.to_string_lossy(),
        "files": files,
    })))
}

async fn review_accept(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<ReviewRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let config = current_config(&state);
    let path = fs::canonicalize(&body.path)
        .map_err(|error| ApiError::bad_request(format!("No existe: {error}")))?;
    let path = strip_verbatim(&path);
    let review_root = fs::canonicalize(&config.review_root)
        .map_err(|error| ApiError::bad_request(format!("No existe la carpeta Revisar: {error}")))?;
    if !is_within(&path, std::slice::from_ref(&review_root)) {
        return Err(ApiError::bad_request("La ruta no está dentro de Revisar"));
    }
    if is_link_like(&path) {
        return Err(ApiError::bad_request("La ruta es un link"));
    }
    let entry = entry_for(&path);
    let destination = config.accept_destination(&entry);
    let plan = plan_moves(
        &[MoveRequest {
            source: path.clone(),
            destination,
            sha256: None,
        }],
        &config.allowed_roots(),
        false,
    )?;
    if !plan.problems.is_empty() {
        return Err(ApiError::with_problems(
            "no se puede mover el archivo",
            json!(plan.problems.iter().map(problem_json).collect::<Vec<_>>()),
        ));
    }
    if plan.items.is_empty() {
        return Err(ApiError::bad_request("el plan quedó vacío"));
    }

    let mut conn = journal::open_journal(&state.settings)?;
    let result = apply_plan(
        &mut conn,
        &plan,
        "review-accept",
        Some(&format!("review accept {}", path.display())),
    )?;
    let mut payload = apply_json(&result);
    payload["destination"] = json!(plan.items[0].destination.to_string_lossy());
    Ok(Json(payload))
}

async fn organize_plan(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<OrganizeRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let snapshot = plan_for(&state, &body)?;
    let config = current_config(&state);
    Ok(Json(plan_payload(&snapshot, &config)))
}

async fn organize_apply(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<OrganizeRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    if !body.confirm {
        return Err(ApiError::bad_request(
            "confirmá la operación para aplicarla",
        ));
    }
    Ok(Json(apply_organize(&state, &body, None, None)?))
}

async fn organize_apply_job(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<OrganizeRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    if !body.confirm {
        return Err(ApiError::bad_request(
            "confirmá la operación para aplicarla",
        ));
    }
    if let Some(items) = body.items.as_deref() {
        validate_item_sizes(items)?;
    }
    let job_state = state.clone();
    let total = body
        .items
        .as_ref()
        .map(|items| items.len() as u64)
        .unwrap_or(0);
    let job_id = state
        .jobs
        .start("organize-apply", Some(total), move |context| {
            let cancel = context.cancel_flag();
            context.set_phase("aplicando");
            let progress = |done: u64, total: u64| {
                context.set_progress(done, Some(total));
            };
            apply_organize(&job_state, &body, Some(&cancel), Some(&progress))
                .map_err(|error| error.to_string())
        });
    Ok(Json(json!({ "job_id": job_id })))
}

fn validate_item_sizes(items: &[RequestedMove]) -> Result<(), ApiError> {
    for item in items {
        if let Some(expected_size) = item.size
            && let Ok(metadata) = fs::metadata(&item.source)
            && metadata.len() != expected_size
        {
            return Err(ApiError::conflict_with_problems(
                "Un archivo cambió desde que se planificó",
                json!([{
                    "source": item.source,
                    "code": "tamano_cambiado",
                    "message": "el tamaño cambió; volvé a planificar"
                }]),
            ));
        }
    }
    Ok(())
}

fn apply_organize(
    state: &AppState,
    body: &OrganizeRequest,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(u64, u64)>,
) -> Result<Value, ApiError> {
    let config = current_config(state);
    let plan = match body.items.as_deref() {
        Some(items) => {
            if items.is_empty() {
                return Err(ApiError::bad_request("el plan no tiene archivos"));
            }
            validate_item_sizes(items)?;
            let mut requests = Vec::with_capacity(items.len());
            for item in items {
                requests.push(MoveRequest {
                    source: PathBuf::from(&item.source),
                    destination: PathBuf::from(&item.destination),
                    sha256: item.sha256.clone(),
                });
            }
            let mut plan = plan_moves(&requests, &config.allowed_roots(), false)?;
            if !plan.problems.is_empty() {
                return Err(ApiError::with_problems(
                    "el plan tiene problemas",
                    json!(plan.problems.iter().map(problem_json).collect::<Vec<_>>()),
                ));
            }
            if plan.items.is_empty() {
                return Err(ApiError::bad_request("no hay archivos para organizar"));
            }
            plan.rules = Some(config.rules.clone());
            plan.review_root = Some(config.review_root.clone());
            plan
        }
        None => {
            let snapshot = plan_for(state, body)?;
            if !snapshot.plan.problems.is_empty() {
                return Err(ApiError::with_problems(
                    "el plan tiene problemas",
                    json!(
                        snapshot
                            .plan
                            .problems
                            .iter()
                            .map(problem_json)
                            .collect::<Vec<_>>()
                    ),
                ));
            }
            if snapshot.plan.items.is_empty() {
                return Err(ApiError::bad_request("no hay archivos para organizar"));
            }
            Plan {
                items: snapshot.plan.items.clone(),
                problems: Vec::new(),
                allowed_roots: snapshot.plan.allowed_roots.clone(),
                rules: snapshot.plan.rules.clone(),
                review_root: snapshot.plan.review_root.clone(),
            }
        }
    };

    let mut conn = journal::open_journal(&state.settings)?;
    let note = format!("api organize {}", config.watch_root.display());
    let result = apply_plan_with_progress(
        &mut conn,
        &plan,
        "organize",
        Some(&note),
        cancel,
        progress,
        config.unpack_archives,
    )?;
    Ok(apply_json(&result))
}

async fn operation_undo(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(operation_id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let conn = journal::open_journal(&state.settings)?;
    let config = current_config(&state);
    let mut roots = config.allowed_roots();
    if let Ok(items) = journal::list_items(&conn, operation_id, None) {
        for item in items {
            if let Some(parent) = item.source.parent() {
                roots.push(parent.to_path_buf());
            }
            if let Some(destination) = item.destination
                && let Some(parent) = destination.parent()
            {
                roots.push(parent.to_path_buf());
            }
        }
    }
    let result = undo_operation(&conn, operation_id, &roots)?;
    Ok(Json(json!({
        "operation_id": result.operation_id,
        "undone": result.undone,
        "failed": result.failed,
        "errors": result.errors.iter().map(|(source, message)| json!({
            "source": source.to_string_lossy(),
            "message": message,
        })).collect::<Vec<_>>(),
    })))
}

fn plan_for(state: &AppState, body: &OrganizeRequest) -> Result<OrganizePlan, ApiError> {
    let config = current_config(state);
    let path = body
        .path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| config.watch_root.clone());
    let recursive = body.recursive.unwrap_or(config.recursive);
    let empty: Vec<FileEntry> = Vec::new();
    let archive = if body.include_archive {
        None
    } else {
        Some(empty.as_slice())
    };
    plan_organize(&path, &config, recursive, archive, None).map_err(ApiError::from)
}

fn plan_payload(snapshot: &OrganizePlan, config: &OrganizeConfig) -> Value {
    let keepers = keeper_map(&snapshot.duplicates);
    let by_source: HashMap<&Path, &crate::modules::downloads::organize::Decision> = snapshot
        .decisions
        .iter()
        .map(|decision| (decision.entry.path.as_path(), decision))
        .collect();

    let items: Vec<Value> = snapshot
        .plan
        .items
        .iter()
        .map(|item| {
            let decision = by_source.get(item.source.as_path()).copied();
            json!({
                "source": item.source.to_string_lossy(),
                "destination": item.destination.to_string_lossy(),
                "size": item.size,
                "action": item.action.as_str(),
                "sha256": item.sha256,
                "category": decision.map(|decision| decision.category.clone()),
                "flags": decision.map(|decision| {
                    decision.flags.iter().map(|flag| flag.as_str()).collect::<Vec<_>>()
                }).unwrap_or_default(),
                "warnings": item.warnings,
                "duplicate_of": keepers.get(&item.source).map(|keeper| keeper.to_string_lossy().into_owned()),
            })
        })
        .collect();

    let archives_to_unpack = if config.unpack_archives {
        snapshot
            .plan
            .items
            .iter()
            .filter(|item| crate::core::archive::is_supported_archive(&item.source))
            .count()
    } else {
        0
    };

    json!({
        "root": config.watch_root.to_string_lossy(),
        "recursive": snapshot.recursive,
        "folders_skipped": snapshot.folders_skipped,
        "unpack_archives": config.unpack_archives,
        "archives_to_unpack": archives_to_unpack,
        "items": items,
        "kept": snapshot
            .decisions
            .iter()
            .filter(|decision| decision.keep)
            .map(|decision| json!({
                "source": decision.entry.path.to_string_lossy(),
                "category": decision.category,
                "reason": decision.reason,
                "duplicate": decision.duplicate,
            }))
            .collect::<Vec<_>>(),
        "problems": snapshot.plan.problems.iter().map(problem_json).collect::<Vec<_>>(),
        "skipped": snapshot.skipped.iter().map(|skipped| json!({
            "path": skipped.path.to_string_lossy(),
            "reason": skipped.reason,
        })).collect::<Vec<_>>(),
        "total_bytes": snapshot.plan.total_bytes(),
        "copied_bytes": snapshot.plan.copied_bytes(),
        "hashed": snapshot.duplicates.hashed,
        "duplicate_groups": snapshot.duplicates.groups.iter().map(|group| json!({
            "keeper": group.keeper.to_string_lossy(),
            "copies": group.copies.iter().map(|copy| copy.to_string_lossy()).collect::<Vec<_>>(),
            "size": group.size,
        })).collect::<Vec<_>>(),
    })
}

fn problem_json(problem: &PlanProblem) -> Value {
    json!({
        "source": problem.source.to_string_lossy(),
        "code": problem.code,
        "message": problem.message,
    })
}

fn apply_json(result: &ApplyResult) -> Value {
    json!({
        "operation_id": result.operation_id,
        "applied": result.applied,
        "failed": result.failed,
        "pending_delete": result.pending_delete,
        "cancelled": result.cancelled,
        "errors": result.errors.iter().map(|(source, message)| json!({
            "source": source.to_string_lossy(),
            "message": message,
        })).collect::<Vec<_>>(),
    })
}

fn unpack_json(conn: &rusqlite::Connection, operation_id: i64) -> Result<Value, JournalError> {
    let outputs = journal::list_unpack_outputs(conn, operation_id)?;
    let files = journal::list_unpack_files(conn, operation_id)?;
    let mut payload = Vec::with_capacity(outputs.len());
    for output in outputs {
        let entries: Vec<&journal::UnpackFile> = files
            .iter()
            .filter(|file| file.output_dir == output.output_dir)
            .collect();
        let mut categories: BTreeMap<String, usize> = BTreeMap::new();
        let mut bytes = 0_u64;
        for file in &entries {
            *categories.entry(file.category.clone()).or_insert(0) += 1;
            bytes = bytes.saturating_add(file.size);
        }
        payload.push(json!({
            "archive_source": output.archive_source.to_string_lossy(),
            "output_dir": output.output_dir.to_string_lossy(),
            "files": entries.len(),
            "bytes": bytes,
            "categories": categories,
            "entries": entries.iter().map(|file| json!({
                "path": file.relative_path.to_string_lossy(),
                "category": &file.category,
                "size": file.size,
                "reason": &file.reason,
                "flags": &file.flags,
            })).collect::<Vec<_>>(),
        }));
    }
    Ok(Value::Array(payload))
}

fn operation_json(operation: &journal::Operation) -> Value {
    json!({
        "id": operation.id,
        "kind": operation.kind,
        "status": operation.status,
        "created_at": operation.created_at,
        "applied_at": operation.applied_at,
        "undone_at": operation.undone_at,
        "note": operation.note,
    })
}

fn item_json(item: &journal::OperationItem) -> Value {
    json!({
        "id": item.id,
        "source": item.source.to_string_lossy(),
        "destination": item.destination.as_ref().map(|path| path.to_string_lossy().into_owned()),
        "size": item.size,
        "sha256": item.sha256,
        "status": item.status,
        "error": item.error,
    })
}

fn load_or_create_token(path: &Path) -> Result<String, ApiError> {
    if let Ok(text) = fs::read_to_string(path) {
        let token = text.trim();
        if !token.is_empty() {
            return Ok(token.to_string());
        }
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(ApiError::from_io)?;
    }
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| ApiError::internal(format!("no se pudo generar el token: {error}")))?;
    let token = hex::encode(bytes);
    fs::write(path, format!("{token}\n")).map_err(ApiError::from_io)?;
    Ok(token)
}
