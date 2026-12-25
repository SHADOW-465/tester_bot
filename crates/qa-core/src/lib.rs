//! Shared foundation for the QA checker.
//!
//! - [`types`]: tiers, test cases, verdicts and the shapes the agents must return
//! - [`config`]: strict `qa.toml` parsing and per-agent model choice
//! - [`doc`]: the `qa-doc.md` parser, linter and hasher
//! - [`verify`]: the checks that accept or reject an agent's answer
//!
//! The JSON shapes match `crates/qa-agents/roles/*/spec.md`.

pub mod config;
pub mod doc;
pub mod secrets;
pub mod types;
pub mod verify;

/// Compiles a pattern written in this crate.
#[expect(
    clippy::unwrap_used,
    reason = "patterns are constants, covered by tests"
)]
pub(crate) fn pattern(source: &str) -> regex::Regex {
    regex::Regex::new(source).unwrap()
}
