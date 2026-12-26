//! `qa-agent-functional` Rig agent and Axum service (`POST /v1/agents/functional/plan`).

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use qa_core::types::AgentKind;
use qa_llm::BudgetLimits;

use crate::agents::{
    AgentBackend, AgentHealth, FunctionalPlan, FunctionalPlanOutcome, GateAttemptOutcome,
    empty_telemetry, run_with_gate, validate_functional_plan,
};
use crate::error::AgentError;
use crate::prompts::{FunctionalPlanRequest, RolePackStore, build_functional_prompt};

/// Rig-backed Functional Testing planner (`FT-*` cases).
#[derive(Clone)]
pub struct FunctionalAgent {
    roles: RolePackStore,
    backend: AgentBackend,
    budget: BudgetLimits,
}

impl FunctionalAgent {
    /// Constructs a new `FunctionalAgent` from validated role packs, model backend, and token budget.
    #[must_use]
    pub fn new(roles: RolePackStore, backend: AgentBackend, budget: BudgetLimits) -> Self {
        Self {
            roles,
            backend,
            budget,
        }
    }

    /// Returns `true` when this agent shares a `(provider, model)` backend with `security`.
    #[must_use]
    pub fn shares_planner_model(&self) -> bool {
        self.backend.shares_planner_model()
    }

    /// Returns health metadata for this service (`role_pack_hash`, `custom_roles`, `no_ai`).
    #[must_use]
    pub fn health(&self) -> AgentHealth {
        let pack = self.roles.for_agent(AgentKind::Functional);
        AgentHealth {
            status: "ok".to_owned(),
            agent: AgentKind::Functional.to_string(),
            role_pack_hash: pack.role_pack_hash().to_owned(),
            custom_roles: pack.custom_roles,
            no_ai: self.backend.is_no_ai(),
        }
    }

    /// Plans `FT-*` functional cases after enforcing `RoleAck`, `DocAck`, and case gates.
    ///
    /// Allows 1 retry on gate failure before falling back to `DocCoverageIncomplete`.
    ///
    /// # Errors
    /// Returns [`AgentError`] only if model wiring itself is misconfigured; LLM/gate failures
    /// degrade deterministically to [`FunctionalPlanOutcome::DocCoverageIncomplete`].
    pub async fn plan(
        &self,
        req: &FunctionalPlanRequest,
    ) -> Result<FunctionalPlanOutcome, AgentError> {
        let pack = self.roles.for_agent(AgentKind::Functional);
        let custom_roles = pack.custom_roles;

        if self.backend.is_no_ai() {
            return Ok(FunctionalPlanOutcome::DocCoverageIncomplete {
                doc_coverage_incomplete: true,
                cases: Vec::new(),
                reasons: vec!["--no-ai enabled; deterministic built-in rules only".to_owned()],
                telemetry: empty_telemetry(AgentKind::Functional),
                custom_roles,
                attempts: 0,
            });
        }

        let base_prompt = build_functional_prompt(req, pack);
        let outcome = run_with_gate::<FunctionalPlan, _>(
            AgentKind::Functional,
            &self.backend,
            pack,
            self.budget,
            base_prompt,
            |plan| validate_functional_plan(plan, req, pack),
        )
        .await?;

        Ok(match outcome {
            GateAttemptOutcome::Passed {
                value,
                telemetry,
                attempts,
            } => FunctionalPlanOutcome::Accepted {
                plan: value,
                telemetry,
                custom_roles,
                attempts,
            },
            GateAttemptOutcome::Failed {
                reasons,
                telemetry,
                attempts,
            } => FunctionalPlanOutcome::DocCoverageIncomplete {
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

/// Builds the standalone Axum router for the `qa-agent-functional` microservice.
pub fn functional_router(agent: Arc<FunctionalAgent>) -> Router {
    Router::new()
        .route("/v1/agents/functional/plan", post(handle_plan))
        .route("/health", get(handle_health))
        .with_state(agent)
}

pub(crate) async fn handle_plan(
    State(agent): State<Arc<FunctionalAgent>>,
    Json(req): Json<FunctionalPlanRequest>,
) -> Result<Json<FunctionalPlanOutcome>, (StatusCode, String)> {
    agent
        .plan(&req)
        .await
        .map(Json)
        .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))
}

async fn handle_health(State(agent): State<Arc<FunctionalAgent>>) -> Json<AgentHealth> {
    Json(agent.health())
}
