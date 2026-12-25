//! Isolated environment lookup with `--env-file` support.
//!
//! Avoids mutating process-global environment variables so tests and multi-run
//! hosts stay race-free. Error messages never quote `.env` line contents.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::LlmError;

/// Key-value environment view backed by an optional loaded `.env` map overlaid on process env.
#[derive(Debug, Clone, Default)]
pub struct EnvSource {
    /// Values loaded from `--env-file` (or provided in tests). Take precedence over process env.
    overrides: BTreeMap<String, String>,
    /// When `false`, only `overrides` are consulted (useful for isolated offline tests).
    inherit_process: bool,
}

impl EnvSource {
    /// Reads from process environment variables.
    #[must_use]
    pub fn from_process() -> Self {
        Self {
            overrides: BTreeMap::new(),
            inherit_process: true,
        }
    }

    /// Reads exclusively from the supplied map without touching process environment variables.
    #[must_use]
    pub fn from_map(values: BTreeMap<String, String>) -> Self {
        Self {
            overrides: values,
            inherit_process: false,
        }
    }

    /// Loads `path` as an `--env-file` and overlays its entries over the process environment.
    ///
    /// # Errors
    /// Returns [`LlmError::EnvFile`] if reading fails or any line is malformed.
    pub fn from_process_and_env_file(path: &Path) -> Result<Self, LlmError> {
        let content = std::fs::read_to_string(path).map_err(|err| LlmError::EnvFile {
            line: 0,
            message: format!("failed to read env file: {err}"),
        })?;
        let overrides = parse_env_file(&content)?;
        Ok(Self {
            overrides,
            inherit_process: true,
        })
    }

    /// Adds or overrides one entry inside this isolated view.
    #[must_use]
    pub fn with_var(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.overrides.insert(key.into(), value.into());
        self
    }

    /// Looks up `key`, returning `None` if unset or empty after trimming.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<String> {
        if let Some(value) = self.overrides.get(key) {
            return non_empty(value);
        }
        if self.inherit_process {
            return std::env::var(key).ok().and_then(|v| non_empty(&v));
        }
        None
    }

    /// Returns all secret-like values loaded into the overrides map so callers can register
    /// them with [`crate::redact::Redactor`].
    #[must_use]
    pub fn secret_values(&self) -> Vec<String> {
        self.overrides
            .iter()
            .filter(|(k, _)| is_secret_env_name(k))
            .filter_map(|(_, v)| non_empty(v))
            .collect()
    }
}

/// Parses `.env` text into a `BTreeMap`.
///
/// Accepts blank lines, `#` comments, optional `export ` prefix, and single- or double-quoted
/// values. Error messages include only the 1-based line number and never echo the line itself.
///
/// # Errors
/// Returns [`LlmError::EnvFile`] on any malformed entry.
pub fn parse_env_file(text: &str) -> Result<BTreeMap<String, String>, LlmError> {
    let mut map = BTreeMap::new();
    let trimmed_text = text.strip_prefix('\u{feff}').unwrap_or(text);

    for (idx, raw_line) in trimmed_text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            return Err(LlmError::EnvFile {
                line: line_no,
                message: "expected KEY=value".to_owned(),
            });
        };
        let key = raw_key.trim();
        if !is_valid_env_key(key) {
            return Err(LlmError::EnvFile {
                line: line_no,
                message: "invalid environment variable name".to_owned(),
            });
        }
        let val = parse_env_value(raw_val.trim(), line_no)?;
        map.insert(key.to_owned(), val);
    }

    Ok(map)
}

fn parse_env_value(raw: &str, line_no: usize) -> Result<String, LlmError> {
    if let Some(rest) = raw.strip_prefix('"') {
        let Some(end) = rest.strip_suffix('"') else {
            return Err(LlmError::EnvFile {
                line: line_no,
                message: "unclosed double quote".to_owned(),
            });
        };
        Ok(unescape_double_quoted(end))
    } else if let Some(rest) = raw.strip_prefix('\'') {
        let Some(end) = rest.strip_suffix('\'') else {
            return Err(LlmError::EnvFile {
                line: line_no,
                message: "unclosed single quote".to_owned(),
            });
        };
        Ok(end.to_owned())
    } else {
        Ok(raw.to_owned())
    }
}

fn unescape_double_quoted(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') | None => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_valid_env_key(key: &str) -> bool {
    let mut bytes = key.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn is_secret_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "KEY",
        "SECRET",
        "TOKEN",
        "PASS",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "AUTH",
    ]
    .iter()
    .any(|marker| upper.contains(marker))
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| value.to_owned())
}
