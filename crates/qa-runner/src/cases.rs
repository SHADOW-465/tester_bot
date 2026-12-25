//! Running test cases: functional first, then the saved login, then security.

use qa_core::types::{CaseMode, FunctionalCase, RunMode, SecurityCase, Step, TestCase};
use qa_rules::{Finding, Outcome};
use serde::Serialize;
use serde_json::Value;

use crate::sidecar::Sidecar;

/// Looks up an environment variable for a `${NAME}` placeholder. Tests pass their own.
pub type Env<'a> = &'a (dyn Fn(&str) -> Option<String> + Sync);

/// The real environment.
#[must_use]
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Runs every functional case, saves the logged-in state, then runs every security case with it.
/// One finding per case, in that order. A sidecar failure on one case doesn't stop the others.
pub async fn run_cases(
    sidecar: &Sidecar,
    functional: &[FunctionalCase],
    security: &[SecurityCase],
    mode: RunMode,
    env: Env<'_>,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    for case in functional {
        findings.push(run_case(sidecar, case, mode, env).await);
    }
    // Without it, security cases run logged out, which they report themselves.
    let saved = sidecar.save_state().await;
    for case in security {
        let mut finding = run_case(sidecar, case, mode, env).await;
        if saved.is_err() && finding.outcome != Outcome::Passed {
            finding
                .evidence
                .push_str(" (the logged-in state could not be saved)");
        }
        findings.push(finding);
    }
    findings
}

/// Runs one case and turns the result into a finding for `qa_rules::decide`.
pub async fn run_case<S: Step + Serialize>(
    sidecar: &Sidecar,
    case: &TestCase<S>,
    mode: RunMode,
    env: Env<'_>,
) -> Finding {
    let (outcome, evidence) = match prepare(case, mode, env) {
        Err(reason) => (Outcome::Skipped, reason),
        Ok((steps, secrets)) => {
            let security = S::AGENT == qa_core::types::AgentKind::Security;
            match sidecar.run_steps(security, &steps).await {
                Ok(run) if run.passed => (
                    Outcome::Passed,
                    format!("All {} steps passed.", case.steps.len()),
                ),
                Ok(run) => {
                    let at = run.failed_step.map_or(0, |i| i + 1);
                    let why = redact(run.error.as_deref().unwrap_or("no reason given"), &secrets);
                    let outcome = if run.blocked {
                        Outcome::Blocked
                    } else {
                        Outcome::Failed
                    };
                    (outcome, format!("Step {at} failed: {why}"))
                }
                Err(error) => (
                    Outcome::NeedsReview,
                    format!(
                        "The browser could not run this case: {}",
                        redact(&error.to_string(), &secrets)
                    ),
                ),
            }
        }
    };
    finding_for(case, outcome, evidence)
}

/// The finding's rule or requirement comes from the case's `source`.
fn finding_for<S: Step>(case: &TestCase<S>, outcome: Outcome, evidence: String) -> Finding {
    let is_requirement = ["FR-", "SR-", "DR-"]
        .iter()
        .any(|p| case.source.starts_with(p));
    Finding {
        case_id: case.id.clone(),
        rule_id: (!is_requirement).then(|| case.source.clone()),
        requirement: is_requirement.then(|| (case.source.clone(), case.priority)),
        outcome,
        evidence,
    }
}

/// Checks the case may run, and fills in its placeholders. Returns the steps and the secret values used.
fn prepare<S: Step + Serialize>(
    case: &TestCase<S>,
    mode: RunMode,
    env: Env<'_>,
) -> Result<(Value, Vec<String>), String> {
    case.validate()
        .map_err(|e| format!("The case is not valid: {e}"))?;
    if mode == RunMode::Read && case.mode == CaseMode::Full {
        return Err("This case needs full mode and the run is read-only.".to_owned());
    }
    let mut steps =
        serde_json::to_value(&case.steps).map_err(|_| "The steps could not be read.".to_owned())?;
    let mut secrets = Vec::new();
    fill(&mut steps, env, &mut secrets)?;
    Ok((steps, secrets))
}

/// Replaces every `${NAME}` in the strings of `value` with the environment variable's value.
fn fill(value: &mut Value, env: Env<'_>, secrets: &mut Vec<String>) -> Result<(), String> {
    match value {
        Value::String(text) => {
            // Scan on from after each value, so a value holding `${` is never expanded again.
            let mut from = 0;
            while let Some(offset) = text[from..].find("${") {
                let start = from + offset;
                let Some(length) = text[start..].find('}') else {
                    break;
                };
                let name = text[start + 2..start + length].to_owned();
                let found = env(&name)
                    .ok_or_else(|| format!("{name} is not set, so this case was not run."))?;
                text.replace_range(start..=start + length, &found);
                from = start + found.len();
                if !found.is_empty() {
                    secrets.push(found);
                }
            }
            Ok(())
        }
        Value::Array(items) => items
            .iter_mut()
            .try_for_each(|item| fill(item, env, secrets)),
        Value::Object(map) => map
            .values_mut()
            .try_for_each(|item| fill(item, env, secrets)),
        _ => Ok(()),
    }
}

/// Never let a password or key into evidence.
fn redact(text: &str, secrets: &[String]) -> String {
    secrets.iter().fold(text.to_owned(), |text, secret| {
        text.replace(secret.as_str(), "***")
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn functional(json: &Value) -> FunctionalCase {
        serde_json::from_value(json.clone()).unwrap()
    }

    #[test]
    fn c1_5_placeholders_are_filled_and_remembered_for_redaction() {
        let vars = HashMap::from([
            ("TEST_USER_EMAIL", "a@b.test"),
            ("TEST_USER_PASS", "hunter2"),
        ]);
        let env = |name: &str| vars.get(name).map(|v| (*v).to_owned());
        let case = functional(&serde_json::json!({
            "id": "FT-LOGIN-01", "agent": "functional", "source": "FR-01", "priority": "P0", "mode": "full",
            "steps": [
                { "step": "fill", "target": "label=Email", "value": "${TEST_USER_EMAIL}" },
                { "step": "fill", "target": "label=Password", "value": "x${TEST_USER_PASS}y" },
                { "step": "assert_text", "value": "Dashboard" }
            ]
        }));
        let (steps, secrets) = prepare(&case, RunMode::Full, &env).unwrap();
        assert_eq!(steps[0]["value"], "a@b.test");
        assert_eq!(steps[1]["value"], "xhunter2y");
        assert_eq!(secrets, ["a@b.test", "hunter2"]);
        assert_eq!(
            redact("typed hunter2 into a@b.test", &secrets),
            "typed *** into ***"
        );
    }

    #[test]
    fn c1_5_a_missing_variable_skips_the_case_without_its_value() {
        let env = |_: &str| None;
        let case = functional(&serde_json::json!({
            "id": "FT-LOGIN-01", "agent": "functional", "source": "FR-01", "priority": "P0", "mode": "both",
            "steps": [
                { "step": "fill", "target": "label=Email", "value": "${TEST_USER_EMAIL}" },
                { "step": "assert_text", "value": "Dashboard" }
            ]
        }));
        let error = prepare(&case, RunMode::Read, &env).unwrap_err();
        assert_eq!(
            error,
            "TEST_USER_EMAIL is not set, so this case was not run."
        );
    }

    #[test]
    fn c2_mode_and_source() {
        let env = |_: &str| None;
        let case = functional(&serde_json::json!({
            "id": "FT-POST-01", "agent": "functional", "source": "POST-01", "priority": "P1", "mode": "full",
            "steps": [{ "step": "goto", "target": "/new" }, { "step": "assert_text", "value": "Saved" }]
        }));
        assert!(
            prepare(&case, RunMode::Read, &env)
                .unwrap_err()
                .contains("needs full mode")
        );
        let finding = finding_for(&case, Outcome::Failed, "x".into());
        assert_eq!(finding.rule_id.as_deref(), Some("POST-01"));
        assert_eq!(finding.requirement, None);

        let req = functional(&serde_json::json!({
            "id": "FT-A-01", "agent": "functional", "source": "FR-02", "priority": "P2", "mode": "both",
            "steps": [{ "step": "goto", "target": "/" }, { "step": "assert_text", "value": "Hi" }]
        }));
        let finding = finding_for(&req, Outcome::Passed, "x".into());
        assert_eq!(finding.rule_id, None);
        assert_eq!(
            finding.requirement,
            Some(("FR-02".to_owned(), qa_core::types::Priority::P2))
        );
    }
}
