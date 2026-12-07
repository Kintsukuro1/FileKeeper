//! Journal de operaciones en SQLite.
//!
//! `operations.status` describe la intención; `operation_items.status` describe
//! la realidad por archivo. La reconciliación al abrir nunca mueve archivos:
//! solo compara origen y destino en disco y anota lo que ya pasó.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::config::Settings;
use crate::core::hashing::sha256_file;

pub const SCHEMA_VERSION: i64 = 3;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS operations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('planned', 'applied', 'undone', 'failed')),
    created_at TEXT NOT NULL,
    applied_at TEXT,
    undone_at TEXT,
    note TEXT
);

CREATE TABLE IF NOT EXISTS operation_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    operation_id INTEGER NOT NULL REFERENCES operations(id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    destination TEXT,
    size INTEGER,
    sha256 TEXT,
    status TEXT NOT NULL,
    error TEXT
);

CREATE INDEX IF NOT EXISTS idx_operation_items_operation
    ON operation_items(operation_id);

CREATE TABLE IF NOT EXISTS scans (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    root TEXT NOT NULL,
    mode TEXT NOT NULL,
    status TEXT NOT NULL,
    started_at TEXT NOT NULL,
    finished_at TEXT,
    files INTEGER NOT NULL DEFAULT 0,
    bytes INTEGER NOT NULL DEFAULT 0,
    error TEXT
);

CREATE TABLE IF NOT EXISTS unpack_outputs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    operation_id INTEGER NOT NULL REFERENCES operations(id) ON DELETE CASCADE,
    archive_source TEXT NOT NULL,
    output_dir TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_unpack_outputs_operation
    ON unpack_outputs(operation_id);

CREATE TABLE IF NOT EXISTS unpack_files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    operation_id INTEGER NOT NULL REFERENCES operations(id) ON DELETE CASCADE,
    output_dir TEXT NOT NULL,
    relative_path TEXT NOT NULL,
    category TEXT NOT NULL,
    size INTEGER NOT NULL,
    reason TEXT NOT NULL,
    flags TEXT NOT NULL DEFAULT ''
);

CREATE INDEX IF NOT EXISTS idx_unpack_files_operation
    ON unpack_files(operation_id);
"#;

pub const OP_PLANNED: &str = "planned";
pub const OP_APPLIED: &str = "applied";
pub const OP_UNDONE: &str = "undone";
pub const OP_FAILED: &str = "failed";

pub const ITEM_PLANNED: &str = "planned";
pub const ITEM_APPLIED: &str = "applied";
pub const ITEM_DELETE_PENDING: &str = "delete_pending";
pub const ITEM_UNDONE: &str = "undone";
pub const ITEM_FAILED: &str = "failed";

const OPERATION_STATUSES: &[&str] = &[OP_PLANNED, OP_APPLIED, OP_UNDONE, OP_FAILED];
const ITEM_STATUSES: &[&str] = &[
    ITEM_PLANNED,
    ITEM_APPLIED,
    ITEM_DELETE_PENDING,
    ITEM_UNDONE,
    ITEM_FAILED,
];

#[derive(Debug, thiserror::Error)]
pub enum JournalError {
    #[error("base de datos: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("disco: {0}")]
    Io(#[from] std::io::Error),
    #[error("estado inválido: {0}")]
    InvalidStatus(String),
    #[error("No existe la operación {0}")]
    NotFound(i64),
    #[error("esquema de base incompatible: {0}")]
    Schema(String),
}

#[derive(Debug, Clone)]
pub struct NewItem {
    pub source: PathBuf,
    pub destination: Option<PathBuf>,
    pub size: Option<u64>,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Operation {
    pub id: i64,
    pub kind: String,
    pub status: String,
    pub created_at: String,
    pub applied_at: Option<String>,
    pub undone_at: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OperationItem {
    pub id: i64,
    pub operation_id: i64,
    pub source: PathBuf,
    pub destination: Option<PathBuf>,
    pub size: Option<u64>,
    pub sha256: Option<String>,
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UnpackOutput {
    pub operation_id: i64,
    pub archive_source: PathBuf,
    pub output_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct UnpackFile {
    pub operation_id: i64,
    pub output_dir: PathBuf,
    pub relative_path: PathBuf,
    pub category: String,
    pub size: u64,
    pub reason: String,
    pub flags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct NewUnpackFile {
    pub relative_path: PathBuf,
    pub category: String,
    pub size: u64,
    pub reason: String,
    pub flags: Vec<String>,
}

pub fn utc_now() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn connect(db_path: &Path) -> Result<Connection, JournalError> {
    if let Some(parent) = db_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(db_path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )?;
    Ok(conn)
}

pub fn init_db(conn: &Connection) -> Result<(), JournalError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > SCHEMA_VERSION {
        return Err(JournalError::Schema(format!(
            "la base usa la versión {version} y esta app entiende hasta {SCHEMA_VERSION}"
        )));
    }
    conn.execute_batch(SCHEMA)?;
    if version < SCHEMA_VERSION {
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
    }
    Ok(())
}

fn map_operation(row: &Row<'_>) -> rusqlite::Result<Operation> {
    Ok(Operation {
        id: row.get("id")?,
        kind: row.get("kind")?,
        status: row.get("status")?,
        created_at: row.get("created_at")?,
        applied_at: row.get("applied_at")?,
        undone_at: row.get("undone_at")?,
        note: row.get("note")?,
    })
}

fn map_item(row: &Row<'_>) -> rusqlite::Result<OperationItem> {
    let destination: Option<String> = row.get("destination")?;
    let size: Option<i64> = row.get("size")?;
    Ok(OperationItem {
        id: row.get("id")?,
        operation_id: row.get("operation_id")?,
        source: PathBuf::from(row.get::<_, String>("source")?),
        destination: destination.map(PathBuf::from),
        size: size.map(|value| value as u64),
        sha256: row.get("sha256")?,
        status: row.get("status")?,
        error: row.get("error")?,
    })
}

pub fn create_operation(
    conn: &mut Connection,
    kind: &str,
    items: &[NewItem],
    note: Option<&str>,
) -> Result<i64, JournalError> {
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO operations (kind, status, created_at, note)
         VALUES (?1, 'planned', ?2, ?3)",
        params![kind, utc_now(), note],
    )?;
    let operation_id = tx.last_insert_rowid();

    {
        let mut stmt = tx.prepare(
            "INSERT INTO operation_items
             (operation_id, source, destination, size, sha256, status)
             VALUES (?1, ?2, ?3, ?4, ?5, 'planned')",
        )?;
        for item in items {
            let destination = item
                .destination
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned());
            stmt.execute(params![
                operation_id,
                item.source.to_string_lossy().into_owned(),
                destination,
                item.size.map(|size| size as i64),
                item.sha256,
            ])?;
        }
    }

    tx.commit()?;
    Ok(operation_id)
}

pub fn get_operation(conn: &Connection, operation_id: i64) -> Result<Operation, JournalError> {
    conn.query_row(
        "SELECT * FROM operations WHERE id = ?1",
        [operation_id],
        map_operation,
    )
    .optional()?
    .ok_or(JournalError::NotFound(operation_id))
}

pub fn list_operations(
    conn: &Connection,
    limit: usize,
    offset: usize,
    status: Option<&str>,
) -> Result<Vec<Operation>, JournalError> {
    let mut operations = Vec::new();
    {
        let mut stmt = match status {
            Some(_) => conn.prepare(
                "SELECT * FROM operations WHERE status = ?1
                 ORDER BY id DESC LIMIT ?2 OFFSET ?3",
            )?,
            None => conn.prepare("SELECT * FROM operations ORDER BY id DESC LIMIT ?1 OFFSET ?2")?,
        };
        let mut rows = match status {
            Some(value) => {
                stmt.query_map(params![value, limit as i64, offset as i64], map_operation)?
            }
            None => stmt.query_map(params![limit as i64, offset as i64], map_operation)?,
        };
        for row in rows.by_ref() {
            operations.push(row?);
        }
    }
    Ok(operations)
}

pub fn list_items(
    conn: &Connection,
    operation_id: i64,
    status: Option<&str>,
) -> Result<Vec<OperationItem>, JournalError> {
    let mut items = Vec::new();
    {
        let mut stmt = match status {
            Some(_) => conn.prepare(
                "SELECT * FROM operation_items
                 WHERE operation_id = ?1 AND status = ?2 ORDER BY id",
            )?,
            None => {
                conn.prepare("SELECT * FROM operation_items WHERE operation_id = ?1 ORDER BY id")?
            }
        };
        let mut rows = match status {
            Some(value) => stmt.query_map(params![operation_id, value], map_item)?,
            None => stmt.query_map(params![operation_id], map_item)?,
        };
        for row in rows.by_ref() {
            items.push(row?);
        }
    }
    Ok(items)
}

pub fn add_unpack_output(
    conn: &Connection,
    operation_id: i64,
    archive_source: &Path,
    output_dir: &Path,
) -> Result<(), JournalError> {
    conn.execute(
        "INSERT INTO unpack_outputs (operation_id, archive_source, output_dir)
         VALUES (?1, ?2, ?3)",
        params![
            operation_id,
            archive_source.to_string_lossy(),
            output_dir.to_string_lossy()
        ],
    )?;
    Ok(())
}

pub fn delete_unpack_output(
    conn: &Connection,
    operation_id: i64,
    output_dir: &Path,
) -> Result<(), JournalError> {
    conn.execute(
        "DELETE FROM unpack_outputs WHERE operation_id = ?1 AND output_dir = ?2",
        params![operation_id, output_dir.to_string_lossy()],
    )?;
    Ok(())
}

pub fn list_unpack_outputs(
    conn: &Connection,
    operation_id: i64,
) -> Result<Vec<UnpackOutput>, JournalError> {
    let mut stmt = conn.prepare(
        "SELECT operation_id, archive_source, output_dir
         FROM unpack_outputs WHERE operation_id = ?1 ORDER BY id",
    )?;
    let mut rows = stmt.query_map(params![operation_id], |row| {
        Ok(UnpackOutput {
            operation_id: row.get("operation_id")?,
            archive_source: PathBuf::from(row.get::<_, String>("archive_source")?),
            output_dir: PathBuf::from(row.get::<_, String>("output_dir")?),
        })
    })?;
    let mut outputs = Vec::new();
    for row in rows.by_ref() {
        outputs.push(row?);
    }
    Ok(outputs)
}

pub fn add_unpack_files(
    conn: &mut Connection,
    operation_id: i64,
    output_dir: &Path,
    files: &[NewUnpackFile],
) -> Result<(), JournalError> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO unpack_files
             (operation_id, output_dir, relative_path, category, size, reason, flags)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for file in files {
            stmt.execute(params![
                operation_id,
                output_dir.to_string_lossy(),
                file.relative_path.to_string_lossy(),
                file.category,
                file.size as i64,
                file.reason,
                file.flags.join(","),
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn delete_unpack_files(
    conn: &Connection,
    operation_id: i64,
    output_dir: &Path,
) -> Result<(), JournalError> {
    conn.execute(
        "DELETE FROM unpack_files WHERE operation_id = ?1 AND output_dir = ?2",
        params![operation_id, output_dir.to_string_lossy()],
    )?;
    Ok(())
}

pub fn list_unpack_files(
    conn: &Connection,
    operation_id: i64,
) -> Result<Vec<UnpackFile>, JournalError> {
    let mut stmt = conn.prepare(
        "SELECT operation_id, output_dir, relative_path, category, size, reason, flags
         FROM unpack_files WHERE operation_id = ?1 ORDER BY id",
    )?;
    let mut rows = stmt.query_map(params![operation_id], |row| {
        let size: i64 = row.get("size")?;
        let flags: String = row.get("flags")?;
        Ok(UnpackFile {
            operation_id: row.get("operation_id")?,
            output_dir: PathBuf::from(row.get::<_, String>("output_dir")?),
            relative_path: PathBuf::from(row.get::<_, String>("relative_path")?),
            category: row.get("category")?,
            size: size as u64,
            reason: row.get("reason")?,
            flags: if flags.is_empty() {
                Vec::new()
            } else {
                flags.split(',').map(str::to_string).collect()
            },
        })
    })?;
    let mut files = Vec::new();
    for row in rows.by_ref() {
        files.push(row?);
    }
    Ok(files)
}

pub fn mark_item(
    conn: &Connection,
    item_id: i64,
    status: &str,
    destination: Option<&Path>,
    size: Option<u64>,
    sha256: Option<&str>,
    error: Option<&str>,
) -> Result<(), JournalError> {
    if !ITEM_STATUSES.contains(&status) {
        return Err(JournalError::InvalidStatus(status.to_string()));
    }
    let destination = destination.map(|path| path.to_string_lossy().into_owned());
    conn.execute(
        "UPDATE operation_items
         SET status = ?1,
             destination = COALESCE(?2, destination),
             size = COALESCE(?3, size),
             sha256 = COALESCE(?4, sha256),
             error = ?5
         WHERE id = ?6",
        params![
            status,
            destination,
            size.map(|value| value as i64),
            sha256,
            error,
            item_id,
        ],
    )?;
    Ok(())
}

pub fn set_item_destination(
    conn: &Connection,
    item_id: i64,
    destination: &Path,
) -> Result<(), JournalError> {
    conn.execute(
        "UPDATE operation_items SET destination = ?1 WHERE id = ?2",
        params![destination.to_string_lossy().into_owned(), item_id],
    )?;
    Ok(())
}

pub fn set_operation_status(
    conn: &Connection,
    operation_id: i64,
    status: &str,
    note: Option<&str>,
) -> Result<(), JournalError> {
    if !OPERATION_STATUSES.contains(&status) {
        return Err(JournalError::InvalidStatus(status.to_string()));
    }
    let now = utc_now();
    let applied_at = if status == OP_APPLIED {
        Some(now.clone())
    } else {
        None
    };
    let undone_at = if status == OP_UNDONE { Some(now) } else { None };
    conn.execute(
        "UPDATE operations
         SET status = ?1,
             applied_at = COALESCE(?2, applied_at),
             undone_at = COALESCE(?3, undone_at),
             note = COALESCE(?4, note)
         WHERE id = ?5",
        params![status, applied_at, undone_at, note, operation_id],
    )?;
    Ok(())
}

pub fn note_for(items: &[OperationItem]) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let applied = items
        .iter()
        .filter(|item| item.status == ITEM_APPLIED)
        .count();
    let pending = items
        .iter()
        .filter(|item| item.status == ITEM_DELETE_PENDING)
        .count();
    let failed = items
        .iter()
        .filter(|item| item.status == ITEM_FAILED)
        .count();

    let mut parts = vec![if applied == 1 {
        "1 aplicado".to_string()
    } else {
        format!("{applied} aplicados")
    }];
    if pending > 0 {
        parts.push(format!("{pending} con borrado pendiente"));
    }
    parts.push(if failed == 1 {
        "1 fallido".to_string()
    } else {
        format!("{failed} fallidos")
    });
    parts.push(format!("{} en total", items.len()));
    Some(parts.join(", "))
}

/// Anota lo que el disco ya decidió. Nunca mueve archivos.
pub fn reconcile(conn: &Connection) -> Result<Vec<i64>, JournalError> {
    let mut operation_ids = Vec::new();
    {
        let mut stmt =
            conn.prepare("SELECT id FROM operations WHERE status = 'planned' ORDER BY id")?;
        let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
        for row in rows {
            operation_ids.push(row?);
        }
    }

    let mut touched = Vec::new();
    for operation_id in operation_ids {
        for item in list_items(conn, operation_id, Some(ITEM_PLANNED))? {
            let source_exists = fs::symlink_metadata(&item.source).is_ok();
            let destination_exists = item
                .destination
                .as_ref()
                .is_some_and(|destination| fs::symlink_metadata(destination).is_ok());

            if destination_exists && !source_exists {
                let destination = item.destination.as_ref().expect("destino existente");
                if matches_recorded(destination, item.sha256.as_deref()) {
                    mark_item(conn, item.id, ITEM_APPLIED, None, None, None, None)?;
                } else {
                    mark_item(
                        conn,
                        item.id,
                        ITEM_FAILED,
                        None,
                        None,
                        None,
                        Some("el destino no coincide con el hash registrado"),
                    )?;
                }
            } else if source_exists && destination_exists {
                let destination = item.destination.as_ref().expect("destino existente");
                if same_content(&item.source, destination, item.sha256.as_deref()) {
                    mark_item(
                        conn,
                        item.id,
                        ITEM_DELETE_PENDING,
                        None,
                        None,
                        None,
                        Some("copia verificada: faltó borrar el origen"),
                    )?;
                } else {
                    mark_item(
                        conn,
                        item.id,
                        ITEM_FAILED,
                        None,
                        None,
                        None,
                        Some("ambigüedad: origen y destino existen y no coinciden"),
                    )?;
                }
            } else if source_exists {
                mark_item(
                    conn,
                    item.id,
                    ITEM_FAILED,
                    None,
                    None,
                    None,
                    Some("interrumpida: no se aplicó"),
                )?;
            } else if item.source.parent().is_some_and(|parent| parent.is_dir()) {
                mark_item(
                    conn,
                    item.id,
                    ITEM_FAILED,
                    None,
                    None,
                    None,
                    Some("interrumpida: no existen ni el origen ni el destino"),
                )?;
            }
            // Sin origen, sin destino y sin carpeta de origen: queda `planned`.
        }

        let items = list_items(conn, operation_id, None)?;
        let unresolved = items
            .iter()
            .filter(|item| item.status == ITEM_PLANNED)
            .count();
        let applied = items
            .iter()
            .filter(|item| item.status == ITEM_APPLIED || item.status == ITEM_DELETE_PENDING)
            .count();

        if unresolved > 0 {
            set_operation_status(
                conn,
                operation_id,
                OP_PLANNED,
                Some(&format!(
                    "reconciliación pendiente: {unresolved} items sin resolver"
                )),
            )?;
        } else if applied > 0 {
            let pending = items
                .iter()
                .filter(|item| item.status == ITEM_DELETE_PENDING)
                .count();
            let detail = if pending > 0 {
                format!(", {pending} con borrado pendiente")
            } else {
                String::new()
            };
            set_operation_status(
                conn,
                operation_id,
                OP_APPLIED,
                Some(&format!(
                    "reconciliada al arrancar: {applied} de {} aplicados{detail}",
                    items.len()
                )),
            )?;
        } else {
            set_operation_status(
                conn,
                operation_id,
                OP_FAILED,
                Some(&format!(
                    "reconciliada al arrancar: nada aplicado ({} items)",
                    items.len()
                )),
            )?;
        }
        touched.push(operation_id);
    }

    Ok(touched)
}

fn matches_recorded(path: &Path, expected: Option<&str>) -> bool {
    match expected {
        None => true,
        Some(expected) => sha256_file(path)
            .map(|result| result.sha256 == expected)
            .unwrap_or(false),
    }
}

/// Compara por tamaño y SHA-256; si hay hash registrado, también debe coincidir.
pub fn same_content(left: &Path, right: &Path, expected: Option<&str>) -> bool {
    let Ok(left_hash) = sha256_file(left) else {
        return false;
    };
    let Ok(right_hash) = sha256_file(right) else {
        return false;
    };
    if left_hash.size != right_hash.size || left_hash.sha256 != right_hash.sha256 {
        return false;
    }
    match expected {
        Some(expected) => left_hash.sha256 == expected,
        None => true,
    }
}

pub fn open_journal(settings: &Settings) -> Result<Connection, JournalError> {
    let conn = connect(&settings.db_path)?;
    init_db(&conn)?;
    reconcile(&conn)?;
    Ok(conn)
}

/// Copia consistente de la base para backup/restore.
pub fn backup(conn: &Connection, destination: &Path) -> Result<(), JournalError> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    conn.execute("VACUUM INTO ?1", params![destination.to_string_lossy()])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn test_conn(dir: &Path) -> Connection {
        let conn = connect(&dir.join("journal.db")).unwrap();
        init_db(&conn).unwrap();
        conn
    }

    fn item(source: PathBuf) -> NewItem {
        NewItem {
            source,
            destination: None,
            size: None,
            sha256: None,
        }
    }

    #[test]
    fn crea_operacion_y_items_planned() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let source = dir.path().join("origen.txt");

        let operation_id = create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source: source.clone(),
                destination: Some(dir.path().join("destino.txt")),
                size: Some(3),
                sha256: Some("abc".into()),
            }],
            Some("prueba"),
        )
        .unwrap();

        let operation = get_operation(&conn, operation_id).unwrap();
        let items = list_items(&conn, operation_id, None).unwrap();

        assert_eq!(operation.status, OP_PLANNED);
        assert_eq!(operation.note.as_deref(), Some("prueba"));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].source, source);
        assert_eq!(items[0].status, ITEM_PLANNED);
        assert_eq!(items[0].size, Some(3));
    }

    #[test]
    fn marca_item_y_limpia_el_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id =
            create_operation(&mut conn, "move", &[item(dir.path().join("a.txt"))], None).unwrap();
        let item_id = list_items(&conn, operation_id, None).unwrap()[0].id;

        mark_item(
            &conn,
            item_id,
            ITEM_FAILED,
            None,
            None,
            None,
            Some("bloqueado"),
        )
        .unwrap();
        assert_eq!(
            list_items(&conn, operation_id, None).unwrap()[0]
                .error
                .as_deref(),
            Some("bloqueado")
        );

        mark_item(
            &conn,
            item_id,
            ITEM_APPLIED,
            None,
            Some(10),
            Some("def"),
            None,
        )
        .unwrap();
        let item = &list_items(&conn, operation_id, None).unwrap()[0];

        assert_eq!(item.status, ITEM_APPLIED);
        assert_eq!(item.size, Some(10));
        assert_eq!(item.sha256.as_deref(), Some("def"));
        assert!(item.error.is_none());
    }

    #[test]
    fn rechaza_estado_invalido() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id =
            create_operation(&mut conn, "move", &[item(dir.path().join("a.txt"))], None).unwrap();
        let item_id = list_items(&conn, operation_id, None).unwrap()[0].id;

        let error = mark_item(&conn, item_id, "inventado", None, None, None, None).unwrap_err();

        assert!(matches!(error, JournalError::InvalidStatus(_)));
    }

    #[test]
    fn conserva_timestamps_al_cambiar_estado() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id = create_operation(&mut conn, "move", &[], None).unwrap();

        set_operation_status(&conn, operation_id, OP_APPLIED, Some("ok")).unwrap();
        let operation = get_operation(&conn, operation_id).unwrap();
        assert_eq!(operation.status, OP_APPLIED);
        assert!(operation.applied_at.is_some());
        assert_eq!(operation.note.as_deref(), Some("ok"));

        set_operation_status(&conn, operation_id, OP_UNDONE, None).unwrap();
        let operation = get_operation(&conn, operation_id).unwrap();
        assert_eq!(operation.status, OP_UNDONE);
        assert!(operation.undone_at.is_some());
        assert!(operation.applied_at.is_some());
    }

    #[test]
    fn operacion_inexistente() {
        let dir = tempfile::tempdir().unwrap();
        let conn = test_conn(dir.path());

        let error = get_operation(&conn, 99).unwrap_err();

        assert!(matches!(error, JournalError::NotFound(99)));
    }

    #[test]
    fn reconcilia_lo_que_ya_se_movio() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let destination = dir.path().join("destino.txt");
        fs::write(&destination, "x").unwrap();
        let operation_id = create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source: dir.path().join("origen.txt"),
                destination: Some(destination.clone()),
                size: Some(1),
                sha256: None,
            }],
            None,
        )
        .unwrap();

        let touched = reconcile(&conn).unwrap();

        assert_eq!(touched, vec![operation_id]);
        let item = &list_items(&conn, operation_id, None).unwrap()[0];
        assert_eq!(item.status, ITEM_APPLIED);
        let operation = get_operation(&conn, operation_id).unwrap();
        assert_eq!(operation.status, OP_APPLIED);
        assert!(operation.note.unwrap().contains("1 de 1"));
    }

    #[test]
    fn reconcilia_lo_que_nunca_se_movio() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let source = dir.path().join("origen.txt");
        fs::write(&source, "x").unwrap();
        let operation_id = create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source: source.clone(),
                destination: Some(dir.path().join("destino.txt")),
                size: Some(1),
                sha256: None,
            }],
            None,
        )
        .unwrap();

        reconcile(&conn).unwrap();

        let item = &list_items(&conn, operation_id, None).unwrap()[0];
        assert_eq!(item.status, ITEM_FAILED);
        assert!(item.error.as_deref().unwrap().contains("no se aplicó"));
        assert!(source.exists());
        assert_eq!(
            get_operation(&conn, operation_id).unwrap().status,
            OP_FAILED
        );
    }

    #[test]
    fn reconcilia_ambiguedad() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let source = dir.path().join("origen.txt");
        let destination = dir.path().join("destino.txt");
        fs::write(&source, "uno").unwrap();
        fs::write(&destination, "dos").unwrap();
        let operation_id = create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source,
                destination: Some(destination),
                size: None,
                sha256: None,
            }],
            None,
        )
        .unwrap();

        reconcile(&conn).unwrap();

        let item = &list_items(&conn, operation_id, None).unwrap()[0];
        assert_eq!(item.status, ITEM_FAILED);
        assert!(item.error.as_deref().unwrap().contains("existen"));
    }

    #[test]
    fn reconcilia_copia_pendiente() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let source = dir.path().join("origen.txt");
        let destination = dir.path().join("destino.txt");
        fs::write(&source, "igual").unwrap();
        fs::write(&destination, "igual").unwrap();
        let operation_id = create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source,
                destination: Some(destination),
                size: None,
                sha256: None,
            }],
            None,
        )
        .unwrap();

        reconcile(&conn).unwrap();

        let item = &list_items(&conn, operation_id, None).unwrap()[0];
        assert_eq!(item.status, ITEM_DELETE_PENDING);
        assert_eq!(
            get_operation(&conn, operation_id).unwrap().status,
            OP_APPLIED
        );
    }

    #[test]
    fn reconciliar_no_marca_copia_si_el_hash_no_coincide() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let source = dir.path().join("origen.txt");
        let destination = dir.path().join("destino.txt");
        fs::write(&source, "igual").unwrap();
        fs::write(&destination, "igual").unwrap();
        let operation_id = create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source,
                destination: Some(destination),
                size: None,
                sha256: Some("hash-de-otro-archivo".into()),
            }],
            None,
        )
        .unwrap();

        reconcile(&conn).unwrap();

        let item = &list_items(&conn, operation_id, None).unwrap()[0];
        assert_eq!(item.status, ITEM_FAILED);
        assert!(item.error.as_deref().unwrap().contains("no coinciden"));
    }

    #[test]
    fn reconciliar_deja_pendiente_si_no_esta_ni_el_origen_ni_el_destino() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id = create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source: dir.path().join("volumen-desconectado").join("a.txt"),
                destination: Some(dir.path().join("destino.txt")),
                size: None,
                sha256: None,
            }],
            None,
        )
        .unwrap();

        reconcile(&conn).unwrap();

        let item = &list_items(&conn, operation_id, None).unwrap()[0];
        assert_eq!(item.status, ITEM_PLANNED);
        let operation = get_operation(&conn, operation_id).unwrap();
        assert_eq!(operation.status, OP_PLANNED);
        assert!(operation.note.unwrap().contains("pendiente"));
    }

    #[test]
    fn reconciliar_no_toca_operaciones_aplicadas() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id =
            create_operation(&mut conn, "move", &[item(dir.path().join("a.txt"))], None).unwrap();
        set_operation_status(&conn, operation_id, OP_APPLIED, None).unwrap();

        let touched = reconcile(&conn).unwrap();

        assert!(touched.is_empty());
    }

    #[test]
    fn registra_y_lista_el_contenido_extraido() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id = create_operation(&mut conn, "organize", &[], None).unwrap();
        let output = dir.path().join("extraido");
        add_unpack_output(
            &conn,
            operation_id,
            &dir.path().join("paquete.zip"),
            &output,
        )
        .unwrap();
        add_unpack_files(
            &mut conn,
            operation_id,
            &output,
            &[
                NewUnpackFile {
                    relative_path: PathBuf::from("docs/a.txt"),
                    category: "documentos".into(),
                    size: 4,
                    reason: "extensión .txt".into(),
                    flags: Vec::new(),
                },
                NewUnpackFile {
                    relative_path: PathBuf::from("run.exe"),
                    category: "ejecutables".into(),
                    size: 3,
                    reason: "extensión .exe".into(),
                    flags: vec!["ejecutable".into()],
                },
            ],
        )
        .unwrap();

        let files = list_unpack_files(&conn, operation_id).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].relative_path, PathBuf::from("docs/a.txt"));
        assert_eq!(files[0].category, "documentos");
        assert_eq!(files[1].flags, vec!["ejecutable".to_string()]);
        assert_eq!(files.iter().map(|file| file.size).sum::<u64>(), 7);

        delete_unpack_files(&conn, operation_id, &output).unwrap();
        assert!(list_unpack_files(&conn, operation_id).unwrap().is_empty());
    }

    #[test]
    fn agrega_la_tabla_de_contenido_a_una_base_v2() {
        let dir = tempfile::tempdir().unwrap();
        let conn = connect(&dir.path().join("v2.db")).unwrap();
        conn.execute_batch("PRAGMA user_version = 2;").unwrap();

        init_db(&conn).unwrap();

        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        let table: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'unpack_files'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(table, 1);
    }

    #[test]
    fn open_journal_crea_y_reconcilia() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            data_dir: dir.path().to_path_buf(),
            db_path: dir.path().join("filekeeper.db"),
            downloads_root: dir.path().to_path_buf(),
            destination_root: None,
            review_root: None,
            rules_path: dir.path().join("rules.yaml"),
            recursive: false,
            stable_seconds: 3,
            duplicate_policy: Default::default(),
            suspicious_policy: Default::default(),
            unpack_archives: false,
            settings_path: dir.path().join("settings.json"),
        };
        let destination = dir.path().join("destino.txt");
        fs::write(&destination, "x").unwrap();

        let mut previous = connect(&settings.db_path).unwrap();
        init_db(&previous).unwrap();
        let operation_id = create_operation(
            &mut previous,
            "move",
            &[NewItem {
                source: dir.path().join("origen.txt"),
                destination: Some(destination),
                size: None,
                sha256: None,
            }],
            None,
        )
        .unwrap();
        previous.close().unwrap();

        let conn = open_journal(&settings).unwrap();

        assert_eq!(
            get_operation(&conn, operation_id).unwrap().status,
            OP_APPLIED
        );
    }

    #[test]
    fn nota_resume_items() {
        let dir = tempfile::tempdir().unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id = create_operation(
            &mut conn,
            "move",
            &[
                item(dir.path().join("a.txt")),
                item(dir.path().join("b.txt")),
            ],
            None,
        )
        .unwrap();
        let items = list_items(&conn, operation_id, None).unwrap();

        assert_eq!(
            note_for(&items).unwrap(),
            "0 aplicados, 0 fallidos, 2 en total"
        );
    }
}
