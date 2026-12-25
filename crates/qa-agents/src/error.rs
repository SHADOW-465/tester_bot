//! Errors returned during role-pack initialization, agent prompting, gate checks, or HTTP dispatch.

use std::path::PathBuf;

use qa_core::types::AgentKind;
use qa_llm::LlmError;

/// Startup error when loading or verifying the mandatory `TEAM_SOUL.md` and 11-file role packs.
#[derive(Debug, thiserror::Error)]
pub enum AgentInitError {
    /// A mandatory role file is missing before any LLM call can be made.
    #[error("missing mandatory role file `{file}` for {agent_label} at {}", path.display())]
    MissingRoleFile {
        /// Which agent (`functional`, `security`, `report`), or `None` for shared `TEAM_SOUL.md`.
        agent: Option<AgentKind>,
        /// Human-readable scope label (`functional`, `security`, `report`, or `shared`).
        agent_label: &'static str,
        /// Exact filename expected (`TEAM_SOUL.md` or one of the 11 role files).
        file: String,
        /// Full path checked on disk.
        path: PathBuf,
    },

    /// A mandatory role file exists on disk but is blank/whitespace-only.
    #[error("mandatory role file `{file}` for {agent_label} is empty at {}", path.display())]
    EmptyRoleFile {
        /// Which agent, or `None` for shared `TEAM_SOUL.md`.
        agent: Option<AgentKind>,
        /// Human-readable scope label.
        agent_label: &'static str,
        /// Exact filename that was empty.
        file: String,
        /// Full path checked on disk.
        path: PathBuf,
    },

    /// A role file could not be decoded as UTF-8 text.
    #[error("role file `{file}` for {agent_label} is not valid UTF-8 at {}", path.display())]
    InvalidRoleUtf8 {
        /// Which agent, or `None` for shared `TEAM_SOUL.md`.
        agent: Option<AgentKind>,
        /// Human-readable scope label.
        agent_label: &'static str,
        /// Exact filename that failed UTF-8 decoding.
        file: String,
        /// Full path checked on disk.
        path: PathBuf,
    },

    /// Filesystem I/O failure reading role files.
    #[error("failed to read role file at {}: {source}", path.display())]
    Io {
        /// Path that failed to read.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
}

/// Runtime errors returned by agents, HTTP handlers, or the orchestrator.
#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    /// Role-pack startup verification failed.
    #[error(transparent)]
    Init(#[from] AgentInitError),

    /// LLM model hub, environment, budget, or cassette error.
    #[error(transparent)]
    Llm(#[from] LlmError),

    /// No model was resolved for the requested agent.
    #[error("no model resolved for agent `{agent}`")]
    NoModelConfigured {
        /// Target agent.
        agent: AgentKind,
    },

    /// Rig completion/deserialization/dispatch failed before gate checks.
    #[error("agent `{agent}` failed during Rig execution: {message}")]
    RigDispatch {
        /// Target agent.
        agent: AgentKind,
        /// Redacted failure summary.
        message: String,
    },

    /// Remote HTTP agent service returned an error or invalid response.
    #[error("HTTP agent request to `{endpoint}` failed (status {status:?}): {message}")]
    Http {
        /// Target URL path or endpoint.
        endpoint: String,
        /// HTTP status code if a response was received.
        status: Option<u16>,
        /// Redacted error detail.
        message: String,
    },

    /// Invalid input envelope supplied by caller.
    #[error("invalid agent request: {0}")]
    InvalidInput(String),
}
