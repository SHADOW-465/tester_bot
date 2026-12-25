//! `qa-agent-security` Rig agent and Axum service (`POST /v1/agents/security/plan`).

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use qa_core::types::AgentKind;
use qa_llm::BudgetLimits;

use crate::agents::{
    AgentBackend, AgentHealth, GateAttemptOutcome, SecurityPlan, SecurityPlanOutcome,
    empty_telemetry, run_with_gate, validate_security_plan,
};
use crate::error::AgentError;
use crate::prompts::{RolePackStore, SecurityPlanRequest, build_security_prompt};

/// Rig-backed Security Testing planner (`ST-*` cases).
#[derive(Clone)]
pub struct SecurityAgent {
    roles: RolePackStore,
    backend: AgentBackend,
    budget: BudgetLimits,
}

impl SecurityAgent {
    /// Constructs a new `SecurityAgent` from validated role packs, model backend, and token budget.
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
        let pack = self.roles.for_agent(AgentKind::Security);
        AgentHealth {
            status: "ok".to_owned(),
            agent: AgentKind::Security.to_string(),
            role_pack_hash: pack.role_pack_hash().to_owned(),
            custom_roles: pack.custom_roles,
            no_ai: self.backend.is_no_ai(),
        }
    }

    /// Plans `ST-*` security cases after enforcing `RoleAck`, `DocAck`, and safety/mode gates.
    ///
    /// Allows 1 retry on gate failure before falling back to `DocCoverageIncomplete`.
    ///
    /// # Errors
    /// Returns [`AgentError`] only if model wiring itself is misconfigured; LLM/gate failures
    /// degrade deterministically to [`SecurityPlanOutcome::DocCoverageIncomplete`].
    pub async fn plan(&self, req: &SecurityPlanRequest) -> Result<SecurityPlanOutcome, AgentError> {
        let pack = self.roles.for_agent(AgentKind::Security);
        let custom_roles = pack.custom_roles;

        if self.backend.is_no_ai() {
            return Ok(SecurityPlanOutcome::DocCoverageIncomplete {
                doc_coverage_incomplete: true,
                cases: Vec::new(),
                reasons: vec!["--no-ai enabled; deterministic built-in rules only".to_owned()],
                telemetry: empty_telemetry(AgentKind::Security),
                custom_roles,
                attempts: 0,
            });
        }

        let base_prompt = build_security_prompt(req, pack);
        let outcome = run_with_gate::<SecurityPlan, _>(
            AgentKind::Security,
            &self.backend,
            pack,
            self.budget,
            base_prompt,
            |plan| validate_security_plan(plan, req, pack),
        )
        .await?;

        Ok(match outcome {
            GateAttemptOutcome::Passed {
                value,
                telemetry,
                attempts,
            } => SecurityPlanOutcome::Accepted {
                plan: value,
                telemetry,
                custom_roles,
                attempts,
            },
            GateAttemptOutcome::Failed {
                reasons,
                telemetry,
                attempts,
            } => SecurityPlanOutcome::DocCoverageIncomplete {
                doc_coverage_incomplete: true,
                cases: Vec::new(),
                reasons,
                telemetry,
                custom_roles,
                attempts,
            },
        })
    }
}

/// Builds the standalone Axum router for the `qa-agent-security` microservice.
pub fn security_router(agent: Arc<SecurityAgent>) -> Router {
    Router::new()
        .route("/v1/agents/security/plan", post(handle_plan))
        .route("/health", get(handle_health))
        .with_state(agent)
}

pub(crate) async fn handle_plan(
    State(agent): State<Arc<SecurityAgent>>,
    Json(req): Json<SecurityPlanRequest>,
) -> Result<Json<SecurityPlanOutcome>, (StatusCode, String)> {
    agent
        .plan(&req)
        .await
        .map(Json)
        .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn handle_health(State(agent): State<Arc<SecurityAgent>>) -> Json<AgentHealth> {
    Json(agent.health())
}
