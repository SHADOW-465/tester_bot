//! Errors returned by `qa-llm`. Error messages never include secret values or raw `.env` lines.

use qa_core::config::Provider;
use qa_core::types::AgentKind;

/// Errors produced while resolving models, loading env files, enforcing budgets, or replaying cassettes.
#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    /// A `qa.toml` configuration error.
    #[error(transparent)]
    Config(#[from] qa_core::config::ConfigError),

    /// A CLI model override (`--functional-model`, `--security-model`, `--report-model`) was invalid.
    #[error("invalid model override for {agent}: {message}")]
    InvalidOverride {
        /// The agent targeted by the override.
        agent: AgentKind,
        /// Explanation without echoing secrets.
        message: String,
    },

    /// A required environment variable for a provider is absent or empty.
    #[error("missing required environment variable `{var}` for provider {provider:?}")]
    MissingEnv {
        /// The provider that needs the variable.
        provider: Provider,
        /// Name of the missing variable.
        var: &'static str,
    },

    /// Reading or parsing an `--env-file` failed. Line contents are never echoed.
    #[error("env file error at line {line}: {message}")]
    EnvFile {
        /// 1-based line number (0 for file-level errors).
        line: usize,
        /// Description of the failure without quoting the line.
        message: String,
    },

    /// A provider is recognized in `qa.toml` but its transport backend is not compiled in.
    #[error("provider {provider:?} is unavailable in this build: {reason}")]
    ProviderUnavailable {
        /// The unavailable provider.
        provider: Provider,
        /// Why it is unavailable and what to do instead.
        reason: String,
    },

    /// A budget cap was reached or exceeded.
    #[error("LLM budget exceeded: {0}")]
    BudgetExceeded(String),

    /// Recording, serializing, loading, or validating a cassette failed.
    #[error("cassette error: {0}")]
    Cassette(String),
}
