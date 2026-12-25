//! Deterministic offline record/replay helpers wrapping `rig::cassette::effect_log`.

use std::path::Path;

use rig::cassette::agent::replay::register_all_checking;
use rig::cassette::effect_log::{EffectLog, EffectLogRecorder, RequestCheck};
use rig::handlers::Handlers;

use crate::error::LlmError;

/// Thin wrapper over [`EffectLogRecorder`] that captures served agent dispatches into an
/// [`EffectLog`] suitable for JSON serialization and offline replay.
#[derive(Clone, Default)]
pub struct CassetteRecorder {
    inner: EffectLogRecorder,
}

impl CassetteRecorder {
    /// Creates an empty recorder that stores folded completions.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: EffectLogRecorder::new(),
        }
    }

    /// Returns a clone of the underlying `rig::cassette::effect_log::EffectLogRecorder`
    /// for installation on `Handlers::record_to` or `AgentBuilder::record_to`.
    #[must_use]
    pub fn recorder(&self) -> EffectLogRecorder {
        self.inner.clone()
    }

    /// Returns a snapshot of every resolved dispatch recorded so far.
    #[must_use]
    pub fn snapshot(&self) -> EffectLog {
        self.inner.log()
    }

    /// Takes resolved dispatches out of the recorder, leaving only in-flight entries.
    #[must_use]
    pub fn take(&self) -> EffectLog {
        self.inner.take()
    }
}

/// Serializes `log` as pretty JSON to `path`, creating parent directories when needed.
///
/// # Errors
/// Returns [`LlmError::Cassette`] if serialization or filesystem write fails.
pub fn save_effect_log(log: &EffectLog, path: &Path) -> Result<(), LlmError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| LlmError::Cassette(format!("failed to create cassette dir: {err}")))?;
    }
    let json = serde_json::to_string_pretty(log)
        .map_err(|err| LlmError::Cassette(format!("failed to serialize effect log: {err}")))?;
    std::fs::write(path, json)
        .map_err(|err| LlmError::Cassette(format!("failed to write cassette file: {err}")))
}

/// Loads and deserializes an [`EffectLog`] previously written by [`save_effect_log`].
///
/// # Errors
/// Returns [`LlmError::Cassette`] if reading or JSON parsing fails.
pub fn load_effect_log(path: &Path) -> Result<EffectLog, LlmError> {
    let json = std::fs::read_to_string(path)
        .map_err(|err| LlmError::Cassette(format!("failed to read cassette file: {err}")))?;
    serde_json::from_str(&json)
        .map_err(|err| LlmError::Cassette(format!("failed to parse effect log: {err}")))
}

/// Installs offline replayers for every handler key in `log` into `handlers`.
///
/// Uses [`RequestCheck::Payload`] by default so replay verifies requests match recorded calls.
///
/// # Errors
/// Returns [`LlmError::Cassette`] if the log header or handler registration fails validation.
pub fn install_replay(log: &EffectLog, handlers: &Handlers) -> Result<(), LlmError> {
    install_replay_checking(log, handlers, RequestCheck::Payload)
}

/// Installs offline replayers with an explicit [`RequestCheck`] policy.
///
/// # Errors
/// Returns [`LlmError::Cassette`] if the log header or handler registration fails validation.
pub fn install_replay_checking(
    log: &EffectLog,
    handlers: &Handlers,
    check: RequestCheck,
) -> Result<(), LlmError> {
    register_all_checking(log, handlers, check)
        .map_err(|err| LlmError::Cassette(format!("failed to register replay handlers: {err}")))
}
