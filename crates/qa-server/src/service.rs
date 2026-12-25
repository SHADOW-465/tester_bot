//! The real [`RunService`]: starts pipeline runs in the background for the web API.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use qa_core::doc::parse;
use tokio::sync::Semaphore;

use crate::pipeline::{Cancel, RunOptions, run_pipeline};
use crate::runs::{RunService, RunStatus, StartError, StartRun};
use crate::store::{RunDir, is_run_id, read_saved};

/// Starts, watches and stops runs for `qa serve`.
pub struct LiveRuns {
    template: RunOptions,
    out: PathBuf,
    slots: Arc<Semaphore>,
    active: Arc<Mutex<HashMap<String, Cancel>>>,
}

impl LiveRuns {
    /// `template` holds everything a request doesn't set (config, keys, rules, agents).
    /// At most `max_concurrent` runs go at once.
    #[must_use]
    pub fn new(template: RunOptions, out: PathBuf, max_concurrent: usize) -> Self {
        Self {
            template,
            out,
            slots: Arc::new(Semaphore::new(max_concurrent)),
            active: Arc::default(),
        }
    }
}

impl RunService for LiveRuns {
    fn start(&self, request: StartRun) -> Result<String, StartError> {
        parse(request.doc.as_bytes()).map_err(|error| StartError::Invalid(error.to_string()))?;
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| StartError::Busy)?;
        let dir = RunDir::create(&self.out)
            .map_err(|_| StartError::Invalid("the run folder could not be created".to_owned()))?;
        let mut options = self.template.clone();
        options.doc = request.doc;
        options.url = request.url;
        options.no_ai |= request.no_ai;
        options.code = request.code.or(options.code);
        // A request can't point the server at folders: the dependency and secret checks are off.
        options.project_dir = None;

        let id = dir.id.clone();
        let cancel = Cancel::new();
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), cancel.clone());
        let active = self.active.clone();
        tokio::spawn(async move {
            let result = run_pipeline(options, dir, cancel).await;
            active
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&result.id);
            drop(permit);
        });
        Ok(id)
    }

    fn status(&self, id: &str) -> Option<RunStatus> {
        let saved = read_saved(&self.out, id)?;
        Some(RunStatus {
            id: id.to_owned(),
            state: saved.state,
            note: saved.note,
            report_ready: saved.report_ready,
        })
    }

    fn report(&self, id: &str) -> Option<String> {
        if !is_run_id(id) {
            return None;
        }
        std::fs::read_to_string(self.out.join(id).join(crate::store::REPORT_HTML)).ok()
    }

    fn cancel(&self, id: &str) -> bool {
        let active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        active.get(id).is_some_and(|cancel| {
            cancel.cancel();
            true
        })
    }
}
