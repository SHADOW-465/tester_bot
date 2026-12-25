//! Finds text that looks like a real secret, so it can be refused.

use std::sync::LazyLock;

use regex::Regex;

/// Formats that are secrets wherever they appear.
static KNOWN: LazyLock<Regex> = LazyLock::new(|| {
    crate::pattern(concat!(
        r"\bsk-[A-Za-z0-9_-]{16,}",
        r"|\bgsk_[A-Za-z0-9]{16,}",
        r"|\bAKIA[0-9A-Z]{16}\b",
        r"|\bAIza[0-9A-Za-z_-]{35}",
        r"|\bgh[pousr]_[A-Za-z0-9]{20,}",
        r"|\bgithub_pat_[A-Za-z0-9_]{20,}",
        r"|\bxox[abprs]-[A-Za-z0-9-]{10,}",
        r"|\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}",
        r"|-----BEGIN [A-Z ]*PRIVATE KEY-----",
        r"|\b[a-z][a-z0-9+]*://[^\s/:@]+:[^\s/@$]+@",
    ))
});

/// `password: value`, `api_key = value` and similar.
static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| {
    crate::pattern(
        r#"(?i)(?:password|passwd|passphrase|pass|pwd|secret|token|api[_ -]?key)["'`*]*\s*(?P<op>[:=])\s*(?P<quote>["'`]?)(?P<value>[^\s"'`,;|)]+)"#,
    )
});

/// An environment variable name such as `TEST_USER_PASS`.
static ENV_NAME: LazyLock<Regex> =
    LazyLock::new(|| crate::pattern(r"^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+$"));

/// True if `name` looks like an environment variable name rather than a value.
#[must_use]
pub fn is_env_name(name: &str) -> bool {
    ENV_NAME.is_match(name)
}

/// True if `text` contains a known key format, whatever surrounds it.
#[must_use]
pub fn has_known_secret(text: &str) -> bool {
    KNOWN.is_match(text)
}

/// True if a line of a test document holds a secret, including `password: value`.
///
/// `${ENV}` references, environment variable names and values that say they are fake
/// (`wrong-pass-123`) are fine.
// ponytail: a heuristic. A plain-word password after a colon ("password: sunshine") is not caught,
// because "Password: required" is normal prose. Gitleaks (issue #9) is the deeper check.
#[must_use]
pub fn has_secret_literal(line: &str) -> bool {
    has_known_secret(line)
        || ASSIGNED.captures_iter(line).any(|found| {
            let value = &found["value"];
            let lower = value.to_ascii_lowercase();
            let harmless = value.starts_with("${")
                || is_env_name(value)
                || ["wrong", "invalid", "expired", "fake", "dummy"]
                    .iter()
                    .any(|word| lower.starts_with(word));
            let looks_real = &found["op"] == "="
                || !found["quote"].is_empty()
                || value.chars().any(|c| c.is_ascii_digit());
            !harmless && value.chars().count() >= 4 && looks_real
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_secrets() {
        for line in [
            "key is sk-abcdefghijklmnop1234",
            "gsk_abcdefghijklmnop1234",
            "postgres://admin:hunter2@db.example.com/app",
            "Password: hunter2",
            "password=sunshine",
            "- **api key**: `abcdef`",
            "-----BEGIN RSA PRIVATE KEY-----",
        ] {
            assert!(has_secret_literal(line), "missed: {line}");
        }
    }

    #[test]
    fn leaves_normal_text_alone() {
        for line in [
            "password: ${TEST_USER_PASS}",
            "user: TEST_USER_EMAIL, TEST_USER_PASS",
            "password: TEST_USER_PASS",
            "Password: required, 8+ characters",
            "Given a wrong password, when they log in, then \"Invalid email or password\" shows",
            "fill label=Password with `wrong-pass-123`",
            "password: wrong-pass-123",
            "http://localhost:3000/login",
            "The reset token expires after 30 minutes",
        ] {
            assert!(!has_secret_literal(line), "false alarm: {line}");
        }
    }
}
