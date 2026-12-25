//! `qa-agent-report` Rig agent, Axum service (`POST /v1/agents/report/generate`), and fallback HTML.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use qa_core::types::{AgentKind, ReportOutput, VerdictStatus};
use qa_core::verify::{DISCLAIMER, active_banners, overall_status};
use qa_llm::{BudgetLimits, Redactor};

use crate::agents::{
    AgentBackend, AgentHealth, GateAttemptOutcome, ReportOutcome, empty_telemetry, run_with_gate,
    validate_report_output,
};
use crate::error::AgentError;
use crate::prompts::{ReportRequest, RolePackStore, build_report_prompt};

/// Rig-backed Report Generation synthesizer (`ReportOutput` + static `report.html`).
#[derive(Clone)]
pub struct ReportAgent {
    roles: RolePackStore,
    backend: AgentBackend,
    budget: BudgetLimits,
}

impl ReportAgent {
    /// Constructs a new `ReportAgent` from validated role packs, model backend, and token budget.
    #[must_use]
    pub fn new(roles: RolePackStore, backend: AgentBackend, budget: BudgetLimits) -> Self {
        Self {
            roles,
            backend,
            budget,
        }
    }

    /// Returns health metadata for this service (`role_pack_hash`, `custom_roles`, `no_ai`).
    #[must_use]
    pub fn health(&self) -> AgentHealth {
        let pack = self.roles.for_agent(AgentKind::Report);
        AgentHealth {
            status: "ok".to_owned(),
            agent: AgentKind::Report.to_string(),
            role_pack_hash: pack.role_pack_hash().to_owned(),
            custom_roles: pack.custom_roles,
            no_ai: self.backend.is_no_ai(),
        }
    }

    /// Generates and verifies `ReportOutput` against `RunRecord` (`verify_report`), retrying once
    /// before returning [`ReportOutcome::FallbackUsed`] with a deterministic static HTML report.
    ///
    /// # Errors
    /// Returns [`AgentError`] only if model wiring itself is misconfigured; LLM/gate failures
    /// degrade deterministically to [`ReportOutcome::FallbackUsed`].
    pub async fn generate(&self, req: &ReportRequest) -> Result<ReportOutcome, AgentError> {
        let pack = self.roles.for_agent(AgentKind::Report);
        let custom_roles = pack.custom_roles;

        if self.backend.is_no_ai() {
            let fallback_html = render_fallback_html(req, false);
            return Ok(ReportOutcome::FallbackUsed {
                report_fallback_used: true,
                fallback_html,
                reasons: vec![
                    "--no-ai enabled; deterministic fallback HTML report used".to_owned(),
                ],
                telemetry: empty_telemetry(AgentKind::Report),
                custom_roles,
                attempts: 0,
            });
        }

        let base_prompt = build_report_prompt(req, pack);
        let outcome = run_with_gate::<ReportOutput, _>(
            AgentKind::Report,
            &self.backend,
            pack,
            self.budget,
            base_prompt,
            |report| validate_report_output(report, req, pack),
        )
        .await?;

        Ok(match outcome {
            GateAttemptOutcome::Passed {
                value,
                telemetry,
                attempts,
            } => ReportOutcome::Accepted {
                report: Box::new(value),
                telemetry,
                custom_roles,
                attempts,
            },
            GateAttemptOutcome::Failed {
                reasons,
                telemetry,
                attempts,
            } => ReportOutcome::FallbackUsed {
                report_fallback_used: true,
                fallback_html: render_fallback_html(req, true),
                reasons,
                telemetry,
                custom_roles,
                attempts,
            },
        })
    }
}

/// Builds a deterministic static HTML fallback report compliant with `verify_report::html_is_static`.
#[must_use]
pub fn render_fallback_html(req: &ReportRequest, stamp_fallback_banner: bool) -> String {
    let run = &req.run;
    let redactor = Redactor::default().with_secrets(req.secrets.iter().map(String::as_str));
    let status = overall_status(run);
    let banners = active_banners(run);

    let mut banner_html = String::new();
    if stamp_fallback_banner {
        banner_html.push_str("<p class=\"warn\"><b>REPORT FALLBACK USED</b>: AI report synthesis failed verification; rendered deterministic template.</p>");
    }
    for b in banners {
        let _ = write!(
            banner_html,
            "<p class=\"warn\"><b>{}</b></p>",
            escape(b.text())
        );
    }

    let mut findings_html = String::new();
    for v in run
        .verdicts
        .iter()
        .filter(|v| !matches!(v.status, VerdictStatus::Pass | VerdictStatus::Skipped))
    {
        let sev = v.severity.map_or_else(
            || "unrated".to_owned(),
            |s| format!("{s:?}").to_ascii_lowercase(),
        );
        let rule = v.rule_id.as_deref().unwrap_or("-");
        let ev = redactor.scrub(&v.evidence);
        let _ = write!(
            findings_html,
            "<div class=\"card\"><b>{}</b> [{} / {} / {}]<p>{}</p></div>",
            escape(v.case_id.as_str()),
            escape(&sev),
            escape(&format!("{:?}", v.status).to_ascii_lowercase()),
            escape(rule),
            escape(&ev)
        );
    }
    if findings_html.is_empty() {
        findings_html.push_str("<p>No failing or manual-review findings recorded.</p>");
    }

    let mut blocked_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for b in &run.blocked_hosts {
        *blocked_counts.entry(&b.host).or_default() += 1;
    }
    let mut blocked_html = String::new();
    for (host, count) in blocked_counts {
        let _ = write!(
            blocked_html,
            "<li><code>{}</code> ({count} blocked)</li>",
            escape(host)
        );
    }
    if blocked_html.is_empty() {
        blocked_html.push_str("<li>Nothing was blocked.</li>");
    }

    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>QA Report: {}</title>\
         <style>body{{font:15px/1.5 system-ui,sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem;color:#1b1f23}}\
         .warn{{background:#fff8c5;border:1px solid #d4a72c;padding:.6rem 1rem;border-radius:6px}}\
         .card{{border:1px solid #d0d7de;border-radius:6px;padding:.6rem 1rem;margin:.6rem 0}}</style></head>\
         <body><h1>Website QA &amp; Safety Report</h1>\
         <p>Run: <code>{}</code> &middot; Tier: {:?} &middot; Outcome: {:?} &middot; Pages crawled: {}</p>\
         {banner_html}\
         <p><strong>{}</strong></p>\
         <h2>Findings</h2>{findings_html}\
         <h2>Blocked by the guard</h2><ul>{blocked_html}</ul>\
         <h2>Not checked</h2><p>{}</p></body></html>",
        escape(&req.doc.front.app),
        escape(&run.run_id),
        run.profile.tier,
        status,
        run.pages_crawled,
        escape(DISCLAIMER),
        escape(
            "Access control between distinct user accounts and checks skipped by mode or fallback."
        ),
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Builds the standalone Axum router for the `qa-agent-report` microservice.
pub fn report_router(agent: Arc<ReportAgent>) -> Router {
    Router::new()
        .route("/v1/agents/report/generate", post(handle_generate))
        .route("/health", get(handle_health))
        .with_state(agent)
}

pub(crate) async fn handle_generate(
    State(agent): State<Arc<ReportAgent>>,
    Json(req): Json<ReportRequest>,
) -> Result<Json<ReportOutcome>, (StatusCode, String)> {
    agent
        .generate(&req)
        .await
        .map(Json)
        .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn handle_health(State(agent): State<Arc<ReportAgent>>) -> Json<AgentHealth> {
    Json(agent.health())
}
