//! Jobs locales en memoria para operaciones largas.
//!
//! No son un daemon: viven lo que vive el proceso. La UI los consulta por id y
//! puede pedir cancelación cooperativa.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Running,
    Cancelled,
    Failed,
    Done,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobView {
    pub id: String,
    pub kind: String,
    pub state: JobState,
    pub phase: String,
    pub done: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
    pub result: Option<Value>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

#[derive(Clone)]
struct JobHandle {
    view: Arc<Mutex<JobView>>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone)]
pub struct JobContext {
    view: Arc<Mutex<JobView>>,
    cancel: Arc<AtomicBool>,
}

impl JobContext {
    #[cfg(test)]
    pub(crate) fn new_for_tests() -> Self {
        let view = Arc::new(Mutex::new(JobView {
            id: "job-test".into(),
            kind: "test".into(),
            state: JobState::Running,
            phase: "test".into(),
            done: 0,
            total: None,
            error: None,
            result: None,
            created_at: Utc::now().to_rfc3339(),
            finished_at: None,
        }));
        Self {
            view,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn set_phase(&self, phase: &str) {
        let mut view = self
            .view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        view.phase = phase.to_string();
    }

    pub fn set_progress(&self, done: u64, total: Option<u64>) {
        let mut view = self
            .view
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        view.done = done;
        view.total = total;
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    pub fn check_cancelled(&self) -> Result<(), String> {
        if self.is_cancelled() {
            Err("cancelado".into())
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Default)]
pub struct Jobs {
    inner: Arc<Mutex<HashMap<String, JobHandle>>>,
}

impl Jobs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start<F>(&self, kind: &str, total: Option<u64>, run: F) -> String
    where
        F: FnOnce(JobContext) -> Result<Value, String> + Send + 'static,
    {
        let id = format!("job-{}", hex::encode(random_bytes()));
        let now = Utc::now().to_rfc3339();
        let view = Arc::new(Mutex::new(JobView {
            id: id.clone(),
            kind: kind.to_string(),
            state: JobState::Queued,
            phase: "en cola".into(),
            done: 0,
            total,
            error: None,
            result: None,
            created_at: now,
            finished_at: None,
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let handle = JobHandle {
            view: view.clone(),
            cancel: cancel.clone(),
        };
        {
            let mut jobs = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            jobs.insert(id.clone(), handle);
        }

        let context = JobContext { view, cancel };
        std::thread::spawn(move || {
            {
                let mut view = context
                    .view
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                view.state = JobState::Running;
                view.phase = "ejecutando".into();
            }
            let outcome = catch_unwind(AssertUnwindSafe(|| run(context.clone())));
            let mut view = context
                .view
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            view.finished_at = Some(Utc::now().to_rfc3339());
            if context.is_cancelled() {
                view.state = JobState::Cancelled;
                view.phase = "cancelado".into();
                view.error = None;
                view.result = match outcome {
                    Ok(Ok(result)) => Some(result),
                    _ => None,
                };
                return;
            }
            match outcome {
                Ok(Ok(result)) => {
                    view.state = JobState::Done;
                    view.phase = "terminado".into();
                    view.result = Some(result);
                }
                Ok(Err(error)) => {
                    view.state = JobState::Failed;
                    view.phase = "error".into();
                    view.error = Some(error);
                }
                Err(_) => {
                    view.state = JobState::Failed;
                    view.phase = "error".into();
                    view.error = Some("el job terminó con un panic".into());
                }
            }
        });
        id
    }

    pub fn get(&self, id: &str) -> Option<JobView> {
        let jobs = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        jobs.get(id).map(|job| {
            job.view
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        })
    }

    pub fn cancel(&self, id: &str) -> bool {
        let jobs = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(job) = jobs.get(id) else {
            return false;
        };
        job.cancel.store(true, Ordering::Relaxed);
        true
    }
}

fn random_bytes() -> [u8; 6] {
    let mut bytes = [0_u8; 6];
    let _ = getrandom::fill(&mut bytes);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_job_termina_y_expone_el_resultado() {
        let jobs = Jobs::new();
        let id = jobs.start("test", Some(1), |context| {
            context.set_phase("fase");
            context.set_progress(1, Some(1));
            Ok(serde_json::json!({ "ok": true }))
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let view = jobs.get(&id).unwrap();
            if view.state == JobState::Done {
                assert_eq!(view.result.unwrap()["ok"], true);
                break;
            }
            assert!(std::time::Instant::now() < deadline, "job no terminó");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn cancelar_marca_el_job() {
        let jobs = Jobs::new();
        let id = jobs.start("test", None, |context| {
            while !context.is_cancelled() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            context.check_cancelled()?;
            Ok(serde_json::json!({ "cancelled": true }))
        });
        assert!(jobs.cancel(&id));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let view = jobs.get(&id).unwrap();
            if view.state == JobState::Cancelled {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "job no canceló");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
