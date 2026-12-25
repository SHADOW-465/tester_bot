//! Rig `AgentHook` implementations for budget enforcement, automatic fallback, and telemetry.

use std::sync::{Arc, Mutex};

use qa_core::config::Provider;
use qa_core::types::AgentKind;
use rig::DynModel;
use rig::agent::{
    AgentHook, CompletionCallAction, CompletionCallEvent, HookContext, ModelSelection,
    ModelSelectionAction, OutcomeAction, OutcomeEvent,
};
use rig::completion::{ModelRef, Usage};
use rig::effect::{Answered, EffectKind, FamilyDescriptor, HandlerDescriptor, family, model_key};
use rig::error::{ErrorKind, ErrorReport};
use rig::operation::Completion;
use rig::serve::{Dispatch, Reply, Serve};

use crate::redact::Redactor;
use crate::telemetry::{AgentUsageRecord, ModelPricing};

/// Token and cost caps enforced by [`BudgetHook`]. `None` means no cap on that dimension.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BudgetLimits {
    /// Maximum cumulative input tokens allowed.
    pub max_input_tokens: Option<u64>,
    /// Maximum cumulative output tokens allowed.
    pub max_output_tokens: Option<u64>,
    /// Maximum cumulative `input_tokens + output_tokens` allowed.
    pub max_total_tokens: Option<u64>,
    /// Maximum cumulative USD cost allowed.
    pub max_cost_usd: Option<f64>,
}

impl BudgetLimits {
    /// Returns a human-readable violation message if `record` has reached or exceeded any cap.
    #[must_use]
    pub fn check_exceeded(&self, record: &AgentUsageRecord) -> Option<String> {
        if let Some(cap) = self.max_input_tokens
            && record.input_tokens >= cap
        {
            return Some(format!(
                "input token limit reached ({} >= {cap})",
                record.input_tokens
            ));
        }
        if let Some(cap) = self.max_output_tokens
            && record.output_tokens >= cap
        {
            return Some(format!(
                "output token limit reached ({} >= {cap})",
                record.output_tokens
            ));
        }
        if let Some(cap) = self.max_total_tokens {
            let total = record.input_tokens.saturating_add(record.output_tokens);
            if total >= cap {
                return Some(format!("total token limit reached ({total} >= {cap})"));
            }
        }
        if let Some(cap) = self.max_cost_usd
            && record.cost_usd >= cap
        {
            return Some(format!(
                "cost limit reached (${:.6} >= ${cap:.6})",
                record.cost_usd
            ));
        }
        None
    }
}

/// Shared, thread-safe snapshot of one agent's usage telemetry.
#[derive(Debug, Clone)]
pub struct TelemetryHandle {
    agent: AgentKind,
    inner: Arc<Mutex<AgentUsageRecord>>,
    pricing: Option<ModelPricing>,
}

impl TelemetryHandle {
    /// Creates a new handle initialized for `agent`, `provider`, and `model_id`.
    #[must_use]
    pub fn new(
        agent: AgentKind,
        provider: Provider,
        model_id: impl Into<String>,
        pricing: Option<ModelPricing>,
    ) -> Self {
        Self {
            agent,
            inner: Arc::new(Mutex::new(AgentUsageRecord::new(provider, model_id))),
            pricing,
        }
    }

    /// The agent this handle tracks.
    #[must_use]
    pub fn agent(&self) -> AgentKind {
        self.agent
    }

    /// Records a single completed call's token usage and cost.
    pub fn record_usage(&self, usage: &Usage) {
        let mut guard = self.lock();
        guard.record_usage(usage, self.pricing.as_ref());
    }

    /// Marks fallback activation with the fallback model ID and redacted error reason.
    pub fn mark_fallback(&self, fallback_model_id: impl Into<String>, reason: String) {
        let mut guard = self.lock();
        guard.mark_fallback(fallback_model_id, reason);
    }

    /// Returns a cloned snapshot of the current telemetry record.
    #[must_use]
    pub fn snapshot(&self) -> AgentUsageRecord {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, AgentUsageRecord> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// `rig::agent::AgentHook` that tracks real `input_tokens`, `output_tokens`, and `cost_usd`,
/// stopping further LLM calls cleanly once any configured [`BudgetLimits`] cap is reached.
#[derive(Debug, Clone)]
pub struct BudgetHook {
    limits: BudgetLimits,
    telemetry: TelemetryHandle,
    redactor: Redactor,
}

impl BudgetHook {
    /// Creates a new `BudgetHook` writing usage into `telemetry`.
    #[must_use]
    pub fn new(limits: BudgetLimits, telemetry: TelemetryHandle) -> Self {
        Self {
            limits,
            telemetry,
            redactor: Redactor::default(),
        }
    }

    /// Attaches a custom [`Redactor`] for stop messages.
    #[must_use]
    pub fn with_redactor(mut self, redactor: Redactor) -> Self {
        self.redactor = redactor;
        self
    }

    /// Returns a clone of the shared telemetry handle.
    #[must_use]
    pub fn telemetry(&self) -> TelemetryHandle {
        self.telemetry.clone()
    }

    fn check_budget(&self) -> Option<String> {
        let snapshot = self.telemetry.snapshot();
        self.limits
            .check_exceeded(&snapshot)
            .map(|reason| self.redactor.scrub(&reason))
    }
}

impl AgentHook for BudgetHook {
    fn name(&self) -> Option<String> {
        Some(format!("qa_budget:{}", self.telemetry.agent()))
    }

    fn on_completion_call(
        &self,
        _ctx: &HookContext,
        _event: CompletionCallEvent<'_>,
    ) -> impl std::future::Future<Output = CompletionCallAction> {
        if let Some(reason) = self.check_budget() {
            return std::future::ready(CompletionCallAction::stop(format!(
                "budget exceeded for {} before call: {reason}",
                self.telemetry.agent()
            )));
        }
        std::future::ready(CompletionCallAction::continue_run())
    }

    fn on_outcome(
        &self,
        _ctx: &HookContext,
        event: OutcomeEvent<'_>,
    ) -> impl std::future::Future<Output = OutcomeAction> {
        if let Some(response) = event.completion() {
            self.telemetry.record_usage(&response.usage);
            if let Some(reason) = self.check_budget() {
                return std::future::ready(OutcomeAction::stop(format!(
                    "budget exceeded for {}: {reason}",
                    self.telemetry.agent()
                )));
            }
        }
        std::future::ready(OutcomeAction::proceed())
    }
}

/// Shared state driving [`FallbackHook`] across attempts inside a run.
#[derive(Debug, Clone)]
struct FallbackState {
    active: bool,
    fallback_model_id: Option<String>,
}

/// `rig::agent::AgentHook` that routes subsequent model attempts to a registered fallback
/// model route after a transient (`report.retryable`) provider failure, and records
/// `fallback_used: true` plus exact failure metadata in [`TelemetryHandle`].
#[derive(Debug, Clone)]
pub struct FallbackHook {
    fallback_route: Option<ModelRef>,
    fallback_model_id: Option<String>,
    telemetry: TelemetryHandle,
    redactor: Redactor,
    state: Arc<Mutex<FallbackState>>,
}

impl FallbackHook {
    /// Creates a `FallbackHook` referencing an optional registered `model_route` label.
    #[must_use]
    pub fn new(
        fallback_route: Option<ModelRef>,
        fallback_model_id: Option<String>,
        telemetry: TelemetryHandle,
    ) -> Self {
        Self {
            fallback_route,
            fallback_model_id: fallback_model_id.clone(),
            telemetry,
            redactor: Redactor::default(),
            state: Arc::new(Mutex::new(FallbackState {
                active: false,
                fallback_model_id,
            })),
        }
    }

    /// Attaches a custom [`Redactor`] used to scrub transient error descriptions.
    #[must_use]
    pub fn with_redactor(mut self, redactor: Redactor) -> Self {
        self.redactor = redactor;
        self
    }

    /// Returns `true` if a transient failure has activated the fallback model.
    #[must_use]
    pub fn fallback_used(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active
    }

    /// Returns a clone of the shared telemetry handle.
    #[must_use]
    pub fn telemetry(&self) -> TelemetryHandle {
        self.telemetry.clone()
    }

    /// Records a transient failure and activates fallback if a fallback model is configured.
    /// Returns `true` when fallback is now active.
    pub fn record_failure(&self, error: &ErrorReport) -> bool {
        if !error.retryable {
            return false;
        }
        let Some(model_id) = self.fallback_model_id.as_deref() else {
            return false;
        };
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.active {
            return true;
        }
        guard.active = true;
        let scrubbed_reason = self.redactor.scrub(&error.message);
        let fallback_id = guard
            .fallback_model_id
            .clone()
            .unwrap_or_else(|| model_id.to_owned());
        drop(guard);
        self.telemetry.mark_fallback(fallback_id, scrubbed_reason);
        true
    }
}

impl AgentHook for FallbackHook {
    fn name(&self) -> Option<String> {
        Some(format!("qa_fallback:{}", self.telemetry.agent()))
    }

    fn on_model_select(
        &self,
        _ctx: &HookContext,
        _event: ModelSelection<'_>,
    ) -> ModelSelectionAction {
        let active = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active;
        if active && let Some(route) = &self.fallback_route {
            return ModelSelectionAction::select(route.clone());
        }
        ModelSelectionAction::continue_run()
    }

    fn on_outcome(
        &self,
        _ctx: &HookContext,
        event: OutcomeEvent<'_>,
    ) -> impl std::future::Future<Output = OutcomeAction> {
        if let Err(report) = event.outcome {
            self.record_failure(report);
        }
        std::future::ready(OutcomeAction::proceed())
    }
}

/// Effect handler wrapping a primary `DynModel<Completion>` and an optional fallback model.
///
/// On a retryable error from the primary model during a unary completion dispatch, it retries
/// transparently on the fallback model and records `fallback_used: true` (with redacted error
/// reason) into `telemetry`. Non-retryable errors (e.g. HTTP 401/403) propagate unchanged.
pub struct FallbackModelHandler {
    label: ModelRef,
    primary: DynModel<Completion>,
    fallback: Option<(String, DynModel<Completion>)>,
    telemetry: TelemetryHandle,
    redactor: Redactor,
}

impl FallbackModelHandler {
    /// Creates a new handler wrapping `primary` and optional `(fallback_model_id, fallback_model)`.
    #[must_use]
    pub fn new(
        label: impl Into<ModelRef>,
        primary: DynModel<Completion>,
        fallback: Option<(String, DynModel<Completion>)>,
        telemetry: TelemetryHandle,
    ) -> Self {
        Self {
            label: label.into(),
            primary,
            fallback,
            telemetry,
            redactor: Redactor::default(),
        }
    }

    /// Attaches a custom [`Redactor`] for scrubbing recorded failure messages.
    #[must_use]
    pub fn with_redactor(mut self, redactor: Redactor) -> Self {
        self.redactor = redactor;
        self
    }

    /// Returns a clone of the shared telemetry handle.
    #[must_use]
    pub fn telemetry(&self) -> TelemetryHandle {
        self.telemetry.clone()
    }
}

impl Serve for FallbackModelHandler {
    type Family = family::Completion;

    fn descriptor(&self) -> HandlerDescriptor {
        HandlerDescriptor {
            key: model_key(self.label.as_str()),
            family: FamilyDescriptor::Completion {
                model: self.label.clone(),
                capabilities: self.primary.capabilities().completion,
            },
            layers: Vec::new(),
        }
    }

    async fn serve(&self, kind: EffectKind, _dispatch: Dispatch) -> Reply {
        let EffectKind::Completion {
            request,
            stream: false,
        } = kind
        else {
            return Reply::Outcome(Err(ErrorReport::new(
                ErrorKind::HandlerUnavailable,
                format!(
                    "FallbackModelHandler supports unary completions only (got `{}`)",
                    kind.name()
                ),
            )));
        };

        let req = Arc::unwrap_or_clone(request);
        match self.primary.call(req.clone()).await {
            Ok(response) => Reply::Outcome(Ok(Answered::Completion(Arc::new(response)))),
            Err(primary_err) => {
                let report = ErrorReport::from(primary_err);
                if report.retryable
                    && let Some((fallback_id, fallback_model)) = &self.fallback
                {
                    let reason = self.redactor.scrub(&report.message);
                    self.telemetry.mark_fallback(fallback_id.clone(), reason);
                    let result = fallback_model
                        .call(req)
                        .await
                        .map(|r| Answered::Completion(Arc::new(r)))
                        .map_err(|err| {
                            let mut fb_report = ErrorReport::from(err);
                            fb_report.message = self.redactor.scrub(&fb_report.message);
                            fb_report
                        });
                    Reply::Outcome(result)
                } else {
                    let mut scrubbed = report;
                    scrubbed.message = self.redactor.scrub(&scrubbed.message);
                    Reply::Outcome(Err(scrubbed))
                }
            }
        }
    }
}
