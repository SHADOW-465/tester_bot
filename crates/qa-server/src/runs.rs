//! What the web API needs from the thing that runs checks. `serve` talks only to this trait,
//! so it can be tested with a fake, and the real pipeline plugs in behind it.

use serde::{Deserialize, Serialize};

/// A request to start a run (`POST /v1/runs`). It carries the document's text, never a path.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartRun {
    /// The text of `qa-doc.md`.
    pub doc: String,
    /// Overrides the document's `base_url`.
    #[serde(default)]
    pub url: Option<String>,
    /// Skip the AI agents.
    #[serde(default)]
    pub no_ai: bool,
    /// The ownership code, for a live site.
    #[serde(default)]
    pub code: Option<String>,
}

/// Why a run could not be started.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StartError {
    /// The most runs allowed at once are already going.
    #[error("too many runs at once; try again later")]
    Busy,
    /// The request is wrong, for example the document does not lint.
    #[error("{0}")]
    Invalid(String),
}

/// Where a run is, for `GET /v1/runs/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunStatus {
    /// The run ID.
    pub id: String,
    /// `running`, `completed`, `incomplete`, `rejected` or `failed`.
    pub state: String,
    /// Why it ended that way, if it needs saying.
    pub note: Option<String>,
    /// True once `report.html` exists.
    pub report_ready: bool,
}

/// One line of the run list (`GET /v1/runs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunSummary {
    /// The run ID.
    pub id: String,
    /// `running`, `completed`, `incomplete`, `rejected` or `failed`.
    pub state: String,
    /// Why it ended that way, if it needs saying.
    pub note: Option<String>,
    /// True once `report.html` exists.
    pub report_ready: bool,
    /// The address that was checked, without any login or query.
    pub url: Option<String>,
    /// When the run started.
    pub started_at: Option<String>,
}

/// Starts, watches and stops runs.
pub trait RunService: Send + Sync + 'static {
    /// Starts a run in the background and returns its ID at once.
    ///
    /// # Errors
    /// [`StartError::Busy`] if the limit of simultaneous runs is reached, or
    /// [`StartError::Invalid`] if the request can't be run.
    fn start(&self, request: StartRun) -> Result<String, StartError>;

    /// The run's state, or `None` if there is no such run.
    fn status(&self, id: &str) -> Option<RunStatus>;

    /// The text of `report.html`, or `None` if there is no such run or no report yet.
    fn report(&self, id: &str) -> Option<String>;

    /// Stops a running run like Ctrl+C does. False if there is no such running run.
    fn cancel(&self, id: &str) -> bool;

    /// Every run, newest first. Services that keep no history return none.
    fn list(&self) -> Vec<RunSummary> {
        Vec::new()
    }

    /// Facts for the desktop window (versions, what is installed). Never a secret.
    fn info(&self) -> serde_json::Value {
        serde_json::json!({})
    }
}
