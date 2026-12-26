//! Shared agent output plans, Read-Before-Work gate validators, and Rig agent builders.

pub mod functional;
pub mod report;
pub mod security;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use qa_core::config::AgentModelConfig;
use qa_core::secrets::{has_known_secret, has_secret_literal};
use qa_core::types::{
    AgentKind, CaseMode, DocAck, FunctionalCase, FunctionalStep, Method, ReportOutput, RoleAck,
    RunMode, SecurityCase, SecurityStep, Step,
};
use qa_core::verify::{Rejection, verify_doc_ack, verify_report, verify_role_ack};
use qa_llm::{
    AgentUsageRecord, BudgetHook, BudgetLimits, CassetteRecorder, FallbackModelHandler, ModelHub,
    Redactor, TelemetryHandle, install_replay,
};
use rig::agent::{Agent, AgentBuilder};
use rig::cassette::effect_log::EffectLog;
use rig::effect::model_key;
use rig::handlers::Handlers;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::AgentError;
use crate::prompts::{
    FunctionalPlanRequest, LoadedRolePack, ReportRequest, SecurityPlanRequest, is_local_or_staging,
};

/// Maximum domain gate retries allowed after initial invalid `DocAck`/`ReportAck` answer.
pub const MAX_DOMAIN_RETRIES: usize = 1;

/// Maximum invalid login probes permitted across a security plan (`plan_v3.md` Section 2).
pub const MAX_WRONG_LOGINS: usize = 5;

/// Typed output expected from `qa-agent-functional`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FunctionalPlan {
    /// Stage A acknowledgement proving `TEAM_SOUL.md` and all 11 role files were read.
    pub role_ack: RoleAck,
    /// Stage B acknowledgement proving full `qa-doc.md` comprehension and requirement mapping.
    pub doc_ack: DocAck,
    /// Planned `FT-*` test cases.
    pub cases: Vec<FunctionalCase>,
}

/// Typed output expected from `qa-agent-security`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecurityPlan {
    /// Stage A acknowledgement proving `TEAM_SOUL.md` and all 11 role files were read.
    pub role_ack: RoleAck,
    /// Stage B acknowledgement proving full `qa-doc.md` comprehension and requirement mapping.
    pub doc_ack: DocAck,
    /// Planned `ST-*` test cases.
    pub cases: Vec<SecurityCase>,
}

/// Final outcome returned by `qa-agent-functional`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum FunctionalPlanOutcome {
    /// Passed Stage A + Stage B + case validation.
    Accepted {
        /// Validated plan containing `role_ack`, `doc_ack`, and `cases`.
        plan: FunctionalPlan,
        /// Token/model telemetry recorded across attempts.
        telemetry: AgentUsageRecord,
        /// True when `--roles-dir` differed from bundled role pack hashes (`CUSTOM ROLES`).
        custom_roles: bool,
        /// Total planning attempts executed (`1` or `2`).
        attempts: u32,
    },
    /// Rejected twice (or `--no-ai`/LLM failure): falls back to built-in rules (`DOC COVERAGE INCOMPLETE`).
    DocCoverageIncomplete {
        /// Always `true`, signaling `run.json` to attach the `DOC COVERAGE INCOMPLETE` banner.
        doc_coverage_incomplete: bool,
        /// Empty case list; only deterministic built-in rules execute.
        cases: Vec<FunctionalCase>,
        /// Deterministic gate rejection reasons or failure explanations.
        reasons: Vec<String>,
        /// Token/model telemetry recorded across attempts (zeroed in `--no-ai` mode).
        telemetry: AgentUsageRecord,
        /// True when `--roles-dir` differed from bundled role pack hashes.
        custom_roles: bool,
        /// Total attempts executed before degradation.
        attempts: u32,
    },
}

/// Final outcome returned by `qa-agent-security`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SecurityPlanOutcome {
    /// Passed Stage A + Stage B + case validation.
    Accepted {
        /// Validated plan containing `role_ack`, `doc_ack`, and `cases`.
        plan: SecurityPlan,
        /// Token/model telemetry recorded across attempts.
        telemetry: AgentUsageRecord,
        /// True when `--roles-dir` differed from bundled role pack hashes.
        custom_roles: bool,
        /// Total planning attempts executed (`1` or `2`).
        attempts: u32,
    },
    /// Rejected twice (or `--no-ai`/LLM failure): falls back to built-in rules (`DOC COVERAGE INCOMPLETE`).
    DocCoverageIncomplete {
        /// Always `true`, signaling `run.json` to attach the `DOC COVERAGE INCOMPLETE` banner.
        doc_coverage_incomplete: bool,
        /// Empty case list; only deterministic built-in rules execute.
        cases: Vec<SecurityCase>,
        /// Deterministic gate rejection reasons or failure explanations.
        reasons: Vec<String>,
        /// Token/model telemetry recorded across attempts.
        telemetry: AgentUsageRecord,
        /// True when `--roles-dir` differed from bundled role pack hashes.
        custom_roles: bool,
        /// Total attempts executed before degradation.
        attempts: u32,
    },
}

/// Final outcome returned by `qa-agent-report`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ReportOutcome {
    /// Passed `RoleAck`, `ReportAck`, and `verify_report` 1:1 fidelity checks.
    Accepted {
        /// Verified report output and static `html_body`.
        report: Box<ReportOutput>,
        /// Token/model telemetry recorded across attempts.
        telemetry: AgentUsageRecord,
        /// True when `--roles-dir` differed from bundled role pack hashes.
        custom_roles: bool,
        /// Total generation attempts executed (`1` or `2`).
        attempts: u32,
    },
    /// Rejected twice (or `--no-ai`/LLM failure): uses deterministic HTML report (`REPORT FALLBACK USED`).
    FallbackUsed {
        /// Always `true`, signaling `REPORT FALLBACK USED`.
        report_fallback_used: bool,
        /// Deterministic static HTML fallback report matching `verify_report::html_is_static`.
        fallback_html: String,
        /// Deterministic gate rejection reasons or failure explanations.
        reasons: Vec<String>,
        /// Token/model telemetry recorded across attempts.
        telemetry: AgentUsageRecord,
        /// True when `--roles-dir` differed from bundled role pack hashes.
        custom_roles: bool,
        /// Total attempts executed before falling back.
        attempts: u32,
    },
}

/// Execution backend backing `FunctionalAgent`, `SecurityAgent`, and `ReportAgent`.
#[derive(Clone)]
pub enum AgentBackend {
    /// Live or mock `ModelHub` from `qa-llm` (`--no-ai` when `hub.is_no_ai()` is true).
    Hub {
        /// Resolved per-agent model hub.
        hub: ModelHub,
        /// Optional shared cassette recorder capturing `EffectLog` dispatches.
        recorder: Option<CassetteRecorder>,
    },
    /// Deterministic offline replay backed by recorded `EffectLog` cassettes.
    Replay {
        /// Loaded `rig_cassette` `EffectLog`.
        log: Arc<EffectLog>,
        /// Per-agent `AgentModelConfig` used to initialize telemetry labels.
        configs: HashMap<AgentKind, AgentModelConfig>,
        /// Secret scrubber for error messages.
        redactor: Redactor,
    },
    /// Custom pre-populated Rig `Handlers` table (for specialized unit tests).
    CustomHandlers {
        /// Shared Rig handler table keyed by `model_key(format!("qa/{agent}"))`.
        handlers: Handlers,
        /// Per-agent `AgentModelConfig` used for telemetry and `temperature`/`max_tokens`.
        configs: HashMap<AgentKind, AgentModelConfig>,
        /// Optional pre-shared telemetry handles (e.g., shared with `FallbackModelHandler`).
        telemetries: HashMap<AgentKind, TelemetryHandle>,
        /// Secret scrubber.
        redactor: Redactor,
        /// Optional cassette recorder attached to `handlers`.
        recorder: Option<CassetteRecorder>,
    },
}

impl AgentBackend {
    /// Wraps a `ModelHub` without recording cassettes.
    #[must_use]
    pub fn from_hub(hub: ModelHub) -> Self {
        Self::Hub {
            hub,
            recorder: None,
        }
    }

    /// Wraps a `ModelHub` and records all dispatches into `recorder`.
    #[must_use]
    pub fn from_hub_recording(hub: ModelHub, recorder: CassetteRecorder) -> Self {
        Self::Hub {
            hub,
            recorder: Some(recorder),
        }
    }

    /// Builds an offline replay backend from a recorded [`EffectLog`].
    #[must_use]
    pub fn from_replay(
        log: EffectLog,
        configs: HashMap<AgentKind, AgentModelConfig>,
        redactor: Redactor,
    ) -> Self {
        Self::Replay {
            log: Arc::new(log),
            configs,
            redactor,
        }
    }

    /// Returns `true` when running in `--no-ai` deterministic-only mode.
    #[must_use]
    pub fn is_no_ai(&self) -> bool {
        matches!(self, Self::Hub { hub, .. } if hub.is_no_ai())
    }

    /// Returns `true` when `functional` and `security` share the same `(provider, model)`.
    #[must_use]
    pub fn shares_planner_model(&self) -> bool {
        match self {
            Self::Hub { hub, .. } => hub.shares_planner_model(),
            Self::Replay { configs, .. } | Self::CustomHandlers { configs, .. } => {
                match (
                    configs.get(&AgentKind::Functional),
                    configs.get(&AgentKind::Security),
                ) {
                    (Some(f), Some(s)) => f.provider == s.provider && f.model == s.model,
                    _ => false,
                }
            }
        }
    }

    /// Constructs a Rig `Agent` and `TelemetryHandle` for `agent`.
    pub(crate) fn build_agent(
        &self,
        agent_kind: AgentKind,
        preamble: &str,
        budget: BudgetLimits,
    ) -> Result<(Agent, TelemetryHandle, Redactor), AgentError> {
        let key_name = format!("qa/{agent_kind}");
        let key = model_key(&key_name);

        match self {
            Self::Hub { hub, recorder } => {
                let resolved = hub
                    .model_for(agent_kind)
                    .ok_or(AgentError::NoModelConfigured { agent: agent_kind })?;
                let telemetry = TelemetryHandle::new(
                    agent_kind,
                    resolved.config.provider,
                    resolved.config.model.clone(),
                    None,
                );
                let fallback = resolved
                    .config
                    .fallback_model
                    .clone()
                    .zip(resolved.fallback_model.clone());
                let handler = FallbackModelHandler::new(
                    agent_kind.to_string(),
                    resolved.model.clone(),
                    fallback,
                    telemetry.clone(),
                )
                .with_redactor(hub.redactor().clone());

                let handlers = Handlers::default();
                handlers
                    .register(key.clone(), handler)
                    .map_err(|err| AgentError::RigDispatch {
                        agent: agent_kind,
                        message: hub.redactor().scrub(&err.to_string()),
                    })?;
                if let Some(rec) = recorder {
                    handlers.record_to(rec.recorder());
                }
                let built = build_over_handlers(
                    handlers,
                    agent_kind,
                    key,
                    preamble,
                    &resolved.config,
                    budget,
                    telemetry.clone(),
                    hub.redactor(),
                );
                Ok((built, telemetry, hub.redactor().clone()))
            }
            Self::Replay {
                log,
                configs,
                redactor,
            } => {
                let cfg = configs
                    .get(&agent_kind)
                    .ok_or(AgentError::NoModelConfigured { agent: agent_kind })?;
                let telemetry =
                    TelemetryHandle::new(agent_kind, cfg.provider, cfg.model.clone(), None);
                let handlers = Handlers::default();
                install_replay(log, &handlers)?;
                let built = build_over_handlers(
                    handlers,
                    agent_kind,
                    key,
                    preamble,
                    cfg,
                    budget,
                    telemetry.clone(),
                    redactor,
                );
                Ok((built, telemetry, redactor.clone()))
            }
            Self::CustomHandlers {
                handlers,
                configs,
                telemetries,
                redactor,
                recorder,
            } => {
                let cfg = configs
                    .get(&agent_kind)
                    .ok_or(AgentError::NoModelConfigured { agent: agent_kind })?;
                let telemetry = telemetries.get(&agent_kind).cloned().unwrap_or_else(|| {
                    TelemetryHandle::new(agent_kind, cfg.provider, cfg.model.clone(), None)
                });
                if let Some(rec) = recorder {
                    handlers.record_to(rec.recorder());
                }
                let built = build_over_handlers(
                    handlers.clone(),
                    agent_kind,
                    key,
                    preamble,
                    cfg,
                    budget,
                    telemetry.clone(),
                    redactor,
                );
                Ok((built, telemetry, redactor.clone()))
            }
        }
    }
}

/// Optional shared `Handlers` + `CassetteRecorder` wrapper for recording multi-agent sessions
/// into a single `EffectLog` cleanly.
#[derive(Clone)]
pub struct SharedCassetteHarness {
    handlers: Handlers,
    recorder: CassetteRecorder,
    configs: Arc<Mutex<HashMap<AgentKind, AgentModelConfig>>>,
    telemetries: Arc<Mutex<HashMap<AgentKind, TelemetryHandle>>>,
    redactor: Redactor,
}

impl SharedCassetteHarness {
    /// Registers models from `hub` on one shared `Handlers` table with `CassetteRecorder` attached.
    ///
    /// # Errors
    /// Fails if any agent lacks a configured model or handler registration fails.
    pub fn from_hub(hub: &ModelHub) -> Result<Self, AgentError> {
        let handlers = Handlers::default();
        let recorder = CassetteRecorder::new();
        handlers.record_to(recorder.recorder());
        let mut configs = HashMap::new();
        let mut telemetries = HashMap::new();

        for agent in AgentKind::ALL {
            let resolved = hub
                .model_for(agent)
                .ok_or(AgentError::NoModelConfigured { agent })?;
            let key = model_key(&format!("qa/{agent}"));
            let telemetry = TelemetryHandle::new(
                agent,
                resolved.config.provider,
                resolved.config.model.clone(),
                None,
            );
            let fallback = resolved
                .config
                .fallback_model
                .clone()
                .zip(resolved.fallback_model.clone());
            let handler = FallbackModelHandler::new(
                agent.to_string(),
                resolved.model.clone(),
                fallback,
                telemetry.clone(),
            )
            .with_redactor(hub.redactor().clone());
            handlers
                .register(key, handler)
                .map_err(|err| AgentError::RigDispatch {
                    agent,
                    message: hub.redactor().scrub(&err.to_string()),
                })?;
            configs.insert(agent, resolved.config.clone());
            telemetries.insert(agent, telemetry);
        }

        Ok(Self {
            handlers,
            recorder,
            configs: Arc::new(Mutex::new(configs)),
            telemetries: Arc::new(Mutex::new(telemetries)),
            redactor: hub.redactor().clone(),
        })
    }

    /// Returns an [`AgentBackend`] sharing this harness's recorded handler table.
    #[must_use]
    pub fn backend(&self) -> AgentBackend {
        let configs = self
            .configs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let telemetries = self
            .telemetries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        AgentBackend::CustomHandlers {
            handlers: self.handlers.clone(),
            configs,
            telemetries,
            redactor: self.redactor.clone(),
            recorder: None,
        }
    }

    /// Takes the recorded [`EffectLog`] across all agents run through this harness.
    #[must_use]
    pub fn take_log(&self) -> EffectLog {
        self.recorder.take()
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper wires all agent builder options without duplicating per-backend logic"
)]
fn build_over_handlers(
    handlers: Handlers,
    agent_kind: AgentKind,
    key: rig::effect::HandlerKey,
    preamble: &str,
    cfg: &AgentModelConfig,
    budget: BudgetLimits,
    telemetry: TelemetryHandle,
    redactor: &Redactor,
) -> Agent {
    let mut builder = AgentBuilder::over_handlers(handlers, format!("qa-{agent_kind}"), key)
        .name(format!("qa-agent-{agent_kind}"))
        .preamble(preamble)
        .add_hook(BudgetHook::new(budget, telemetry).with_redactor(redactor.clone()));
    if let Some(temp) = cfg.temperature {
        builder = builder.temperature(temp);
    }
    if let Some(max_tokens) = cfg.max_tokens {
        builder = builder.max_tokens(u64::from(max_tokens));
    }
    if let Some(params) = extra_params(cfg) {
        builder = builder.additional_params(params);
    }
    builder.build()
}

/// Ollama cuts a prompt to its default window (about 2048 tokens) without a word, so the model
/// never sees the document or the role pack. 16384 fits the prompt plus a long answer.
pub const OLLAMA_NUM_CTX: u32 = 16_384;

/// Provider-specific request settings that `qa.toml` does not carry.
fn extra_params(cfg: &AgentModelConfig) -> Option<serde_json::Value> {
    (cfg.provider == qa_core::config::Provider::Ollama)
        .then(|| serde_json::json!({ "num_ctx": OLLAMA_NUM_CTX }))
}

#[cfg(test)]
mod context_tests {
    use super::*;
    use qa_core::config::Provider;

    fn cfg(provider: Provider) -> AgentModelConfig {
        AgentModelConfig {
            provider,
            model: "m".to_owned(),
            fallback_model: None,
            temperature: None,
            max_tokens: None,
        }
    }

    #[test]
    fn c2_6_ollama_asks_for_a_big_context_window_and_others_do_not() {
        assert_eq!(
            extra_params(&cfg(Provider::Ollama)),
            Some(serde_json::json!({ "num_ctx": 16384 }))
        );
        for other in [
            Provider::Groq,
            Provider::OpenAi,
            Provider::Anthropic,
            Provider::Bedrock,
        ] {
            assert_eq!(extra_params(&cfg(other)), None, "{other:?}");
        }
    }
}

/// Executes deterministic Stage A (`RoleAck`), Stage B (`DocAck`), and all `FunctionalCase`
/// mode/host/secret/uniqueness checks on `plan`.
///
/// # Errors
/// Returns [`Rejection`] listing every violation found so a retry can repair all of them at once.
pub fn validate_functional_plan(
    plan: &FunctionalPlan,
    req: &FunctionalPlanRequest,
    pack: &LoadedRolePack,
) -> Result<(), Rejection> {
    let mut problems = Vec::new();
    let hash = pack.role_pack_hash();

    if let Err(Rejection(errs)) = verify_role_ack(&plan.role_ack, AgentKind::Functional, hash) {
        problems.extend(errs);
    }

    let mut seen_ids = BTreeSet::new();
    for case in &plan.cases {
        if !seen_ids.insert(case.id.as_str()) {
            problems.push(format!("duplicate case ID {}", case.id));
        }
    }

    if let Err(Rejection(errs)) =
        verify_doc_ack(&plan.doc_ack, &req.doc, req.profile.tier, hash, &seen_ids)
    {
        problems.extend(errs);
    }

    let allowed = build_effective_hosts(&req.doc.front.base_url, &req.allowed_hosts);
    for case in &plan.cases {
        if let Err(err) = case.validate() {
            problems.push(err.to_string());
        }
        if req.mode == RunMode::Read && case.mode == CaseMode::Full {
            problems.push(format!(
                "{}: mode=full is not allowed during a read-only run",
                case.id
            ));
        }
        for step in &case.steps {
            match step {
                FunctionalStep::Goto { target } => {
                    check_target(&mut problems, case.id.as_str(), target, &allowed);
                }
                FunctionalStep::Fill { target, value } => {
                    check_step_secret(&mut problems, case.id.as_str(), target, value);
                }
                FunctionalStep::Click { target }
                | FunctionalStep::AssertVisible { target }
                | FunctionalStep::Select { target, .. } => {
                    if has_secret_literal(target) || has_known_secret(target) {
                        problems.push(format!("{}: step target looks like a secret", case.id));
                    }
                }
                FunctionalStep::AssertText { value, target } => {
                    if has_known_secret(value) || target.as_deref().is_some_and(has_known_secret) {
                        problems.push(format!("{}: step assert contains a secret", case.id));
                    }
                }
                FunctionalStep::AssertUrl { value } => {
                    if has_known_secret(value) {
                        problems.push(format!("{}: assert_url contains a secret", case.id));
                    }
                }
                FunctionalStep::AssertNoConsoleErrors {} => {}
            }
        }
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(Rejection(problems))
    }
}

/// Executes deterministic Stage A (`RoleAck`), Stage B (`DocAck`), and all `SecurityCase`
/// mode/host/harmless-probe/brute-force/secret checks on `plan`.
///
/// # Errors
/// Returns [`Rejection`] listing every violation found so a retry can repair all of them at once.
pub fn validate_security_plan(
    plan: &SecurityPlan,
    req: &SecurityPlanRequest,
    pack: &LoadedRolePack,
) -> Result<(), Rejection> {
    let mut problems = Vec::new();
    let hash = pack.role_pack_hash();

    if let Err(Rejection(errs)) = verify_role_ack(&plan.role_ack, AgentKind::Security, hash) {
        problems.extend(errs);
    }

    let mut seen_ids = BTreeSet::new();
    for case in &plan.cases {
        if !seen_ids.insert(case.id.as_str()) {
            problems.push(format!("duplicate case ID {}", case.id));
        }
    }

    if let Err(Rejection(errs)) =
        verify_doc_ack(&plan.doc_ack, &req.doc, req.profile.tier, hash, &seen_ids)
    {
        problems.extend(errs);
    }

    let allowed = build_effective_hosts(&req.base_url, &req.allowed_hosts);
    let local_or_staging = is_local_or_staging(&req.base_url, req.is_staging);
    let mut wrong_logins: usize = 0;

    for case in &plan.cases {
        validate_security_case(
            case,
            req.mode,
            &allowed,
            local_or_staging,
            &mut wrong_logins,
            &mut problems,
        );
    }

    if wrong_logins > MAX_WRONG_LOGINS {
        problems.push(format!(
            "plan contains {wrong_logins} wrong-login probes; max allowed is {MAX_WRONG_LOGINS}"
        ));
    }

    if problems.is_empty() {
        Ok(())
    } else {
        Err(Rejection(problems))
    }
}

fn validate_security_case(
    case: &SecurityCase,
    mode: RunMode,
    allowed: &[String],
    local_or_staging: bool,
    wrong_logins: &mut usize,
    problems: &mut Vec<String>,
) {
    if let Err(err) = case.validate() {
        problems.push(err.to_string());
    }
    if mode == RunMode::Read {
        if case.mode == CaseMode::Full {
            problems.push(format!(
                "{}: mode=full is not allowed during a read-only run",
                case.id
            ));
        }
        if case.steps.iter().any(Step::writes) {
            problems.push(format!(
                "{}: mutating step is forbidden during a read-only run",
                case.id
            ));
        }
    }
    if case.source.starts_with("COM-01") && !local_or_staging {
        problems.push(format!(
            "{}: COM-01 price check is allowed only on localhost or staging",
            case.id
        ));
    }
    for step in &case.steps {
        match step {
            SecurityStep::Goto { target, .. } => {
                check_target(problems, case.id.as_str(), target, allowed);
            }
            SecurityStep::Request {
                method,
                target,
                headers,
                body,
                ..
            } => {
                check_target(problems, case.id.as_str(), target, allowed);
                if *method == Method::Post && looks_like_wrong_login(target, body.as_ref()) {
                    *wrong_logins += 1;
                }
                for (k, v) in headers {
                    if has_known_secret(v) || has_secret_literal(&format!("{k}: {v}")) {
                        problems.push(format!("{}: request header holds a secret", case.id));
                    }
                }
                if let Some(json_body) = body {
                    check_json_secrets(problems, case.id.as_str(), json_body);
                }
            }
            SecurityStep::ProbeReflect { target, field, .. } => {
                check_target(problems, case.id.as_str(), target, allowed);
                if has_known_secret(field) {
                    problems.push(format!("{}: probe_reflect field holds a secret", case.id));
                }
            }
            SecurityStep::CheckHeader { name, .. } | SecurityStep::CheckCookie { name, .. } => {
                if name.trim().is_empty() {
                    problems.push(format!("{}: header/cookie name is empty", case.id));
                }
            }
            SecurityStep::AssertStatus { .. } => {}
            SecurityStep::AssertTextAbsent { values } => {
                if values.iter().any(|v| has_known_secret(v)) {
                    problems.push(format!(
                        "{}: assert_text_absent contains a secret literal",
                        case.id
                    ));
                }
            }
        }
    }
}

/// Validates a `ReportOutput` against finalized `RunRecord`, role pack hash, and secret list.
///
/// # Errors
/// Returns [`Rejection`] listing every `verify_report` violation.
pub fn validate_report_output(
    report: &ReportOutput,
    req: &ReportRequest,
    pack: &LoadedRolePack,
) -> Result<(), Rejection> {
    let secret_refs: Vec<&str> = req.secrets.iter().map(String::as_str).collect();
    verify_report(report, &req.run, pack.role_pack_hash(), &secret_refs)
}

fn build_effective_hosts(base_url: &str, allowed: &[String]) -> Vec<String> {
    let mut hosts = Vec::with_capacity(allowed.len() + 1);
    if let Ok(u) = url::Url::parse(base_url)
        && let Some(host) = u.host_str()
    {
        if let Some(port) = u.port() {
            hosts.push(format!("{host}:{port}").to_ascii_lowercase());
        } else {
            hosts.push(host.to_ascii_lowercase());
        }
    }
    for entry in allowed {
        let trimmed = entry.trim().to_ascii_lowercase();
        if !trimmed.is_empty() && !hosts.contains(&trimmed) {
            hosts.push(trimmed);
        }
    }
    hosts
}

fn check_target(problems: &mut Vec<String>, case_id: &str, target: &str, allowed_hosts: &[String]) {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        problems.push(format!("{case_id}: step target is empty"));
        return;
    }
    if has_known_secret(trimmed) {
        problems.push(format!("{case_id}: step target contains a secret"));
    }
    if trimmed.starts_with("//") {
        problems.push(format!(
            "{case_id}: protocol-relative target `{trimmed}` is forbidden"
        ));
        return;
    }
    if trimmed.starts_with('/') || trimmed.starts_with('?') || trimmed.starts_with('#') {
        return;
    }
    if let Ok(url) = url::Url::parse(trimmed) {
        if !matches!(url.scheme(), "http" | "https") {
            problems.push(format!(
                "{case_id}: unsupported URL scheme `{}`",
                url.scheme()
            ));
            return;
        }
        let Some(host) = url.host_str() else {
            problems.push(format!("{case_id}: URL target missing host"));
            return;
        };
        let host_lc = host.to_ascii_lowercase();
        let port = url.port_or_known_default().unwrap_or(80);
        let ok = allowed_hosts.iter().any(|entry| {
            if let Some(suffix) = entry.strip_prefix("*.") {
                host_lc.ends_with(&format!(".{suffix}"))
            } else if entry.contains(':') && !entry.ends_with(']') {
                *entry == format!("{host_lc}:{port}")
            } else {
                *entry == host_lc
            }
        });
        if !ok {
            problems.push(format!(
                "{case_id}: target host `{host_lc}` is outside allowed_hosts"
            ));
        }
    } else if trimmed.contains("://") || trimmed.contains(':') {
        problems.push(format!("{case_id}: invalid target `{trimmed}`"));
    }
}

fn check_step_secret(problems: &mut Vec<String>, case_id: &str, target: &str, value: &str) {
    if has_known_secret(value) || has_secret_literal(value) {
        problems.push(format!("{case_id}: step value contains a secret literal"));
        return;
    }
    let target_lc = target.to_ascii_lowercase();
    let sensitive_field = [
        "password", "passwd", "pass", "pwd", "secret", "token", "key",
    ]
    .iter()
    .any(|kw| target_lc.contains(kw));
    if sensitive_field && has_secret_literal(&format!("password: {value}")) {
        problems.push(format!(
            "{case_id}: password/secret input must use ${{ENV}} or a fake marker"
        ));
    }
}

fn check_json_secrets(problems: &mut Vec<String>, case_id: &str, value: &serde_json::Value) {
    match value {
        serde_json::Value::String(text) => {
            if has_known_secret(text) || has_secret_literal(text) {
                problems.push(format!("{case_id}: JSON body holds a secret literal"));
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                check_json_secrets(problems, case_id, item);
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                if let serde_json::Value::String(text) = v {
                    check_step_secret(problems, case_id, k, text);
                } else {
                    check_json_secrets(problems, case_id, v);
                }
            }
        }
        _ => {}
    }
}

fn looks_like_wrong_login(target: &str, body: Option<&serde_json::Value>) -> bool {
    let target_lc = target.to_ascii_lowercase();
    if !(target_lc.contains("login") || target_lc.contains("signin") || target_lc.contains("auth"))
    {
        return false;
    }
    let Some(serde_json::Value::Object(map)) = body else {
        return false;
    };
    map.iter().any(|(k, v)| {
        let key_lc = k.to_ascii_lowercase();
        let is_pw = key_lc.contains("pass") || key_lc.contains("pwd");
        let is_placeholder = v
            .as_str()
            .is_some_and(|s| s.starts_with("${") && s.ends_with('}'));
        is_pw && !is_placeholder
    })
}

/// Converts a failed [`Rejection`] / [`AgentError`] list into redacted diagnostics.
pub(crate) fn redact_reasons(redactor: &Redactor, reasons: Vec<String>) -> Vec<String> {
    reasons.into_iter().map(|r| redactor.scrub(&r)).collect()
}

/// Helper converting `AgentKind` telemetry snapshot when no LLM calls executed (`--no-ai`).
pub(crate) fn empty_telemetry(agent: AgentKind) -> AgentUsageRecord {
    AgentUsageRecord::new(qa_core::config::Provider::Groq, format!("none:{agent}"))
}

/// Helper extracting `ReqCoverage` map from `DocAck` for downstream Report generation.
#[must_use]
pub fn merge_req_coverage(
    functional: Option<&DocAck>,
    security: Option<&DocAck>,
) -> BTreeMap<String, qa_core::types::ReqCoverage> {
    let mut merged = BTreeMap::new();
    for ack in [functional, security].into_iter().flatten() {
        for (req_id, cov) in &ack.map {
            match (merged.get(req_id), cov) {
                (
                    Some(qa_core::types::ReqCoverage::TestIds(existing)),
                    qa_core::types::ReqCoverage::TestIds(added),
                ) => {
                    let mut combined = existing.clone();
                    for id in added {
                        if !combined.contains(id) {
                            combined.push(id.clone());
                        }
                    }
                    merged.insert(
                        req_id.clone(),
                        qa_core::types::ReqCoverage::TestIds(combined),
                    );
                }
                (Some(qa_core::types::ReqCoverage::TestIds(_)), _) => {}
                _ => {
                    merged.insert(req_id.clone(), cov.clone());
                }
            }
        }
    }
    merged
}

/// JSON health payload returned by `GET /health` on each agent microservice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentHealth {
    /// Health status string (`"ok"`).
    pub status: String,
    /// Agent service identifier (`"functional"`, `"security"`, `"report"`, or `"all"`).
    pub agent: String,
    /// Combined SHA-256 of the loaded role pack(s).
    pub role_pack_hash: String,
    /// True when `--roles-dir` overrides differ from bundled defaults.
    pub custom_roles: bool,
    /// True when running without an LLM (`--no-ai`).
    pub no_ai: bool,
}

/// Shared outcome of [`run_with_gate`].
pub(crate) enum GateAttemptOutcome<T> {
    /// Deserialized output passed deterministic gate validation.
    Passed {
        value: T,
        telemetry: AgentUsageRecord,
        attempts: u32,
    },
    /// Exhausted domain retries or encountered an LLM/deserialization failure.
    Failed {
        reasons: Vec<String>,
        telemetry: AgentUsageRecord,
        attempts: u32,
    },
}

/// Executes `prompt_typed::<T>().retries(2)` plus deterministic gate validation with up to
/// [`MAX_DOMAIN_RETRIES`] targeted retry when the gate rejects the first answer.
pub(crate) async fn run_with_gate<T, F>(
    agent_kind: AgentKind,
    backend: &AgentBackend,
    pack: &LoadedRolePack,
    budget: BudgetLimits,
    base_prompt: String,
    mut validator: F,
) -> Result<GateAttemptOutcome<T>, AgentError>
where
    T: JsonSchema + serde::de::DeserializeOwned + Send + Sync + 'static,
    F: FnMut(&T) -> Result<(), Rejection>,
{
    let (rig_agent, telemetry, redactor) =
        backend.build_agent(agent_kind, &pack.system_preamble(), budget)?;

    let mut prompt = base_prompt.clone();
    let mut last_reasons = Vec::new();
    let mut attempts: u32 = 0;

    for attempt in 0..=MAX_DOMAIN_RETRIES {
        attempts += 1;
        let response = match rig_agent.prompt_typed::<T>(prompt.clone()).retries(2).await {
            Ok(res) => res,
            Err(err) => {
                let msg = redactor.scrub(&format!("structured output failed: {err}"));
                last_reasons = vec![msg];
                return Ok(GateAttemptOutcome::Failed {
                    reasons: last_reasons,
                    telemetry: telemetry.snapshot(),
                    attempts,
                });
            }
        };

        match validator(&response.output) {
            Ok(()) => {
                return Ok(GateAttemptOutcome::Passed {
                    value: response.output,
                    telemetry: telemetry.snapshot(),
                    attempts,
                });
            }
            Err(Rejection(reasons)) => {
                let scrubbed = redact_reasons(&redactor, reasons);
                last_reasons.clone_from(&scrubbed);
                if attempt < MAX_DOMAIN_RETRIES {
                    prompt = crate::prompts::build_gate_retry_prompt(&base_prompt, &scrubbed);
                }
            }
        }
    }

    Ok(GateAttemptOutcome::Failed {
        reasons: last_reasons,
        telemetry: telemetry.snapshot(),
        attempts,
    })
}
