//! The real [`RunService`]: starts pipeline runs in the background for the web API.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use qa_core::doc::parse;
use tokio::sync::Semaphore;

use crate::pipeline::{Cancel, RunOptions, run_pipeline};
use crate::research;
use crate::runs::{RunService, RunStatus, RunSummary, StartError, StartRun};
use crate::setup::{SetupOptions, has_chromium};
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

impl LiveRuns {
    /// Stops every run that is going, like Ctrl+C. Each writes a partial report.
    pub fn cancel_all(&self) {
        for cancel in self
            .active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            cancel.cancel();
        }
    }

    /// How many runs are going now.
    #[must_use]
    pub fn running(&self) -> usize {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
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

    fn list(&self) -> Vec<RunSummary> {
        let mut ids: Vec<String> = std::fs::read_dir(&self.out)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| is_run_id(name))
            .collect();
        // IDs are timestamps, so the biggest is the newest.
        ids.sort_unstable_by(|a, b| b.cmp(a));
        ids.into_iter()
            .filter_map(|id| {
                let saved = read_saved(&self.out, &id)?;
                let file: serde_json::Value =
                    std::fs::read_to_string(self.out.join(&id).join(crate::store::RUN_JSON))
                        .ok()
                        .and_then(|text| serde_json::from_str(&text).ok())
                        .unwrap_or_default();
                let text = |key: &str| file.get(key).and_then(|v| v.as_str()).map(str::to_owned);
                Some(RunSummary {
                    id,
                    state: saved.state,
                    note: saved.note,
                    report_ready: saved.report_ready,
                    url: text("base_url"),
                    started_at: text("started_at"),
                })
            })
            .collect()
    }

    fn info(&self) -> serde_json::Value {
        let setup = SetupOptions::from_env();
        let research = research::installed(&setup.cache_dir).map(|r| {
            serde_json::json!({
                "camofox": r.manifest.camofox_version,
                "camoufox": r.manifest.camoufox_version,
            })
        });
        serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "chromium": has_chromium(&setup.playwright_dir),
            "gitleaks": setup.cache_dir.join("gitleaks.exe").is_file(),
            "research": research,
            "ai": self.template.config.is_some() && !self.template.no_ai,
        })
    }

    fn cancel(&self, id: &str) -> bool {
        let active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        active.get(id).is_some_and(|cancel| {
            cancel.cancel();
            true
        })
    }
}
