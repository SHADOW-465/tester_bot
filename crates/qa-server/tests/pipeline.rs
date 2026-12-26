//! The whole run, end to end, with real Node and Chromium against a local fixture site.
//! Needs `npm ci` and `npx playwright-core install chromium`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use qa_agents::{
    AgentClient, AgentError, BoxFuture, FunctionalPlanOutcome, FunctionalPlanRequest,
    ReportOutcome, ReportRequest, SecurityPlanOutcome, SecurityPlanRequest,
};
use qa_core::config::Provider;
use qa_core::types::{FunctionalCase, OverallStatus, RunState};
use qa_llm::AgentUsageRecord;
use qa_server::bridge::Agents;
use qa_server::pipeline::{Cancel, RunOptions, RunResult, run_pipeline};
use qa_server::store::RunDir;
use serde_json::{Value, json};

use common::{Site, doc, env, start_site, temp_dir};

fn options(doc: String) -> RunOptions {
    let mut options = RunOptions::new(doc);
    options.env = env();
    options.no_ai = true;
    options.max_seconds = 120;
    options
}

async fn run(options: RunOptions, name: &str) -> (RunResult, Value, String) {
    let out = temp_dir(name);
    let dir = RunDir::create(&out).unwrap();
    let result = run_pipeline(options, dir.clone(), Cancel::new()).await;
    let json = std::fs::read_to_string(dir.run_json()).unwrap();
    let html = std::fs::read_to_string(dir.report_html()).unwrap();
    (result, serde_json::from_str(&json).unwrap(), html)
}

fn verdict_status(file: &Value, case_id: &str) -> Option<String> {
    file["verdicts"]
        .as_array()?
        .iter()
        .find(|v| v["case_id"] == case_id)
        .map(|v| v["status"].as_str().unwrap_or_default().to_owned())
}

fn guard_hits(site: &Site) -> (usize, usize) {
    (
        site.log.lock().unwrap().len(),
        site.outside_log.lock().unwrap().len(),
    )
}

#[tokio::test]
async fn c2_3_no_ai_runs_end_to_end_and_writes_both_files() {
    let site = start_site().await;
    let (result, file, html) = run(options(doc(&site.url, "full")), "noai").await;

    assert_eq!(result.state, RunState::Completed, "{:?}", result.note);
    assert_eq!(result.overall, OverallStatus::FailedTierThreshold);
    assert_eq!(result.exit_code(), 1);
    assert_eq!(file["state"], "completed");
    assert_eq!(file["no_ai"], true);
    assert_eq!(
        verdict_status(&file, "CHK-EXP-01").as_deref(),
        Some("fail"),
        "{file:#}"
    );
    assert_eq!(verdict_status(&file, "CHK-HDR-01").as_deref(), Some("fail"));
    assert!(
        file["profile"]["app_types"].to_string().contains("saas"),
        "{}",
        file["profile"]
    );
    assert!(file["pages_crawled"].as_u64().unwrap() >= 3);
    assert_eq!(file["rule_pack_hashes"]["base"].as_str().unwrap().len(), 64);
    assert_eq!(file["custom_rules"], false);
    assert!(file["ended_at"].is_string());
    assert!(
        file["models"]["no_ai"].as_bool().unwrap_or(false),
        "{}",
        file["models"]
    );
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("This is a basic check, not a penetration test."));
    assert!(html.contains("REPORT FALLBACK USED"));

    // Nothing the page asked for outside the allowed host was sent.
    assert!(
        site.outside_log.lock().unwrap().is_empty(),
        "{:?}",
        site.outside_log.lock().unwrap()
    );
    let outside = format!("127.0.0.1:{}", site.outside_port);
    assert!(
        file["blocked_hosts"].to_string().contains(&outside),
        "{}",
        file["blocked_hosts"]
    );
    // No secret, cookie value or code reached disk.
    for text in [file.to_string(), html] {
        for secret in [common::PASSWORD, "s3cr3t-value", "hunter2"] {
            assert!(!text.contains(secret), "{secret} was saved");
        }
    }
    assert_eq!(guard_hits(&site).1, 0);
}

#[tokio::test]
async fn c2_2_a_live_site_without_a_code_is_rejected_before_any_request() {
    let mut options = options(doc("http://example.invalid/", "read"));
    options.env = env();
    let (result, file, html) = run(options, "rejected").await;
    assert_eq!(result.state, RunState::Rejected);
    assert_eq!(result.exit_code(), 2);
    assert_eq!(file["state"], "rejected");
    assert!(
        file["note"]
            .as_str()
            .unwrap()
            .contains("proof of ownership"),
        "{}",
        file["note"]
    );
    assert!(html.contains("REJECTED"));
    assert_eq!(file["requests_used"], 0);
}

#[tokio::test]
async fn c2_6_custom_rule_packs_are_flagged() {
    let rules = temp_dir("rules");
    std::fs::create_dir_all(&rules).unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../rules/access.yaml");
    let text = std::fs::read_to_string(source)
        .unwrap()
        .replace("severity: high", "severity: critical");
    std::fs::write(rules.join("access.yaml"), text).unwrap();
    let mut options = options(doc("http://example.invalid/", "read"));
    options.rules_dir = Some(rules);
    let (_, file, html) = run(options, "custom").await;
    assert_eq!(file["custom_rules"], true);
    assert!(html.contains("CUSTOM RULES"));
}

#[tokio::test]
async fn c2_7_the_page_limit_ends_the_run_incomplete_with_a_report() {
    let site = start_site().await;
    let mut options = options(doc(&site.url, "read"));
    options.max_pages = 1;
    let (result, file, html) = run(options, "limit").await;
    assert_eq!(result.state, RunState::Incomplete);
    assert_eq!(result.exit_code(), 3);
    assert!(
        file["note"].as_str().unwrap().contains("limit"),
        "{}",
        file["note"]
    );
    assert_eq!(file["pages_crawled"], 1);
    assert!(html.contains("INCOMPLETE"));
}

/// Canned answers instead of a model: the planner hands back one login case.
struct Canned;

fn usage() -> AgentUsageRecord {
    AgentUsageRecord::new(Provider::Groq, "canned".to_owned())
}

impl AgentClient for Canned {
    fn plan_functional<'a>(
        &'a self,
        _: &'a FunctionalPlanRequest,
    ) -> BoxFuture<'a, Result<FunctionalPlanOutcome, AgentError>> {
        let case: FunctionalCase = serde_json::from_value(json!({
            "id": "FT-LOGIN-01", "agent": "functional", "source": "LOGIN-01", "priority": "P0", "mode": "full",
            "steps": [
                { "step": "goto", "target": "/login" },
                { "step": "fill", "target": "label=Email", "value": "${QA_TEST_EMAIL}" },
                { "step": "fill", "target": "label=Password", "value": "${QA_TEST_PASS}" },
                { "step": "click", "target": "role=button[name='Log in']" },
                { "step": "assert_url", "value": "/dashboard" },
                { "step": "assert_text", "value": "Dashboard" }
            ]
        }))
        .unwrap();
        Box::pin(async move {
            Ok(FunctionalPlanOutcome::DocCoverageIncomplete {
                doc_coverage_incomplete: true,
                cases: vec![case],
                reasons: vec!["canned".to_owned()],
                telemetry: usage(),
                custom_roles: false,
                attempts: 1,
            })
        })
    }

    fn plan_security<'a>(
        &'a self,
        _: &'a SecurityPlanRequest,
    ) -> BoxFuture<'a, Result<SecurityPlanOutcome, AgentError>> {
        Box::pin(async move {
            Ok(SecurityPlanOutcome::DocCoverageIncomplete {
                doc_coverage_incomplete: true,
                cases: vec![],
                reasons: vec!["canned".to_owned()],
                telemetry: usage(),
                custom_roles: false,
                attempts: 1,
            })
        })
    }

    fn generate_report<'a>(
        &'a self,
        _: &'a ReportRequest,
    ) -> BoxFuture<'a, Result<ReportOutcome, AgentError>> {
        Box::pin(async move {
            Ok(ReportOutcome::FallbackUsed {
                report_fallback_used: true,
                fallback_html: String::new(),
                reasons: vec!["canned".to_owned()],
                telemetry: usage(),
                custom_roles: false,
                attempts: 2,
            })
        })
    }
}

#[tokio::test]
async fn c2_4_and_c2_5_agent_cases_run_and_failed_planning_and_reports_are_flagged() {
    let site = start_site().await;
    let mut options = options(doc(&site.url, "full"));
    options.no_ai = false;
    options.agents = Some(Agents::Custom(Arc::new(Canned)));
    let (result, file, html) = run(options, "canned").await;

    assert_eq!(result.state, RunState::Completed, "{:?}", result.note);
    assert_eq!(
        verdict_status(&file, "FT-LOGIN-01").as_deref(),
        Some("pass"),
        "{file:#}"
    );
    assert_eq!(file["doc_coverage_incomplete"], true);
    assert_eq!(file["report_fallback_used"], true);
    assert!(html.contains("DOC COVERAGE INCOMPLETE"), "no banner");
    assert!(html.contains("REPORT FALLBACK USED"));
    assert!(
        file["models"]["agents"].to_string().contains("canned"),
        "{}",
        file["models"]
    );
    // The case ran as a logged-in user, and no secret reached disk.
    assert!(site.log.lock().unwrap().iter().any(|l| l == "POST /login"));
    assert!(!file.to_string().contains(common::PASSWORD));
}

/// An agent that never answers, to stand in for a model that is far too slow.
struct Stuck {
    planners: bool,
}

impl AgentClient for Stuck {
    fn plan_functional<'a>(
        &'a self,
        req: &'a FunctionalPlanRequest,
    ) -> BoxFuture<'a, Result<FunctionalPlanOutcome, AgentError>> {
        if self.planners {
            Box::pin(std::future::pending())
        } else {
            Canned.plan_functional(req)
        }
    }

    fn plan_security<'a>(
        &'a self,
        req: &'a SecurityPlanRequest,
    ) -> BoxFuture<'a, Result<SecurityPlanOutcome, AgentError>> {
        if self.planners {
            Box::pin(std::future::pending())
        } else {
            Canned.plan_security(req)
        }
    }

    fn generate_report<'a>(
        &'a self,
        _: &'a ReportRequest,
    ) -> BoxFuture<'a, Result<ReportOutcome, AgentError>> {
        Box::pin(std::future::pending())
    }
}

#[tokio::test]
async fn c2_10_planners_that_run_out_of_time_do_not_cost_the_built_in_checks() {
    let site = start_site().await;
    let mut options = options(doc(&site.url, "full"));
    options.no_ai = false;
    options.max_seconds = 24;
    options.agents = Some(Agents::Custom(Arc::new(Stuck { planners: true })));
    let (result, file, html) = run(options, "stuck-planners").await;

    assert_eq!(result.state, RunState::Completed, "{:?}", result.note);
    assert!(
        !file["verdicts"].as_array().unwrap().is_empty(),
        "the built-in checks must still run"
    );
    assert_eq!(file["doc_coverage_incomplete"], true);
    assert!(html.contains("DOC COVERAGE INCOMPLETE"));
}

#[tokio::test]
async fn c2_11_a_report_agent_that_runs_out_of_time_gives_way_to_the_code_report() {
    let site = start_site().await;
    let mut options = options(doc(&site.url, "full"));
    options.no_ai = false;
    options.max_seconds = 24;
    options.agents = Some(Agents::Custom(Arc::new(Stuck { planners: false })));
    let (result, file, html) = run(options, "stuck-report").await;

    assert_eq!(result.state, RunState::Completed, "{:?}", result.note);
    assert_eq!(file["report_fallback_used"], true);
    assert!(html.contains("REPORT FALLBACK USED"));
}

#[tokio::test]
async fn c2_8_the_verdict_comes_from_code_not_the_agent() {
    let site = start_site().await;
    let mut options = options(doc(&site.url, "full"));
    options.no_ai = false;
    options.agents = Some(Agents::Custom(Arc::new(Canned)));
    let (_, file, _) = run(options, "verdicts").await;
    for verdict in file["verdicts"].as_array().unwrap() {
        let status = verdict["status"].as_str().unwrap();
        let known = [
            "pass",
            "fail",
            "blocked",
            "skipped",
            "needs_review",
            "known",
        ];
        assert!(known.contains(&status), "{status}");
        if status == "fail" {
            assert_ne!(verdict["evidence"].as_str().unwrap(), "");
        }
    }
}

#[cfg(windows)]
fn browser_processes() -> usize {
    ["chrome-headless-shell.exe", "chrome.exe"]
        .iter()
        .map(|name| {
            let output = std::process::Command::new("tasklist")
                .args(["/FO", "CSV", "/NH", "/FI", &format!("IMAGENAME eq {name}")])
                .output()
                .unwrap();
            String::from_utf8_lossy(&output.stdout)
                .matches(name)
                .count()
        })
        .sum()
}

#[tokio::test]
async fn c3_ctrl_c_writes_an_incomplete_report_and_leaves_no_browser_behind() {
    let site = start_site().await;
    let hang = format!("{}hang", site.url);
    let mut options = options(doc(&hang, "read"));
    options.max_seconds = 300;
    let out = temp_dir("cancel");
    let dir = RunDir::create(&out).unwrap();
    let cancel = Cancel::new();
    let task = tokio::spawn(run_pipeline(options, dir.clone(), cancel.clone()));
    // Long enough for the browser to start and the first page to be requested.
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        if site.log.lock().unwrap().iter().any(|l| l == "GET /hang") {
            break;
        }
    }
    assert!(
        site.log.lock().unwrap().iter().any(|l| l == "GET /hang"),
        "the browser never reached the page"
    );
    cancel.cancel();
    let result = tokio::time::timeout(Duration::from_secs(60), task)
        .await
        .expect("the run stopped")
        .unwrap();

    assert_eq!(result.state, RunState::Incomplete);
    assert_eq!(
        result.note.as_deref(),
        Some("Stopped by the user (Ctrl+C).")
    );
    assert_eq!(result.exit_code(), 3);
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.run_json()).unwrap()).unwrap();
    assert_eq!(file["state"], "incomplete");
    assert!(
        std::fs::read_to_string(dir.report_html())
            .unwrap()
            .contains("INCOMPLETE")
    );

    #[cfg(windows)]
    {
        for _ in 0..40 {
            if browser_processes() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert_eq!(browser_processes(), 0, "a browser process was left running");
    }
}
