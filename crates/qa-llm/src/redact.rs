//! Secret redaction wrapping `rig::redact::text`.
//!
//! `rig::redact::text` covers common key formats (`sk-`, `sk-ant-`, `AIza`, `AKIA`,
//! `ghp_`, JWTs, PEM blocks, and upper-snake assigned values >= 8 chars). This wrapper
//! additionally strips Groq keys (`gsk_...`) and any exact runtime secret strings
//! registered by the caller (for example test passwords and API keys loaded from `--env-file`).

use std::sync::LazyLock;

use regex::Regex;
use rig::redact;
use serde_json::Value;

/// Placeholder substituted for redacted secrets.
pub const REDACTED: &str = redact::REDACTED;

/// Formats not yet matched by `rig::redact::text` (such as Groq `gsk_` API keys).
static EXTRA_KEY_PATTERNS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\bgsk_[A-Za-z0-9]{16,}",
        r"|\b[a-z][a-z0-9+]*://[^\s/:@]+:[^\s/@$]+@",
    ))
    .ok()
});

/// Convenience helper equivalent to `Redactor::default().scrub(input)`.
#[must_use]
pub fn scrub_text(input: &str) -> String {
    Redactor::default().scrub(input)
}

/// Redactor configured with exact runtime secrets on top of `rig::redact::text`.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    /// Non-empty exact secrets sorted longest-first so substrings never leave fragments behind.
    secrets: Vec<String>,
}

impl Redactor {
    /// Creates a redactor with no extra exact secrets (uses `rig::redact::text` + extra key shapes).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an exact secret value (provider API key, test password, bearer token).
    /// Empty or whitespace-only values are ignored.
    pub fn register(&mut self, secret: impl Into<String>) {
        let value = secret.into();
        if value.trim().is_empty() {
            return;
        }
        if !self.secrets.contains(&value) {
            self.secrets.push(value);
            self.secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        }
    }

    /// Registers multiple exact secret values.
    #[must_use]
    pub fn with_secrets<I, S>(mut self, secrets: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for secret in secrets {
            self.register(secret);
        }
        self
    }

    /// Replaces known secret formats, Groq keys, and registered exact secrets with [`REDACTED`].
    #[must_use]
    pub fn scrub(&self, input: &str) -> String {
        let mut out = redact::text(input).into_owned();
        if let Some(regex) = EXTRA_KEY_PATTERNS.as_ref() {
            out = regex.replace_all(&out, REDACTED).into_owned();
        }
        for secret in &self.secrets {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), REDACTED);
            }
        }
        out
    }

    /// Recursively scrubs every string value inside `value`, leaving object keys and
    /// non-string primitives untouched. Returns `true` if any string changed.
    pub fn scrub_json(&self, value: &mut Value) -> bool {
        match value {
            Value::String(s) => {
                let scrubbed = self.scrub(s);
                if scrubbed == *s {
                    false
                } else {
                    *s = scrubbed;
                    true
                }
            }
            Value::Array(items) => items
                .iter_mut()
                .fold(false, |changed, item| self.scrub_json(item) | changed),
            Value::Object(map) => map
                .values_mut()
                .fold(false, |changed, entry| self.scrub_json(entry) | changed),
            Value::Null | Value::Bool(_) | Value::Number(_) => false,
        }
    }
}
