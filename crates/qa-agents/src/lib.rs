//! Role pack loader, Read-Before-Work gates (`RoleAck` -> `DocAck`/`ReportAck`), and the three
//! Rig `0.47.1` agent microservices (`functional`, `security`, `report`).
//!
//! - [`prompts`]: compile-time + `--roles-dir` role-pack verification, SHA-256 manifests, and prompt builders
//! - [`agents`]: `FunctionalAgent`, `SecurityAgent`, `ReportAgent`, deterministic gates, and Axum routers
//! - [`orchestrator`]: unified `AgentClient` (`InProcessAgentClient`, `HttpAgentClient`) and `AgentOrchestrator`
//! - [`error`]: `AgentInitError` and `AgentError`

pub mod agents;
pub mod error;
pub mod orchestrator;
pub mod prompts;

pub use agents::functional::{FunctionalAgent, functional_router};
pub use agents::report::{ReportAgent, render_fallback_html, report_router};
pub use agents::security::{SecurityAgent, security_router};
pub use agents::{
    AgentBackend, AgentHealth, FunctionalPlan, FunctionalPlanOutcome, MAX_DOMAIN_RETRIES,
    MAX_WRONG_LOGINS, ReportOutcome, SecurityPlan, SecurityPlanOutcome, SharedCassetteHarness,
    merge_req_coverage, validate_functional_plan, validate_report_output, validate_security_plan,
};
pub use error::{AgentError, AgentInitError};
pub use orchestrator::{
    AgentClient, AgentOrchestrator, AgentServiceEndpoints, BoxFuture, HttpAgentClient,
    InProcessAgentClient, OrchestrationSummary, agents_router,
};
pub use prompts::{
    CookieObservation, CrawlMap, CrawledPage, FunctionalPlanRequest, HeaderCookieFacts,
    HeaderObservation, LoadedRolePack, ReportRequest, RolePackStore, RuleSummary,
    SecurityPlanRequest, build_functional_prompt, build_gate_retry_prompt, build_report_prompt,
    build_security_prompt, is_local_or_staging,
};
