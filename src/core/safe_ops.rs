//! Planificar, aplicar y deshacer movimientos. Única puerta de escritura.
//!
//! Reglas: raíces allowlisted, sin links, sin sobrescribir, copia verificada
//! entre volúmenes y journal escrito antes de tocar el disco.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use crate::core::archive;
use crate::core::hashing::sha256_file;
use crate::core::inventory::{is_link_like, scan};
use crate::core::journal::{self, NewItem, OperationItem};
use crate::core::rules::{self, Rules};

pub const MAX_COLLISION_SUFFIX: u32 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Move,
    Copy,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Move => "move",
            Action::Copy => "copy",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MoveRequest {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PlanProblem {
    pub source: PathBuf,
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct PlanItem {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub size: u64,
    pub mtime: SystemTime,
    pub action: Action,
    pub sha256: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub items: Vec<PlanItem>,
    pub problems: Vec<PlanProblem>,
    pub allowed_roots: Vec<PathBuf>,
    /// Reglas para clasificar el contenido extraído. `None` significa que el
    /// plan no viene del organizador y no debe extraer archivos.
    pub rules: Option<Rules>,
    /// Raíz de revisión para mover archivos rechazados. `None` deja el archivo
    /// en su origen y marca el item como fallido.
    pub review_root: Option<PathBuf>,
}

impl Plan {
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }

    pub fn total_bytes(&self) -> u64 {
        self.items.iter().map(|item| item.size).sum()
    }

    pub fn copied_bytes(&self) -> u64 {
        self.items
            .iter()
            .filter(|item| item.action == Action::Copy)
            .map(|item| item.size)
            .sum()
    }
}

#[derive(Debug, Clone)]
pub struct ApplyResult {
    pub operation_id: i64,
    pub applied: usize,
    pub failed: usize,
    pub pending_delete: usize,
    pub cancelled: bool,
    pub errors: Vec<(PathBuf, String)>,
}

#[derive(Debug, Clone)]
pub struct UndoResult {
    pub operation_id: i64,
    pub undone: usize,
    pub failed: usize,
    pub errors: Vec<(PathBuf, String)>,
}

#[derive(Debug, thiserror::Error)]
pub enum SafeOpsError {
    #[error("el plan tiene problemas y no se aplicó nada")]
    PlanRejected(Vec<PlanProblem>),
    #[error("el plan está vacío: no hay nada que aplicar")]
    EmptyPlan,
    #[error("{0}")]
    Rule(String),
    #[error("disco: {0}")]
    Io(#[from] io::Error),
    #[error("journal: {0}")]
    Journal(#[from] journal::JournalError),
    #[error("copia verificada en {destination} pero el origen sigue en {origin}: {detail}")]
    PendingDelete {
        origin: PathBuf,
        destination: PathBuf,
        sha256: String,
        size: u64,
        detail: String,
    },
}

pub fn canonical_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    roots
        .iter()
        .map(|root| canonicalize_lenient(root).unwrap_or_else(|| absolute(root)))
        .collect()
}

pub fn is_within(path: &Path, roots: &[PathBuf]) -> bool {
    let target = norm(path);
    roots.iter().any(|root| {
        let base = norm(root);
        let base = base.trim_end_matches('\\');
        target == base || target.starts_with(&format!("{base}\\"))
    })
}

pub fn plan_moves(
    requests: &[MoveRequest],
    allowed_roots: &[PathBuf],
    hash_sources: bool,
) -> Result<Plan, SafeOpsError> {
    let roots = canonical_roots(allowed_roots);
    let mut items = Vec::new();
    let mut problems = Vec::new();
    let mut taken = HashSet::new();

    for request in requests {
        let source = absolute(&request.source);
        if let Some(problem) = check_source(&source, &roots) {
            problems.push(problem);
            continue;
        }
        let resolved = match fs::canonicalize(&source) {
            Ok(path) => path,
            Err(error) => {
                problems.push(problem(&source, "sin_metadata", error.to_string()));
                continue;
            }
        };
        let metadata = match fs::metadata(&resolved) {
            Ok(metadata) => metadata,
            Err(error) => {
                problems.push(problem(&source, "sin_metadata", error.to_string()));
                continue;
            }
        };

        let destination = absolute(&request.destination);
        if let Some(problem) = check_destination(&destination, &roots) {
            problems.push(problem);
            continue;
        }
        let destination_key = fs::canonicalize(&destination).unwrap_or_else(|_| {
            destination
                .parent()
                .and_then(|parent| fs::canonicalize(parent).ok())
                .map(|parent| parent.join(destination.file_name().unwrap_or_default()))
                .unwrap_or_else(|| absolute(&destination))
        });
        if norm(&destination_key) == norm(&resolved) {
            problems.push(problem(
                &source,
                "mismo_archivo",
                "El origen y el destino son el mismo archivo".into(),
            ));
            continue;
        }

        let mut warnings = Vec::new();
        let digest = match &request.sha256 {
            Some(value) => Some(value.clone()),
            None if hash_sources => match sha256_file(&resolved) {
                Ok(result) => {
                    if !result.stable {
                        warnings.push("el archivo cambió mientras se calculaba el hash".into());
                    }
                    Some(result.sha256)
                }
                Err(error) => {
                    problems.push(problem(&source, "hash_fallido", error.to_string()));
                    continue;
                }
            },
            None => None,
        };

        let requested_destination = destination.clone();
        let destination = free_destination(&destination, &mut taken)?;
        if destination != requested_destination {
            warnings.push("el destino ya existía: se agregó un sufijo".into());
        }
        let action = if same_drive(&resolved, destination.parent().unwrap_or(&destination)) {
            Action::Move
        } else {
            Action::Copy
        };
        if action == Action::Copy {
            warnings.push(
                "el destino está en otro volumen: se copia, se verifica el hash y recién entonces se borra el origen"
                    .into(),
            );
        }

        items.push(PlanItem {
            source,
            destination,
            size: metadata.len(),
            mtime: metadata.modified().unwrap_or(UNIX_EPOCH),
            action,
            sha256: digest,
            warnings,
        });
    }

    Ok(Plan {
        items,
        problems,
        allowed_roots: roots,
        rules: None,
        review_root: None,
    })
}

pub fn apply_plan(
    conn: &mut Connection,
    plan: &Plan,
    kind: &str,
    note: Option<&str>,
) -> Result<ApplyResult, SafeOpsError> {
    apply_plan_with_progress(conn, plan, kind, note, None, None, false)
}

pub fn apply_plan_with_progress(
    conn: &mut Connection,
    plan: &Plan,
    kind: &str,
    note: Option<&str>,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(u64, u64)>,
    unpack_archives: bool,
) -> Result<ApplyResult, SafeOpsError> {
    if !plan.problems.is_empty() {
        return Err(SafeOpsError::PlanRejected(plan.problems.clone()));
    }
    if plan.items.is_empty() {
        return Err(SafeOpsError::EmptyPlan);
    }

    let new_items: Vec<NewItem> = plan
        .items
        .iter()
        .map(|item| NewItem {
            source: item.source.clone(),
            destination: Some(item.destination.clone()),
            size: Some(item.size),
            sha256: item.sha256.clone(),
        })
        .collect();
    let operation_id = journal::create_operation(conn, kind, &new_items, note)?;
    let records = journal::list_items(conn, operation_id, None)?;
    if records.len() != plan.items.len() {
        return Err(SafeOpsError::Rule(format!(
            "el journal creó {} items para un plan de {}",
            records.len(),
            plan.items.len()
        )));
    }

    let mut errors = Vec::new();
    let mut applied = 0;
    let mut pending_delete = 0;
    let mut cancelled = false;
    let total = plan.items.len() as u64;
    if let Some(progress) = progress {
        progress(0, total);
    }

    for (index, (plan_item, record)) in plan.items.iter().zip(records.iter()).enumerate() {
        if cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            cancelled = true;
            for (remaining, remaining_record) in plan.items.iter().zip(records.iter()).skip(index) {
                let message = "cancelado por el usuario".to_string();
                journal::mark_item(
                    conn,
                    remaining_record.id,
                    journal::ITEM_FAILED,
                    None,
                    None,
                    None,
                    Some(&message),
                )?;
                errors.push((remaining.source.clone(), message));
            }
            break;
        }
        let mut unpack_output = None;
        if unpack_archives && archive::is_supported_archive(&plan_item.source) {
            let output = unpack_destination(&plan_item.destination);
            match archive::extract_archive(&plan_item.source, &output) {
                Ok(_) => {
                    let registered = match plan.rules.as_ref() {
                        Some(rules) => register_extraction(
                            conn,
                            operation_id,
                            &plan_item.source,
                            &output,
                            rules,
                        ),
                        None => Err(SafeOpsError::Rule(
                            "el plan no tiene reglas para clasificar la extracción".into(),
                        )),
                    };
                    match registered {
                        Ok(()) => unpack_output = Some(output),
                        Err(error) => {
                            let _ = fs::remove_dir_all(&output);
                            let _ = journal::delete_unpack_output(conn, operation_id, &output);
                            let _ = journal::delete_unpack_files(conn, operation_id, &output);
                            let message = format!("no se pudo registrar la extracción: {error}");
                            journal::mark_item(
                                conn,
                                record.id,
                                journal::ITEM_FAILED,
                                None,
                                None,
                                None,
                                Some(&message),
                            )?;
                            errors.push((plan_item.source.clone(), message));
                            if let Some(progress) = progress {
                                progress((index + 1) as u64, total);
                            }
                            continue;
                        }
                    }
                }
                Err(error) => {
                    let message = format!("Archivo rechazado: {error}");
                    let review_destination = plan.review_root.as_ref().map(|root| {
                        let folder = if matches!(&error, archive::ArchiveError::UnsafeEntry(_)) {
                            "Sospechosos"
                        } else {
                            "Errores"
                        };
                        let name = plan_item
                            .source
                            .file_name()
                            .map(|name| name.to_os_string())
                            .unwrap_or_else(|| "archivo".into());
                        root.join(folder).join(name)
                    });
                    let Some(review_destination) = review_destination else {
                        journal::mark_item(
                            conn,
                            record.id,
                            journal::ITEM_FAILED,
                            None,
                            None,
                            None,
                            Some(&message),
                        )?;
                        errors.push((plan_item.source.clone(), message));
                        if let Some(progress) = progress {
                            progress((index + 1) as u64, total);
                        }
                        continue;
                    };
                    let mut review_item = plan_item.clone();
                    review_item.destination = review_destination;
                    review_item.sha256 = None;
                    match apply_item(conn, &review_item, record, &plan.allowed_roots) {
                        Ok(()) => {
                            journal::mark_item(
                                conn,
                                record.id,
                                journal::ITEM_APPLIED,
                                None,
                                None,
                                None,
                                Some(&message),
                            )?;
                            applied += 1;
                        }
                        Err(review_error) => {
                            let message =
                                format!("{message}; no se pudo mover a revisión: {review_error}");
                            journal::mark_item(
                                conn,
                                record.id,
                                journal::ITEM_FAILED,
                                None,
                                None,
                                None,
                                Some(&message),
                            )?;
                            errors.push((plan_item.source.clone(), message));
                            if let Some(progress) = progress {
                                progress((index + 1) as u64, total);
                            }
                            continue;
                        }
                    }
                    errors.push((plan_item.source.clone(), message));
                    if let Some(progress) = progress {
                        progress((index + 1) as u64, total);
                    }
                    continue;
                }
            }
        }
        match apply_item(conn, plan_item, record, &plan.allowed_roots) {
            Ok(()) => applied += 1,
            Err(SafeOpsError::PendingDelete {
                origin,
                destination,
                sha256,
                size,
                detail,
            }) => {
                let message = format!(
                    "PendingDeleteError: copia verificada en {} pero el origen sigue en {} ({detail})",
                    destination.display(),
                    origin.display()
                );
                journal::mark_item(
                    conn,
                    record.id,
                    journal::ITEM_DELETE_PENDING,
                    Some(&destination),
                    Some(size),
                    Some(&sha256),
                    Some(&message),
                )?;
                pending_delete += 1;
                errors.push((origin, message));
            }
            Err(error) => {
                if let Some(output) = unpack_output.take() {
                    let _ = fs::remove_dir_all(&output);
                    let _ = journal::delete_unpack_output(conn, operation_id, &output);
                    let _ = journal::delete_unpack_files(conn, operation_id, &output);
                }
                let message = error.to_string();
                journal::mark_item(
                    conn,
                    record.id,
                    journal::ITEM_FAILED,
                    None,
                    None,
                    None,
                    Some(&message),
                )?;
                errors.push((plan_item.source.clone(), message));
            }
        }
        if let Some(progress) = progress {
            progress((index + 1) as u64, total);
        }
    }

    let failed = plan.items.len() - applied - pending_delete;
    let summary = journal::note_for(&journal::list_items(conn, operation_id, None)?);
    let final_note = match (note, summary) {
        (Some(note), Some(summary)) => Some(format!("{note} | {summary}")),
        (Some(note), None) => Some(note.to_string()),
        (None, summary) => summary,
    };
    journal::set_operation_status(
        conn,
        operation_id,
        if applied > 0 || pending_delete > 0 {
            journal::OP_APPLIED
        } else {
            journal::OP_FAILED
        },
        final_note.as_deref(),
    )?;

    Ok(ApplyResult {
        operation_id,
        applied,
        failed,
        pending_delete,
        cancelled,
        errors,
    })
}

fn register_extraction(
    conn: &mut Connection,
    operation_id: i64,
    archive: &Path,
    output: &Path,
    rules: &Rules,
) -> Result<(), SafeOpsError> {
    let output = fs::canonicalize(output).unwrap_or_else(|_| absolute(output));
    journal::add_unpack_output(conn, operation_id, archive, &output)?;
    let entries = scan(&output, &[])
        .map_err(|error| SafeOpsError::Rule(format!("no se pudo leer la extracción: {error}")))?;
    let files = entries
        .into_iter()
        .map(|entry| {
            let relative = entry
                .path
                .strip_prefix(&output)
                .unwrap_or(&entry.path)
                .to_path_buf();
            let (category, reason, flags) = match &entry.error {
                Some(error) => (
                    "error".to_string(),
                    format!("no se pudo leer: {error}"),
                    Vec::new(),
                ),
                None => {
                    let classification = rules::classify(&entry.path, rules);
                    (
                        classification.category,
                        classification.reason,
                        classification
                            .flags
                            .iter()
                            .map(|flag| flag.as_str().to_string())
                            .collect(),
                    )
                }
            };
            journal::NewUnpackFile {
                relative_path: relative,
                category,
                size: entry.size,
                reason,
                flags,
            }
        })
        .collect::<Vec<_>>();
    journal::add_unpack_files(conn, operation_id, &output, &files)?;
    Ok(())
}

pub fn undo_operation(
    conn: &Connection,
    operation_id: i64,
    allowed_roots: &[PathBuf],
) -> Result<UndoResult, SafeOpsError> {
    let operation = journal::get_operation(conn, operation_id)?;
    if operation.status == journal::OP_UNDONE {
        return Ok(UndoResult {
            operation_id,
            undone: 0,
            failed: 0,
            errors: Vec::new(),
        });
    }

    let roots = canonical_roots(allowed_roots);
    let items = journal::list_items(conn, operation_id, None)?;
    let pending: Vec<&OperationItem> = items
        .iter()
        .filter(|item| {
            item.status == journal::ITEM_APPLIED || item.status == journal::ITEM_DELETE_PENDING
        })
        .collect();

    let mut errors = Vec::new();
    let mut undone = 0;
    for item in &pending {
        let outcome = if item.status == journal::ITEM_DELETE_PENDING {
            undo_pending_delete(conn, item, &roots)
        } else {
            undo_item(conn, item, &roots).map(|()| true)
        };
        match outcome {
            Ok(true) => undone += 1,
            Ok(false) => {}
            Err(error) => {
                let message = error.to_string();
                journal::mark_item(
                    conn,
                    item.id,
                    &item.status,
                    None,
                    None,
                    None,
                    Some(&message),
                )?;
                errors.push((item.source.clone(), message));
            }
        }
    }

    let after = journal::list_items(conn, operation_id, None)?;
    let remaining: Vec<&OperationItem> = after
        .iter()
        .filter(|item| {
            item.status == journal::ITEM_APPLIED || item.status == journal::ITEM_DELETE_PENDING
        })
        .collect();
    let kept = pending
        .iter()
        .filter(|item| item.status == journal::ITEM_DELETE_PENDING)
        .count();

    if undone > 0 && remaining.is_empty() {
        for output in journal::list_unpack_outputs(conn, operation_id)? {
            if !is_within(&output.output_dir, &roots) {
                errors.push((
                    output.output_dir.clone(),
                    "la carpeta extraída quedó fuera de las raíces permitidas".into(),
                ));
                continue;
            }
            if output.output_dir.exists()
                && let Err(error) = fs::remove_dir_all(&output.output_dir)
            {
                errors.push((
                    output.output_dir,
                    format!("no se pudo borrar la extracción: {error}"),
                ));
            }
        }
        let mut text = format!("deshecha: {undone} de {} items", pending.len());
        if kept > 0 {
            text.push_str(&format!("; {kept} copia(s) conservada(s) en el destino"));
        }
        journal::set_operation_status(conn, operation_id, journal::OP_UNDONE, Some(&text))?;
    } else if undone > 0 {
        journal::set_operation_status(
            conn,
            operation_id,
            journal::OP_APPLIED,
            Some(&format!(
                "deshecho parcial: {} items siguen aplicados",
                remaining.len()
            )),
        )?;
    }

    Ok(UndoResult {
        operation_id,
        undone,
        failed: errors.len(),
        errors,
    })
}

fn apply_item(
    conn: &Connection,
    plan_item: &PlanItem,
    record: &OperationItem,
    roots: &[PathBuf],
) -> Result<(), SafeOpsError> {
    let source = &plan_item.source;
    if is_link_like(source) {
        return Err(SafeOpsError::Rule("el origen se volvió un link".into()));
    }
    if !source.exists() {
        return Err(SafeOpsError::Rule(
            "el origen desapareció antes de moverlo".into(),
        ));
    }
    if !source.is_file() {
        return Err(SafeOpsError::Rule("el origen ya no es un archivo".into()));
    }
    let resolved = fs::canonicalize(source)?;
    if !is_within(&resolved, roots) {
        return Err(SafeOpsError::Rule(
            "el origen se resolvió fuera de las raíces permitidas".into(),
        ));
    }

    let mut destination = plan_item.destination.clone();
    if lexists(&destination) || destination.is_dir() {
        destination = free_destination(&destination, &mut HashSet::new())?;
    }
    journal::set_item_destination(conn, record.id, &destination)?;

    let parent = destination
        .parent()
        .ok_or_else(|| SafeOpsError::Rule("el destino no tiene carpeta padre".into()))?;
    let canonical_parent = canonicalize_lenient(parent)
        .ok_or_else(|| SafeOpsError::Rule("el destino no se pudo resolver".into()))?;
    if !is_within(&canonical_parent, roots) {
        return Err(SafeOpsError::Rule(format!(
            "el destino {} quedó fuera de las raíces permitidas",
            parent.display()
        )));
    }
    fs::create_dir_all(parent)?;
    let canonical_parent = canonicalize_lenient(parent)
        .ok_or_else(|| SafeOpsError::Rule("el destino no se pudo resolver".into()))?;
    if !is_within(&canonical_parent, roots) {
        return Err(SafeOpsError::Rule(format!(
            "el destino {} se resolvió fuera de las raíces permitidas",
            parent.display()
        )));
    }

    let (size, expected_digest) = if let Some(expected) = &plan_item.sha256 {
        let current = sha256_file(&resolved)?;
        if !current.stable || &current.sha256 != expected {
            return Err(SafeOpsError::Rule(
                "el archivo cambió desde que se planificó: no se mueve".into(),
            ));
        }
        (current.size, Some(current.sha256))
    } else {
        (fs::metadata(&resolved)?.len(), None)
    };

    let (copy_digest, copy_size) = move_noclobber(&resolved, &destination)?;
    let final_sha = copy_digest.or(expected_digest);
    let final_size = copy_size.unwrap_or(size);
    journal::mark_item(
        conn,
        record.id,
        journal::ITEM_APPLIED,
        Some(&destination),
        Some(final_size),
        final_sha.as_deref(),
        None,
    )?;
    Ok(())
}

fn undo_item(
    conn: &Connection,
    item: &OperationItem,
    roots: &[PathBuf],
) -> Result<(), SafeOpsError> {
    let destination = item.destination.as_ref().ok_or_else(|| {
        SafeOpsError::Rule("el item no tiene destino: no se puede deshacer".into())
    })?;
    if is_link_like(destination) {
        return Err(SafeOpsError::Rule("el destino es ahora un link".into()));
    }
    if !destination.exists() {
        return Err(SafeOpsError::Rule(format!(
            "no está el archivo movido en {}",
            destination.display()
        )));
    }
    let resolved = fs::canonicalize(destination)?;
    if !is_within(&resolved, roots) {
        return Err(SafeOpsError::Rule(format!(
            "el destino {} queda fuera de las raíces de esta corrida (¿pasaste la misma --root con la que aplicaste?)",
            destination.display()
        )));
    }
    let source_parent = item
        .source
        .parent()
        .ok_or_else(|| SafeOpsError::Rule("el origen no tiene carpeta padre".into()))?;
    let canonical_parent = canonicalize_lenient(source_parent)
        .ok_or_else(|| SafeOpsError::Rule("el origen no se pudo resolver".into()))?;
    if !is_within(&canonical_parent, roots) {
        return Err(SafeOpsError::Rule(
            "el origen quedó fuera de las raíces permitidas".into(),
        ));
    }
    if lexists(&item.source) {
        return Err(SafeOpsError::Rule(format!(
            "el origen {} está ocupado",
            item.source.display()
        )));
    }
    if let Some(expected) = &item.sha256 {
        let current = sha256_file(&resolved)?;
        if current.sha256 != *expected {
            return Err(SafeOpsError::Rule(format!(
                "{} cambió desde el movimiento: no se mueve de vuelta",
                destination.display()
            )));
        }
    }

    fs::create_dir_all(source_parent)?;
    move_noclobber(&resolved, &item.source)?;
    journal::mark_item(conn, item.id, journal::ITEM_UNDONE, None, None, None, None)?;
    Ok(())
}

fn undo_pending_delete(
    conn: &Connection,
    item: &OperationItem,
    roots: &[PathBuf],
) -> Result<bool, SafeOpsError> {
    let destination = item.destination.as_ref().ok_or_else(|| {
        SafeOpsError::Rule("el item no tiene destino: no se puede deshacer".into())
    })?;
    if is_link_like(destination) || !destination.exists() {
        return Err(SafeOpsError::Rule(format!(
            "no está la copia en {}",
            destination.display()
        )));
    }
    let resolved = fs::canonicalize(destination)?;
    if !is_within(&resolved, roots) {
        return Err(SafeOpsError::Rule(
            "la copia quedó fuera de las raíces permitidas".into(),
        ));
    }
    if !item.source.exists() {
        if item.source.parent().is_some_and(|parent| parent.is_dir()) {
            journal::mark_item(
                conn,
                item.id,
                journal::ITEM_APPLIED,
                None,
                None,
                None,
                Some("el origen desapareció: la copia queda como definitiva"),
            )?;
            return Ok(false);
        }
        return Err(SafeOpsError::Rule(format!(
            "el origen {} no está: se conserva la copia {}",
            item.source.display(),
            destination.display()
        )));
    }
    if !journal::same_content(&item.source, destination, item.sha256.as_deref()) {
        return Err(SafeOpsError::Rule(format!(
            "{} y {} no coinciden: no se toca la copia",
            item.source.display(),
            destination.display()
        )));
    }

    journal::mark_item(conn, item.id, journal::ITEM_UNDONE, None, None, None, None)?;
    Ok(true)
}

fn check_source(source: &Path, roots: &[PathBuf]) -> Option<PlanProblem> {
    if is_link_like(source) {
        return Some(problem(
            source,
            "es_link",
            "El origen es un link, junction o reparse point".into(),
        ));
    }
    if !source.exists() {
        return Some(problem(source, "no_existe", "El origen no existe".into()));
    }
    if !source.is_file() {
        return Some(problem(
            source,
            "no_es_archivo",
            "El origen no es un archivo".into(),
        ));
    }
    match fs::canonicalize(source) {
        Ok(resolved) if !is_within(&resolved, roots) => Some(problem(
            source,
            "fuera_de_raiz",
            format!(
                "{} no está dentro de las raíces permitidas",
                resolved.display()
            ),
        )),
        Err(error) => Some(problem(source, "sin_metadata", error.to_string())),
        Ok(_) => None,
    }
}

fn check_destination(destination: &Path, roots: &[PathBuf]) -> Option<PlanProblem> {
    let Some(parent) = destination.parent() else {
        return Some(problem(
            destination,
            "destino_fuera_de_raiz",
            "El destino no tiene carpeta padre".into(),
        ));
    };
    let Some(resolved_parent) = canonicalize_lenient(parent) else {
        return Some(problem(
            destination,
            "destino_fuera_de_raiz",
            format!(
                "{} no se pudo resolver dentro de las raíces permitidas",
                parent.display()
            ),
        ));
    };
    if !is_within(&resolved_parent, roots) {
        return Some(problem(
            destination,
            "destino_fuera_de_raiz",
            format!(
                "{} no está dentro de las raíces permitidas",
                resolved_parent.display()
            ),
        ));
    }
    if destination.is_dir() {
        return Some(problem(
            destination,
            "destino_es_carpeta",
            format!("El destino {} es una carpeta", destination.display()),
        ));
    }
    None
}

fn free_destination(
    destination: &Path,
    taken: &mut HashSet<String>,
) -> Result<PathBuf, SafeOpsError> {
    if !lexists(destination) && !taken.contains(&norm(destination)) {
        taken.insert(norm(destination));
        return Ok(destination.to_path_buf());
    }

    let parent = destination.parent().unwrap_or_else(|| Path::new(""));
    let stem = destination
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = destination
        .extension()
        .map(|extension| extension.to_string_lossy().into_owned());
    for index in 1..=MAX_COLLISION_SUFFIX {
        let name = match &extension {
            Some(extension) => format!("{stem} ({index}).{extension}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = parent.join(name);
        if !lexists(&candidate) && !taken.contains(&norm(&candidate)) {
            taken.insert(norm(&candidate));
            return Ok(candidate);
        }
    }
    Err(SafeOpsError::Rule(format!(
        "No hay nombre libre para {} tras {MAX_COLLISION_SUFFIX} intentos",
        destination.display()
    )))
}

fn move_noclobber(
    source: &Path,
    destination: &Path,
) -> Result<(Option<String>, Option<u64>), SafeOpsError> {
    if same_drive(source, destination.parent().unwrap_or(destination)) {
        match rename_noclobber(source, destination) {
            Ok(()) => return Ok((None, None)),
            Err(error) if is_cross_device(&error) => {}
            Err(error) => return Err(error.into()),
        }
    }

    let (sha256, size) = copy_verified(source, destination)?;
    remove_source_after_copy(source, destination, &sha256, size)?;
    Ok((Some(sha256), Some(size)))
}

fn rename_noclobber(source: &Path, destination: &Path) -> io::Result<()> {
    if lexists(destination) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("el destino ya existe: {}", destination.display()),
        ));
    }

    #[cfg(windows)]
    {
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

        fn wide(path: &Path) -> Vec<u16> {
            let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
            let text = absolute.as_os_str().to_string_lossy();
            let prefixed = if text.starts_with(r"\\?\") || text.starts_with(r"\\.\") {
                text.into_owned()
            } else if let Some(rest) = text.strip_prefix(r"\\") {
                format!(r"\\?\UNC\{rest}")
            } else {
                format!(r"\\?\{text}")
            };
            prefixed.encode_utf16().chain(std::iter::once(0)).collect()
        }

        let source_wide = wide(source);
        let destination_wide = wide(destination);
        // Sin MOVEFILE_REPLACE_EXISTING: si el destino aparece, falla.
        let result = unsafe { MoveFileExW(source_wide.as_ptr(), destination_wide.as_ptr(), 0) };
        if result == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    #[cfg(not(windows))]
    {
        fs::hard_link(source, destination)?;
        fs::remove_file(source)?;
        Ok(())
    }
}

fn copy_verified(source: &Path, destination: &Path) -> Result<(String, u64), SafeOpsError> {
    let source_hash = sha256_file(source)?;
    if !source_hash.stable {
        return Err(SafeOpsError::Rule(format!(
            "el origen {} cambió mientras se leía: no se copia",
            source.display()
        )));
    }

    let parent = destination
        .parent()
        .ok_or_else(|| SafeOpsError::Rule("el destino no tiene carpeta padre".into()))?;
    let temp = tempfile::Builder::new()
        .prefix(".filekeeper-")
        .suffix(".tmp")
        .tempfile_in(parent)?;
    let temp_path = temp.into_temp_path();
    let temp_file_path: &Path = temp_path.as_ref();
    let source_permissions = fs::metadata(source)?.permissions();
    fs::copy(source, temp_file_path)?;

    // `fs::copy` hereda el atributo de solo lectura del origen; para poder
    // sincronizar y hashear el temporal lo hacemos escribible y después
    // restauramos los permisos antes del rename.
    make_writable(temp_file_path)?;

    if let Ok(metadata) = fs::metadata(source)
        && let Ok(modified) = metadata.modified()
    {
        let file = fs::OpenOptions::new().write(true).open(temp_file_path)?;
        file.set_times(fs::FileTimes::new().set_modified(modified))?;
    }
    {
        let file = fs::OpenOptions::new().write(true).open(temp_file_path)?;
        file.sync_all()?;
    }

    let copied_hash = sha256_file(temp_file_path)?;
    if !copied_hash.stable
        || copied_hash.sha256 != source_hash.sha256
        || copied_hash.size != source_hash.size
    {
        return Err(SafeOpsError::Rule(format!(
            "la copia de {} no coincide con el original",
            source.display()
        )));
    }
    fs::set_permissions(temp_file_path, source_permissions)?;

    if lexists(destination) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("el destino ya existe: {}", destination.display()),
        )
        .into());
    }

    let kept = temp_path
        .keep()
        .map_err(|error| SafeOpsError::Io(error.error))?;
    match rename_noclobber(&kept, destination) {
        Ok(()) => Ok((source_hash.sha256, source_hash.size)),
        Err(error) => {
            let _ = fs::remove_file(&kept);
            Err(error.into())
        }
    }
}

fn remove_source_after_copy(
    source: &Path,
    destination: &Path,
    sha256: &str,
    size: u64,
) -> Result<(), SafeOpsError> {
    match fs::remove_file(source) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // El origen desapareció por fuera: la copia verificada queda.
            Ok(())
        }
        Err(error) => match fs::remove_file(destination) {
            Ok(()) => Err(SafeOpsError::Rule(format!(
                "no se pudo borrar el origen {}: {error}",
                source.display()
            ))),
            Err(rollback) => Err(SafeOpsError::PendingDelete {
                origin: source.to_path_buf(),
                destination: destination.to_path_buf(),
                sha256: sha256.to_string(),
                size,
                detail: format!(
                    "error al borrar el origen: {error}; error al deshacer la copia: {rollback}"
                ),
            }),
        },
    }
}

fn same_drive(left: &Path, right: &Path) -> bool {
    drive(left) == drive(right)
}

fn drive(path: &Path) -> String {
    strip_verbatim(path)
        .to_string_lossy()
        .chars()
        .take(2)
        .collect::<String>()
        .to_lowercase()
}

/// `fs::canonicalize` devuelve rutas verbatim (`\\?\C:\...`) en Windows.
pub(crate) fn strip_verbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

fn unpack_destination(destination: &Path) -> PathBuf {
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    let stem = destination
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "extraido".into());
    let mut candidate = parent.join(&stem);
    let mut suffix = 1;
    while candidate.exists() {
        candidate = parent.join(format!("{stem} ({suffix})"));
        suffix += 1;
    }
    candidate
}

fn is_cross_device(error: &io::Error) -> bool {
    #[cfg(windows)]
    {
        error.raw_os_error() == Some(17)
    }
    #[cfg(not(windows))]
    {
        error.raw_os_error() == Some(18)
    }
}

fn lexists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

#[allow(clippy::permissions_set_readonly_false)]
fn make_writable(path: &Path) -> io::Result<()> {
    // En Windows `set_readonly(false)` solo quita FILE_ATTRIBUTE_READONLY;
    // el lint piensa en Unix, donde este bloque ni se compila.
    let permissions = fs::metadata(path)?.permissions();

    #[cfg(windows)]
    {
        let mut permissions = permissions;
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions)
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = permissions;
        permissions.set_mode(permissions.mode() | 0o200);
        fs::set_permissions(path, permissions)
    }

    #[cfg(not(any(windows, unix)))]
    {
        let _ = permissions;
        Ok(())
    }
}

fn norm(path: &Path) -> String {
    strip_verbatim(path)
        .to_string_lossy()
        .replace('/', "\\")
        .to_lowercase()
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn canonicalize_lenient(path: &Path) -> Option<PathBuf> {
    let absolute = absolute(path);
    if absolute
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }

    let mut current = absolute.as_path();
    let mut pending: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(canonical) = fs::canonicalize(current) {
            let mut result = canonical;
            for name in pending.iter().rev() {
                result.push(name);
            }
            return Some(result);
        }
        pending.push(current.file_name()?.to_os_string());
        current = current.parent()?;
    }
}

fn problem(source: &Path, code: &'static str, message: String) -> PlanProblem {
    PlanProblem {
        source: source.to_path_buf(),
        code,
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::sync::atomic::AtomicBool;

    fn test_conn(dir: &Path) -> Connection {
        let conn = journal::connect(&dir.join("safe.db")).unwrap();
        journal::init_db(&conn).unwrap();
        conn
    }

    fn roots(dir: &Path) -> (PathBuf, PathBuf) {
        let source_root = dir.join("origen");
        let destination_root = dir.join("destino");
        fs::create_dir_all(&source_root).unwrap();
        fs::create_dir_all(&destination_root).unwrap();
        (source_root, destination_root)
    }

    fn request(source: &Path, destination: &Path) -> MoveRequest {
        MoveRequest {
            source: source.to_path_buf(),
            destination: destination.to_path_buf(),
            sha256: None,
        }
    }

    fn make_plan(requests: &[MoveRequest], roots: &(PathBuf, PathBuf)) -> Plan {
        plan_moves(requests, &[roots.0.clone(), roots.1.clone()], false).unwrap()
    }

    fn junction(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }

    #[test]
    fn plan_valido_no_toca_el_disco() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "hola").unwrap();
        let destination = destination_root
            .join("documentos")
            .join("2026")
            .join("a.txt");

        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root, destination_root),
        );

        assert!(plan.ok());
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].action, Action::Move);
        assert_eq!(plan.items[0].size, 4);
        assert!(!destination.parent().unwrap().exists());
    }

    #[test]
    fn resuelve_colisiones_en_cadena() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "hola").unwrap();
        fs::write(destination_root.join("a.txt"), "uno").unwrap();
        fs::write(destination_root.join("a (1).txt"), "dos").unwrap();

        let plan = make_plan(
            &[request(&source, &destination_root.join("a.txt"))],
            &(source_root, destination_root),
        );

        assert_eq!(plan.items[0].destination.file_name().unwrap(), "a (2).txt");
        assert!(!plan.items[0].warnings.is_empty());
    }

    #[test]
    fn reserva_destinos_entre_items() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let first = source_root.join("uno.txt");
        let second = source_root.join("dos.txt");
        fs::write(&first, "uno").unwrap();
        fs::write(&second, "dos").unwrap();
        let destination = destination_root.join("mismo.txt");

        let plan = make_plan(
            &[
                request(&first, &destination),
                request(&second, &destination),
            ],
            &(source_root, destination_root),
        );

        let mut names: Vec<String> = plan
            .items
            .iter()
            .map(|item| {
                item.destination
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["mismo (1).txt".to_string(), "mismo.txt".to_string()]
        );
    }

    #[test]
    fn rechaza_origen_fuera_de_raiz() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let outside = dir.path().join("afuera.txt");
        fs::write(&outside, "x").unwrap();

        let plan = make_plan(
            &[request(&outside, &destination_root.join("afuera.txt"))],
            &(source_root, destination_root),
        );

        assert!(!plan.ok());
        assert_eq!(plan.problems[0].code, "fuera_de_raiz");
        assert!(plan.items.is_empty());
    }

    #[test]
    fn rechaza_destino_fuera_de_raiz() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "x").unwrap();

        let plan = make_plan(
            &[request(&source, &dir.path().join("afuera").join("a.txt"))],
            &(source_root, destination_root),
        );

        assert_eq!(plan.problems[0].code, "destino_fuera_de_raiz");
    }

    #[test]
    fn rechaza_origen_inexistente() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());

        let plan = make_plan(
            &[request(
                &source_root.join("nope.txt"),
                &destination_root.join("nope.txt"),
            )],
            &(source_root, destination_root),
        );

        assert_eq!(plan.problems[0].code, "no_existe");
    }

    #[test]
    fn rechaza_carpeta_como_origen() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let folder = source_root.join("carpeta");
        fs::create_dir(&folder).unwrap();

        let plan = make_plan(
            &[request(&folder, &destination_root.join("carpeta"))],
            &(source_root, destination_root),
        );

        assert_eq!(plan.problems[0].code, "no_es_archivo");
    }

    #[cfg(windows)]
    fn short_path(path: &Path) -> Option<PathBuf> {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut buffer = vec![0_u16; 32_768];
        let len =
            unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
        if len == 0 || len as usize >= buffer.len() {
            return None;
        }
        Some(PathBuf::from(OsString::from_wide(&buffer[..len as usize])))
    }

    #[cfg(windows)]
    #[test]
    fn rechaza_mismo_archivo_aunque_use_nombre_corto() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "x").unwrap();
        let Some(short_root) = short_path(&source_root) else {
            return;
        };
        if short_root == source_root {
            return;
        }
        let short_source = short_root.join("a.txt");

        let plan = make_plan(
            &[request(&short_source, &source)],
            &(source_root, destination_root),
        );

        assert_eq!(plan.problems[0].code, "mismo_archivo");
    }

    #[test]
    fn rechaza_mismo_archivo() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "x").unwrap();

        let plan = make_plan(
            &[request(&source, &source)],
            &(source_root, destination_root),
        );

        assert_eq!(plan.problems[0].code, "mismo_archivo");
    }

    #[test]
    fn aplica_mueve_y_registra() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "hola").unwrap();
        let destination = destination_root.join("documentos").join("a.txt");
        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root, destination_root),
        );
        let mut conn = test_conn(dir.path());

        let result = apply_plan(&mut conn, &plan, "organize", None).unwrap();

        assert_eq!(result.applied, 1);
        assert_eq!(result.failed, 0);
        assert!(!source.exists());
        assert_eq!(fs::read_to_string(&destination).unwrap(), "hola");
        let operation = journal::get_operation(&conn, result.operation_id).unwrap();
        assert_eq!(operation.status, journal::OP_APPLIED);
        let item = &journal::list_items(&conn, result.operation_id, None).unwrap()[0];
        assert_eq!(item.status, journal::ITEM_APPLIED);
        assert_eq!(item.destination.as_ref(), Some(&destination));
    }

    #[test]
    fn aplica_cancelado_antes_de_mover_no_toca_los_archivos() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "hola").unwrap();
        let destination = destination_root.join("a.txt");
        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root, destination_root),
        );
        let mut conn = test_conn(dir.path());
        let cancel = AtomicBool::new(true);

        let result =
            apply_plan_with_progress(&mut conn, &plan, "move", None, Some(&cancel), None, false)
                .unwrap();

        assert!(result.cancelled);
        assert_eq!(result.applied, 0);
        assert_eq!(result.failed, 1);
        assert!(source.exists());
        assert!(!destination.exists());
        let operation = journal::get_operation(&conn, result.operation_id).unwrap();
        assert_eq!(operation.status, journal::OP_FAILED);
    }

    #[test]
    fn aplica_rechaza_el_plan_completo_si_hay_problemas() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let good = source_root.join("bueno.txt");
        fs::write(&good, "x").unwrap();
        let plan = make_plan(
            &[
                request(&good, &destination_root.join("bueno.txt")),
                request(
                    &source_root.join("nope.txt"),
                    &destination_root.join("nope.txt"),
                ),
            ],
            &(source_root, destination_root),
        );
        let mut conn = test_conn(dir.path());

        let error = apply_plan(&mut conn, &plan, "move", None).unwrap_err();

        assert!(matches!(error, SafeOpsError::PlanRejected(_)));
        assert!(good.exists());
        assert!(
            journal::list_operations(&conn, 50, 0, None)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn aplica_resuelve_la_colision_que_aparecio_despues() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "hola").unwrap();
        let destination = destination_root.join("a.txt");
        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root.clone(), destination_root.clone()),
        );
        fs::write(&destination, "intruso").unwrap();
        let mut conn = test_conn(dir.path());

        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();

        assert_eq!(result.applied, 1);
        assert_eq!(fs::read_to_string(&destination).unwrap(), "intruso");
        assert_eq!(
            fs::read_to_string(destination_root.join("a (1).txt")).unwrap(),
            "hola"
        );
        let item = &journal::list_items(&conn, result.operation_id, None).unwrap()[0];
        assert_eq!(
            item.destination.as_ref().unwrap().file_name().unwrap(),
            "a (1).txt"
        );
    }

    #[test]
    fn aplica_sigue_con_el_resto_si_un_origen_desaparece() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let disappears = source_root.join("desaparece.txt");
        let stays = source_root.join("queda.txt");
        fs::write(&disappears, "x").unwrap();
        fs::write(&stays, "y").unwrap();
        let plan = make_plan(
            &[
                request(&disappears, &destination_root.join("desaparece.txt")),
                request(&stays, &destination_root.join("queda.txt")),
            ],
            &(source_root.clone(), destination_root.clone()),
        );
        fs::remove_file(&disappears).unwrap();
        let mut conn = test_conn(dir.path());

        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();

        assert_eq!(result.applied, 1);
        assert_eq!(result.failed, 1);
        assert_eq!(
            fs::read_to_string(destination_root.join("queda.txt")).unwrap(),
            "y"
        );
        let statuses: Vec<String> = journal::list_items(&conn, result.operation_id, None)
            .unwrap()
            .iter()
            .map(|item| item.status.clone())
            .collect();
        assert_eq!(
            statuses,
            vec![
                journal::ITEM_FAILED.to_string(),
                journal::ITEM_APPLIED.to_string()
            ]
        );
    }

    #[test]
    fn undo_devuelve_el_archivo() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "hola").unwrap();
        let destination = destination_root.join("a.txt");
        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root.clone(), destination_root.clone()),
        );
        let mut conn = test_conn(dir.path());
        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();

        let undo = undo_operation(
            &conn,
            result.operation_id,
            &[source_root.clone(), destination_root.clone()],
        )
        .unwrap();

        assert_eq!(undo.undone, 1);
        assert_eq!(fs::read_to_string(&source).unwrap(), "hola");
        assert!(!destination.exists());
        assert_eq!(
            journal::get_operation(&conn, result.operation_id)
                .unwrap()
                .status,
            journal::OP_UNDONE
        );
    }

    #[test]
    fn undo_falla_si_el_origen_esta_ocupado() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "hola").unwrap();
        let destination = destination_root.join("a.txt");
        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root.clone(), destination_root.clone()),
        );
        let mut conn = test_conn(dir.path());
        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();
        fs::write(&source, "otra cosa").unwrap();

        let undo =
            undo_operation(&conn, result.operation_id, &[source_root, destination_root]).unwrap();

        assert_eq!(undo.undone, 0);
        assert_eq!(undo.failed, 1);
        let item = &journal::list_items(&conn, result.operation_id, None).unwrap()[0];
        assert_eq!(item.status, journal::ITEM_APPLIED);
        assert!(item.error.as_deref().unwrap().contains("ocupado"));
        assert!(destination.exists());
    }

    #[test]
    fn respeta_el_hash_del_llamador() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "hola").unwrap();
        let mut request = request(&source, &destination_root.join("a.txt"));
        request.sha256 = Some("hash-conocido".into());

        let plan = make_plan(&[request], &(source_root, destination_root));

        assert_eq!(plan.items[0].sha256.as_deref(), Some("hash-conocido"));
    }

    #[test]
    fn aplica_falla_si_el_archivo_cambio_desde_el_plan() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "original").unwrap();
        let expected = sha256_file(&source).unwrap().sha256;
        let mut request = request(&source, &destination_root.join("a.txt"));
        request.sha256 = Some(expected);
        let plan = make_plan(&[request], &(source_root.clone(), destination_root.clone()));
        fs::write(&source, "editado").unwrap();
        let mut conn = test_conn(dir.path());

        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();

        assert_eq!(result.applied, 0);
        assert_eq!(result.failed, 1);
        assert_eq!(fs::read_to_string(&source).unwrap(), "editado");
        assert!(!destination_root.join("a.txt").exists());
        let item = &journal::list_items(&conn, result.operation_id, None).unwrap()[0];
        assert!(item.error.as_deref().unwrap().contains("cambió"));
    }

    #[test]
    fn copia_verificada_copia_y_conserva_el_origen() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("grande.bin");
        fs::write(&source, b"datos").unwrap();
        let destination = destination_root.join("grande.bin");

        let (sha256, size) = copy_verified(&source, &destination).unwrap();

        assert!(source.exists());
        assert_eq!(fs::read(&destination).unwrap(), b"datos");
        assert_eq!(size, 5);
        assert_eq!(sha256, sha256_file(&source).unwrap().sha256);
    }

    #[test]
    fn copia_verificada_no_sobrescribe_si_el_destino_aparece() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.bin");
        fs::write(&source, b"datos").unwrap();
        let destination = destination_root.join("a.bin");
        fs::write(&destination, "intruso").unwrap();

        let error = copy_verified(&source, &destination).unwrap_err();

        assert!(matches!(error, SafeOpsError::Io(_)));
        assert_eq!(fs::read_to_string(&destination).unwrap(), "intruso");
        assert_eq!(fs::read(&source).unwrap(), b"datos");
    }

    #[test]
    fn copia_no_borra_la_ultima_copia_si_el_origen_desaparece() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.bin");
        fs::write(&source, b"datos").unwrap();
        let destination = destination_root.join("a.bin");
        let (sha256, size) = copy_verified(&source, &destination).unwrap();
        fs::remove_file(&source).unwrap();

        remove_source_after_copy(&source, &destination, &sha256, size).unwrap();

        assert_eq!(fs::read(&destination).unwrap(), b"datos");
    }

    #[cfg(windows)]
    #[test]
    fn copia_deja_pendiente_si_no_puede_borrar_origen_ni_deshacer() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.bin");
        fs::write(&source, b"datos").unwrap();
        let destination = destination_root.join("a.bin");

        // FILE_SHARE_READ: permite leer, pero niega borrar.
        let _source_lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1)
            .open(&source)
            .unwrap();
        let (sha256, size) = copy_verified(&source, &destination).unwrap();
        let _destination_lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1)
            .open(&destination)
            .unwrap();

        let error = remove_source_after_copy(&source, &destination, &sha256, size).unwrap_err();

        assert!(matches!(error, SafeOpsError::PendingDelete { .. }));
        assert!(source.exists());
        assert!(destination.exists());
    }

    #[test]
    fn undo_de_copia_pendiente_conserva_las_dos_copias() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        let destination = destination_root.join("a.txt");
        fs::write(&source, "igual").unwrap();
        fs::write(&destination, "igual").unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id = journal::create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source: source.clone(),
                destination: Some(destination.clone()),
                size: None,
                sha256: None,
            }],
            None,
        )
        .unwrap();
        journal::reconcile(&conn).unwrap();

        let undo = undo_operation(&conn, operation_id, &[source_root, destination_root]).unwrap();

        assert_eq!(undo.undone, 1);
        assert!(source.exists());
        assert!(destination.exists());
        assert_eq!(
            journal::list_items(&conn, operation_id, None).unwrap()[0].status,
            journal::ITEM_UNDONE
        );
    }

    #[test]
    fn undo_de_copia_pendiente_sin_origen_la_deja_definitiva() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        let destination = destination_root.join("a.txt");
        fs::write(&source, "igual").unwrap();
        fs::write(&destination, "igual").unwrap();
        let mut conn = test_conn(dir.path());
        let operation_id = journal::create_operation(
            &mut conn,
            "move",
            &[NewItem {
                source: source.clone(),
                destination: Some(destination.clone()),
                size: None,
                sha256: None,
            }],
            None,
        )
        .unwrap();
        journal::reconcile(&conn).unwrap();
        fs::remove_file(&source).unwrap();

        let undo = undo_operation(&conn, operation_id, &[source_root, destination_root]).unwrap();

        assert_eq!(undo.undone, 0);
        assert_eq!(undo.failed, 0);
        assert!(destination.exists());
        let item = &journal::list_items(&conn, operation_id, None).unwrap()[0];
        assert_eq!(item.status, journal::ITEM_APPLIED);
        assert!(item.error.as_deref().unwrap().contains("definitiva"));
    }

    #[test]
    fn undo_no_mueve_si_el_archivo_cambio() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("a.txt");
        fs::write(&source, "original").unwrap();
        let mut request = request(&source, &destination_root.join("a.txt"));
        request.sha256 = Some(sha256_file(&source).unwrap().sha256);
        let plan = make_plan(&[request], &(source_root.clone(), destination_root.clone()));
        let mut conn = test_conn(dir.path());
        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();
        let destination = plan.items[0].destination.clone();
        fs::write(&destination, "editado").unwrap();

        let undo =
            undo_operation(&conn, result.operation_id, &[source_root, destination_root]).unwrap();

        assert_eq!(undo.undone, 0);
        assert_eq!(undo.failed, 1);
        assert_eq!(fs::read_to_string(&destination).unwrap(), "editado");
        let item = &journal::list_items(&conn, result.operation_id, None).unwrap()[0];
        assert!(item.error.as_deref().unwrap().contains("cambió"));
    }

    #[test]
    fn mueve_y_deshace_una_ruta_larga() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let mut folder = source_root.clone();
        for index in 0..10 {
            folder.push(format!("segmento-largo-{index:02}-0123456789"));
        }
        fs::create_dir_all(&folder).unwrap();
        let source = folder.join("archivo.txt");
        fs::write(&source, "largo").unwrap();
        assert!(source.to_string_lossy().len() > 260);
        let destination = destination_root.join("archivo.txt");

        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root.clone(), destination_root.clone()),
        );
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        let mut conn = test_conn(dir.path());
        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();

        assert_eq!(result.applied, 1, "{:?}", result.errors);
        assert_eq!(fs::read_to_string(&destination).unwrap(), "largo");

        let undo =
            undo_operation(&conn, result.operation_id, &[source_root, destination_root]).unwrap();
        assert_eq!(undo.undone, 1);
        assert_eq!(fs::read_to_string(&source).unwrap(), "largo");
    }

    #[test]
    fn mueve_y_deshace_un_archivo_de_solo_lectura() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("solo-lectura.txt");
        fs::write(&source, "ro").unwrap();
        let mut permissions = fs::metadata(&source).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&source, permissions).unwrap();
        let destination = destination_root.join("solo-lectura.txt");

        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root.clone(), destination_root.clone()),
        );
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        let mut conn = test_conn(dir.path());
        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();

        assert_eq!(result.applied, 1);
        assert_eq!(fs::read_to_string(&destination).unwrap(), "ro");

        let undo =
            undo_operation(&conn, result.operation_id, &[source_root, destination_root]).unwrap();
        assert_eq!(undo.undone, 1);
        assert_eq!(fs::read_to_string(&source).unwrap(), "ro");
    }

    #[cfg(windows)]
    #[test]
    fn un_archivo_bloqueado_no_se_mueve_ni_se_pierde() {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, OPEN_EXISTING,
        };

        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let source = source_root.join("bloqueado.txt");
        fs::write(&source, "bloqueado").unwrap();
        let destination = destination_root.join("bloqueado.txt");
        let wide: Vec<u16> = source
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                0x8000_0000, // GENERIC_READ
                FILE_SHARE_READ,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(handle, INVALID_HANDLE_VALUE);

        let plan = make_plan(
            &[request(&source, &destination)],
            &(source_root.clone(), destination_root.clone()),
        );
        assert!(plan.problems.is_empty(), "{:?}", plan.problems);
        let mut conn = test_conn(dir.path());
        let result = apply_plan(&mut conn, &plan, "move", None).unwrap();

        assert_eq!(result.applied, 0);
        assert_eq!(result.failed, 1);
        assert!(source.exists());
        assert!(!destination.exists());
        unsafe {
            CloseHandle(handle);
        }
    }

    #[test]
    fn rechaza_un_junction_como_origen() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let target = source_root.join("real");
        fs::create_dir(&target).unwrap();
        let link = source_root.join("junction");
        if !junction(&link, &target) {
            return;
        }

        let plan = make_plan(
            &[request(&link, &destination_root.join("junction"))],
            &(source_root, destination_root),
        );

        assert_eq!(plan.problems[0].code, "es_link");
        let _ = fs::remove_dir(&link);
    }

    #[test]
    fn rechaza_lo_que_escapa_por_un_junction_intermedio() {
        let dir = tempfile::tempdir().unwrap();
        let (source_root, destination_root) = roots(dir.path());
        let outside = dir.path().join("afuera");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("secreto.txt"), "x").unwrap();
        let link = source_root.join("escape");
        if !junction(&link, &outside) {
            return;
        }

        let plan = make_plan(
            &[request(
                &link.join("secreto.txt"),
                &destination_root.join("secreto.txt"),
            )],
            &(source_root, destination_root),
        );

        assert_eq!(plan.problems[0].code, "fuera_de_raiz");
        let _ = fs::remove_dir(&link);
    }
}
