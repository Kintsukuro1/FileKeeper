//! API local. Lectura abierta con Host validado; escritura con token local.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::Settings;
use crate::core::inventory::{DEFAULT_SKIP_DIRS, FileEntry, scan};
use crate::core::journal::{self, JournalError};
use crate::core::safe_ops::{ApplyResult, PlanProblem, SafeOpsError, apply_plan, undo_operation};
use crate::modules::downloads::organize::{
    OrganizeConfig, OrganizeError, OrganizePlan, keeper_map, plan_organize,
};

const INDEX_HTML: &str = include_str!("../frontend/index.html");
const APP_JS: &str = include_str!("../frontend/app.js");
const STYLE_CSS: &str = include_str!("../frontend/style.css");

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
        Self {
            status: StatusCode::BAD_REQUEST,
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
                    OrganizeError::Io { .. } | OrganizeError::Rules(_) => {
                        StatusCode::INTERNAL_SERVER_ERROR
                    }
                    OrganizeError::SafeOps(_) => unreachable!(),
                };
                Self::new(status, other.to_string())
            }
        }
    }
}

struct AppState {
    settings: Settings,
    organize: OrganizeConfig,
    token: String,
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

#[derive(Debug, Deserialize)]
struct OrganizeRequest {
    path: Option<String>,
    #[serde(default)]
    recursive: bool,
    #[serde(default = "default_true")]
    include_archive: bool,
    #[serde(default)]
    confirm: bool,
}

#[derive(Debug, Deserialize)]
struct OperationsQuery {
    limit: Option<u32>,
    status: Option<String>,
}

fn default_true() -> bool {
    true
}

pub fn build_app(settings: Settings) -> Result<Router, ApiError> {
    let organize = OrganizeConfig::from_settings(&settings, None)?;
    let token = load_or_create_token(&settings.data_dir.join("token"))?;
    let startup = journal::open_journal(&settings)?;
    drop(startup);

    let state = Arc::new(AppState {
        settings,
        organize,
        token,
    });

    Ok(Router::new()
        .route("/", get(index))
        .route("/static/app.js", get(app_js))
        .route("/static/style.css", get(style_css))
        .route("/health", get(health))
        .route("/api/settings", get(api_settings))
        .route("/api/operations", get(list_operations))
        .route("/api/operations/{id}", get(get_operation))
        .route("/api/review", get(review))
        .route("/api/organize/plan", post(organize_plan))
        .route("/api/organize/apply", post(organize_apply))
        .route("/api/operations/{id}/undo", post(operation_undo))
        .layer(middleware::from_fn(validate_host))
        .with_state(state))
}

pub async fn serve(settings: Settings, port: u16) -> Result<(), ApiError> {
    let token_path = settings.data_dir.join("token");
    let app = build_app(settings)?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|error| {
            ApiError::internal(format!("no se pudo abrir el puerto {port}: {error}"))
        })?;

    println!("FileKeeper en http://127.0.0.1:{port}");
    println!("Token local: {}", token_path.display());

    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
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

async fn api_settings(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "app": "FileKeeper",
        "downloads_root": state.organize.watch_root.to_string_lossy(),
        "destination_root": state.organize.destination_root.to_string_lossy(),
        "review_root": state.organize.review_root.to_string_lossy(),
        "data_dir": state.settings.data_dir.to_string_lossy(),
    }))
}

async fn list_operations(
    State(state): State<Arc<AppState>>,
    Query(query): Query<OperationsQuery>,
) -> Result<Json<Value>, ApiError> {
    let conn = journal::connect(&state.settings.db_path)?;
    let limit = query.limit.unwrap_or(50).clamp(1, 500) as usize;
    let operations = journal::list_operations(&conn, limit, query.status.as_deref())?;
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
    Ok(Json(payload))
}

async fn review(State(state): State<Arc<AppState>>) -> Result<Json<Value>, ApiError> {
    let root = &state.organize.review_root;
    let entries = if root.is_dir() {
        scan(root, DEFAULT_SKIP_DIRS).map_err(|error| ApiError::internal(error.to_string()))?
    } else {
        Vec::new()
    };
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
            json!({
                "folder": folder,
                "path": entry.path.to_string_lossy(),
                "size": entry.size,
            })
        })
        .collect();
    Ok(Json(json!({
        "root": root.to_string_lossy(),
        "files": files,
    })))
}

async fn organize_plan(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<OrganizeRequest>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let snapshot = plan_for(&state, &body)?;
    Ok(Json(plan_payload(&snapshot, &state.organize)))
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

    let snapshot = plan_for(&state, &body)?;
    if !snapshot.plan.ok() {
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

    let mut conn = journal::open_journal(&state.settings)?;
    let note = format!("api organize {}", state.organize.watch_root.display());
    let result = apply_plan(&mut conn, &snapshot.plan, "organize", Some(&note))?;
    Ok(Json(apply_json(&result)))
}

async fn operation_undo(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    AxumPath(operation_id): AxumPath<i64>,
) -> Result<Json<Value>, ApiError> {
    state.check_token(&headers)?;
    let conn = journal::open_journal(&state.settings)?;
    let result = undo_operation(&conn, operation_id, &state.organize.allowed_roots())?;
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
    let path = body
        .path
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| state.organize.watch_root.clone());
    let empty: Vec<FileEntry> = Vec::new();
    let archive = if body.include_archive {
        None
    } else {
        Some(empty.as_slice())
    };
    plan_organize(&path, &state.organize, body.recursive, archive, None).map_err(ApiError::from)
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

    json!({
        "root": config.watch_root.to_string_lossy(),
        "items": items,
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
        "errors": result.errors.iter().map(|(source, message)| json!({
            "source": source.to_string_lossy(),
            "message": message,
        })).collect::<Vec<_>>(),
    })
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
