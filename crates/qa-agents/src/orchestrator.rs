//! In-process and HTTP microservice orchestrator for the 3 Rig agents (`functional`, `security`, `report`).

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use qa_core::types::AgentKind;
use qa_llm::{AgentUsageRecord, BudgetLimits, RunLlmTelemetry};

use crate::agents::functional::FunctionalAgent;
use crate::agents::report::ReportAgent;
use crate::agents::security::SecurityAgent;
use crate::agents::{
    AgentBackend, AgentHealth, FunctionalPlanOutcome, ReportOutcome, SecurityPlanOutcome,
};
use crate::error::AgentError;
use crate::prompts::{FunctionalPlanRequest, ReportRequest, RolePackStore, SecurityPlanRequest};

/// Boxed future alias for object-safe async agent dispatch across in-process and HTTP modes.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Transport abstraction allowing `qa-server` (`#11`) to invoke agents either in-process
/// or over HTTP microservices (`--mode microservices`).
pub trait AgentClient: Send + Sync {
    /// Plans `FT-*` functional test cases (`POST /v1/agents/functional/plan`).
    fn plan_functional<'a>(
        &'a self,
        req: &'a FunctionalPlanRequest,
    ) -> BoxFuture<'a, Result<FunctionalPlanOutcome, AgentError>>;

    /// Plans `ST-*` security test cases (`POST /v1/agents/security/plan`).
    fn plan_security<'a>(
        &'a self,
        req: &'a SecurityPlanRequest,
    ) -> BoxFuture<'a, Result<SecurityPlanOutcome, AgentError>>;

    /// Generates `ReportOutput` and static `report.html` (`POST /v1/agents/report/generate`).
    fn generate_report<'a>(
        &'a self,
        req: &'a ReportRequest,
    ) -> BoxFuture<'a, Result<ReportOutcome, AgentError>>;
}

/// Single-machine in-process implementation running all 3 Rig agents directly.
#[derive(Clone)]
pub struct InProcessAgentClient {
    /// Functional agent instance.
    pub functional: Arc<FunctionalAgent>,
    /// Security agent instance.
    pub security: Arc<SecurityAgent>,
    /// Report agent instance.
    pub report: Arc<ReportAgent>,
}

impl InProcessAgentClient {
    /// Builds all 3 agents from a validated [`RolePackStore`], [`AgentBackend`], and [`BudgetLimits`].
    #[must_use]
    pub fn new(roles: RolePackStore, backend: AgentBackend, budget: BudgetLimits) -> Self {
        Self {
            functional: Arc::new(FunctionalAgent::new(roles.clone(), backend.clone(), budget)),
            security: Arc::new(SecurityAgent::new(roles.clone(), backend.clone(), budget)),
            report: Arc::new(ReportAgent::new(roles, backend, budget)),
        }
    }

    /// Returns `true` when `functional` and `security` share the same `(provider, model)`.
    #[must_use]
    pub fn shares_planner_model(&self) -> bool {
        self.functional.shares_planner_model()
    }
}

impl AgentClient for InProcessAgentClient {
    fn plan_functional<'a>(
        &'a self,
        req: &'a FunctionalPlanRequest,
    ) -> BoxFuture<'a, Result<FunctionalPlanOutcome, AgentError>> {
        Box::pin(self.functional.plan(req))
    }

    fn plan_security<'a>(
        &'a self,
        req: &'a SecurityPlanRequest,
    ) -> BoxFuture<'a, Result<SecurityPlanOutcome, AgentError>> {
        Box::pin(self.security.plan(req))
    }

    fn generate_report<'a>(
        &'a self,
        req: &'a ReportRequest,
    ) -> BoxFuture<'a, Result<ReportOutcome, AgentError>> {
        Box::pin(self.report.generate(req))
    }
}

/// Base URLs of the 3 standalone HTTP agent microservices (`deploy/docker-compose.microservices.yml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentServiceEndpoints {
    /// Base URL for `qa-agent-functional` (e.g. `http://127.0.0.1:8081`).
    pub functional_url: String,
    /// Base URL for `qa-agent-security` (e.g. `http://127.0.0.1:8082`).
    pub security_url: String,
    /// Base URL for `qa-agent-report` (e.g. `http://127.0.0.1:8083`).
    pub report_url: String,
}

impl AgentServiceEndpoints {
    /// Convenience constructor pointing all 3 services at a single shared base URL (such as
    /// [`agents_router`]).
    #[must_use]
    pub fn single(base_url: impl Into<String>) -> Self {
        let base = base_url.into();
        Self {
            functional_url: base.clone(),
            security_url: base.clone(),
            report_url: base,
        }
    }
}

/// HTTP microservice client dispatching requests to `qa-agent-{functional,security,report}`.
#[derive(Clone)]
pub struct HttpAgentClient {
    client: reqwest::Client,
    endpoints: AgentServiceEndpoints,
}

impl HttpAgentClient {
    /// Creates an HTTP client with system proxies disabled (`no_proxy`) and a 120s timeout.
    ///
    /// # Errors
    /// Fails if the underlying `reqwest::Client` cannot be constructed.
    pub fn new(endpoints: AgentServiceEndpoints) -> Result<Self, AgentError> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|err| AgentError::Http {
                endpoint: "client_init".to_owned(),
                status: None,
                message: err.to_string(),
            })?;
        Ok(Self { client, endpoints })
    }

    async fn post_json<Req, Resp>(&self, url: &str, body: &Req) -> Result<Resp, AgentError>
    where
        Req: serde::Serialize + Sync,
        Resp: serde::de::DeserializeOwned,
    {
        let resp = self
            .client
            .post(url)
            .json(body)
            .send()
            .await
            .map_err(|err| AgentError::Http {
                endpoint: url.to_owned(),
                status: None,
                message: err.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Http {
                endpoint: url.to_owned(),
                status: Some(status.as_u16()),
                message: text,
            });
        }
        resp.json::<Resp>().await.map_err(|err| AgentError::Http {
            endpoint: url.to_owned(),
            status: Some(status.as_u16()),
            message: format!("failed to decode response JSON: {err}"),
        })
    }

    /// Queries `GET /health` on one agent microservice.
    ///
    /// # Errors
    /// Returns [`AgentError::Http`] if the endpoint is unreachable or returns a non-2xx response.
    pub async fn health(&self, agent: AgentKind) -> Result<AgentHealth, AgentError> {
        let base = match agent {
            AgentKind::Functional => &self.endpoints.functional_url,
            AgentKind::Security => &self.endpoints.security_url,
            AgentKind::Report => &self.endpoints.report_url,
        };
        let url = format!("{}/health", base.trim_end_matches('/'));
        let resp = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|err| AgentError::Http {
                endpoint: url.clone(),
                status: None,
                message: err.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AgentError::Http {
                endpoint: url,
                status: Some(status.as_u16()),
                message: text,
            });
        }
        resp.json::<AgentHealth>()
            .await
            .map_err(|err| AgentError::Http {
                endpoint: url,
                status: Some(status.as_u16()),
                message: err.to_string(),
            })
    }
}

impl AgentClient for HttpAgentClient {
    fn plan_functional<'a>(
        &'a self,
        req: &'a FunctionalPlanRequest,
    ) -> BoxFuture<'a, Result<FunctionalPlanOutcome, AgentError>> {
        Box::pin(async move {
            let url = format!(
                "{}/v1/agents/functional/plan",
                self.endpoints.functional_url.trim_end_matches('/')
            );
            self.post_json(&url, req).await
        })
    }

    fn plan_security<'a>(
        &'a self,
        req: &'a SecurityPlanRequest,
    ) -> BoxFuture<'a, Result<SecurityPlanOutcome, AgentError>> {
        Box::pin(async move {
            let url = format!(
                "{}/v1/agents/security/plan",
                self.endpoints.security_url.trim_end_matches('/')
            );
            self.post_json(&url, req).await
        })
    }

    fn generate_report<'a>(
        &'a self,
        req: &'a ReportRequest,
    ) -> BoxFuture<'a, Result<ReportOutcome, AgentError>> {
        Box::pin(async move {
            let url = format!(
                "{}/v1/agents/report/generate",
                self.endpoints.report_url.trim_end_matches('/')
            );
            self.post_json(&url, req).await
        })
    }
}

#[derive(Clone)]
struct CombinedAgentState {
    functional: Arc<FunctionalAgent>,
    security: Arc<SecurityAgent>,
    report: Arc<ReportAgent>,
}

/// Combined Axum router serving all 3 agent endpoints + health routes on one listener.
pub fn agents_router(
    functional: Arc<FunctionalAgent>,
    security: Arc<SecurityAgent>,
    report: Arc<ReportAgent>,
) -> Router {
    let state = CombinedAgentState {
        functional,
        security,
        report,
    };
    Router::new()
        .route("/v1/agents/functional/plan", post(combined_functional_plan))
        .route("/v1/agents/security/plan", post(combined_security_plan))
        .route("/v1/agents/report/generate", post(combined_report_generate))
        .route("/health", get(combined_health))
        .route("/health/functional", get(health_functional))
        .route("/health/security", get(health_security))
        .route("/health/report", get(health_report))
        .with_state(state)
}

async fn combined_functional_plan(
    State(state): State<CombinedAgentState>,
    Json(req): Json<FunctionalPlanRequest>,
) -> Result<Json<FunctionalPlanOutcome>, (StatusCode, String)> {
    state
        .functional
        .plan(&req)
        .await
        .map(Json)
        .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn combined_security_plan(
    State(state): State<CombinedAgentState>,
    Json(req): Json<SecurityPlanRequest>,
) -> Result<Json<SecurityPlanOutcome>, (StatusCode, String)> {
    state
        .security
        .plan(&req)
        .await
        .map(Json)
        .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn combined_report_generate(
    State(state): State<CombinedAgentState>,
    Json(req): Json<ReportRequest>,
) -> Result<Json<ReportOutcome>, (StatusCode, String)> {
    state
        .report
        .generate(&req)
        .await
        .map(Json)
        .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn combined_health(State(state): State<CombinedAgentState>) -> Json<AgentHealth> {
    let f = state.functional.health();
    let s = state.security.health();
    let r = state.report.health();
    Json(AgentHealth {
        status: "ok".to_owned(),
        agent: "all".to_owned(),
        role_pack_hash: format!(
            "{}:{}:{}",
            f.role_pack_hash, s.role_pack_hash, r.role_pack_hash
        ),
        custom_roles: f.custom_roles || s.custom_roles || r.custom_roles,
        no_ai: f.no_ai && s.no_ai && r.no_ai,
    })
}

async fn health_functional(State(state): State<CombinedAgentState>) -> Json<AgentHealth> {
    Json(state.functional.health())
}

async fn health_security(State(state): State<CombinedAgentState>) -> Json<AgentHealth> {
    Json(state.security.health())
}

async fn health_report(State(state): State<CombinedAgentState>) -> Json<AgentHealth> {
    Json(state.report.health())
}

/// Accumulated flags and LLM telemetry across a coordinated 3-agent run.
#[derive(Debug, Clone, PartialEq)]
pub struct OrchestrationSummary {
    /// Combined per-agent LLM usage and shared-model flag for `run.json`.
    pub telemetry: RunLlmTelemetry,
    /// True if any agent loaded non-bundled role files (`CUSTOM ROLES`).
    pub custom_roles: bool,
    /// True if either `functional` or `security` failed the `DocAck` gate twice.
    pub doc_coverage_incomplete: bool,
    /// True if `report` failed `verify_report` twice (`REPORT FALLBACK USED`).
    pub report_fallback_used: bool,
}

/// High-level pipeline coordinator wrapping any [`AgentClient`] (in-process or HTTP).
pub struct AgentOrchestrator<C> {
    client: C,
    state: Mutex<OrchestrationSummary>,
}

impl<C: AgentClient> AgentOrchestrator<C> {
    /// Initializes an orchestrator with `no_ai` and `shared_planner_model` metadata.
    #[must_use]
    pub fn new(client: C, no_ai: bool, shared_planner_model: bool) -> Self {
        let telemetry = if no_ai {
            RunLlmTelemetry::deterministic_only()
        } else {
            RunLlmTelemetry::new(shared_planner_model)
        };
        Self {
            client,
            state: Mutex::new(OrchestrationSummary {
                telemetry,
                custom_roles: false,
                doc_coverage_incomplete: false,
                report_fallback_used: false,
            }),
        }
    }

    /// Runs `qa-agent-functional` and records its telemetry, `custom_roles`, and `doc_coverage_incomplete`.
    ///
    /// # Errors
    /// Propagates transport or configuration errors from the underlying [`AgentClient`].
    pub async fn plan_functional(
        &self,
        req: &FunctionalPlanRequest,
    ) -> Result<FunctionalPlanOutcome, AgentError> {
        let outcome = self.client.plan_functional(req).await?;
        match &outcome {
            FunctionalPlanOutcome::Accepted {
                telemetry,
                custom_roles,
                ..
            } => self.record_agent(
                AgentKind::Functional,
                telemetry.clone(),
                *custom_roles,
                false,
                false,
            ),
            FunctionalPlanOutcome::DocCoverageIncomplete {
                telemetry,
                custom_roles,
                ..
            } => self.record_agent(
                AgentKind::Functional,
                telemetry.clone(),
                *custom_roles,
                true,
                false,
            ),
        }
        Ok(outcome)
    }

    /// Runs `qa-agent-security` and records its telemetry, `custom_roles`, and `doc_coverage_incomplete`.
    ///
    /// # Errors
    /// Propagates transport or configuration errors from the underlying [`AgentClient`].
    pub async fn plan_security(
        &self,
        req: &SecurityPlanRequest,
    ) -> Result<SecurityPlanOutcome, AgentError> {
        let outcome = self.client.plan_security(req).await?;
        match &outcome {
            SecurityPlanOutcome::Accepted {
                telemetry,
                custom_roles,
                ..
            } => self.record_agent(
                AgentKind::Security,
                telemetry.clone(),
                *custom_roles,
                false,
                false,
            ),
            SecurityPlanOutcome::DocCoverageIncomplete {
                telemetry,
                custom_roles,
                ..
            } => self.record_agent(
                AgentKind::Security,
                telemetry.clone(),
                *custom_roles,
                true,
                false,
            ),
        }
        Ok(outcome)
    }

    /// Runs `qa-agent-report` and records its telemetry, `custom_roles`, and `report_fallback_used`.
    ///
    /// # Errors
    /// Propagates transport or configuration errors from the underlying [`AgentClient`].
    pub async fn generate_report(&self, req: &ReportRequest) -> Result<ReportOutcome, AgentError> {
        let outcome = self.client.generate_report(req).await?;
        match &outcome {
            ReportOutcome::Accepted {
                telemetry,
                custom_roles,
                ..
            } => self.record_agent(
                AgentKind::Report,
                telemetry.clone(),
                *custom_roles,
                false,
                false,
            ),
            ReportOutcome::FallbackUsed {
                telemetry,
                custom_roles,
                ..
            } => self.record_agent(
                AgentKind::Report,
                telemetry.clone(),
                *custom_roles,
                false,
                true,
            ),
        }
        Ok(outcome)
    }

    /// Returns a snapshot of accumulated telemetry and banner flags for `run.json`.
    #[must_use]
    pub fn summary(&self) -> OrchestrationSummary {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn record_agent(
        &self,
        agent: AgentKind,
        record: AgentUsageRecord,
        custom_roles: bool,
        doc_incomplete: bool,
        report_fallback: bool,
    ) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !guard.telemetry.no_ai {
            guard.telemetry.set_agent(agent, record);
        }
        guard.custom_roles |= custom_roles;
        guard.doc_coverage_incomplete |= doc_incomplete;
        guard.report_fallback_used |= report_fallback;
    }
}
