//! Per-agent usage telemetry serialized into `run.json`.

use std::collections::BTreeMap;

use qa_core::config::Provider;
use qa_core::types::AgentKind;
use rig::completion::Usage;
use serde::{Deserialize, Serialize};

/// Usage and routing metadata for a single agent, recorded in `run.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentUsageRecord {
    /// Configured provider serving the calls (or the fallback provider if changed).
    pub provider: Provider,
    /// Model identifier that produced the recorded usage.
    pub model_id: String,
    /// Whether execution fell back to `fallback_model` after a transient provider error.
    pub fallback_used: bool,
    /// Cumulative input tokens reported across calls.
    pub input_tokens: u64,
    /// Cumulative output tokens reported across calls.
    pub output_tokens: u64,
    /// Cumulative reasoning/thinking tokens reported across calls.
    pub reasoning_tokens: u64,
    /// Cumulative USD cost reported (or computed via optional pricing fallback).
    pub cost_usd: f64,
    /// Total completed model calls for this agent.
    pub calls: u64,
    /// Redacted transient error message that triggered fallback, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

impl AgentUsageRecord {
    /// Creates an empty telemetry record for an agent's configured provider and model.
    #[must_use]
    pub fn new(provider: Provider, model_id: impl Into<String>) -> Self {
        Self {
            provider,
            model_id: model_id.into(),
            fallback_used: false,
            input_tokens: 0,
            output_tokens: 0,
            reasoning_tokens: 0,
            cost_usd: 0.0,
            calls: 0,
            fallback_reason: None,
        }
    }

    /// Adds a single completed call's [`Usage`] and optional fallback cost calculation.
    pub fn record_usage(&mut self, usage: &Usage, pricing: Option<&ModelPricing>) {
        self.calls += 1;
        let input = usage.input_tokens.unwrap_or(0);
        let output = usage.output_tokens.unwrap_or(0);
        let reasoning = usage.reasoning_tokens.unwrap_or(0);
        self.input_tokens = self.input_tokens.saturating_add(input);
        self.output_tokens = self.output_tokens.saturating_add(output);
        self.reasoning_tokens = self.reasoning_tokens.saturating_add(reasoning);

        let cost = usage
            .cost
            .map(|c| c.total)
            .or_else(|| pricing.map(|p| p.estimate_cost_usd(input, output)))
            .unwrap_or(0.0);
        self.cost_usd += cost;
    }

    /// Marks that execution fell back to `fallback_model_id` for the given redacted reason.
    pub fn mark_fallback(&mut self, fallback_model_id: impl Into<String>, reason: String) {
        self.fallback_used = true;
        self.model_id = fallback_model_id.into();
        self.fallback_reason = Some(reason);
    }
}

/// Optional per-1M-token USD pricing rates for models absent from `rig`'s built-in catalog.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ModelPricing {
    /// USD per 1,000,000 input tokens.
    pub input_per_million_usd: f64,
    /// USD per 1,000,000 output tokens.
    pub output_per_million_usd: f64,
}

impl ModelPricing {
    /// Estimates USD cost for `input_tokens` and `output_tokens`.
    #[must_use]
    pub fn estimate_cost_usd(&self, input_tokens: u64, output_tokens: u64) -> f64 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "token counts fit well within f64 mantissa for cost accounting"
        )]
        let input_cost = (input_tokens as f64 / 1_000_000.0) * self.input_per_million_usd;
        #[expect(
            clippy::cast_precision_loss,
            reason = "token counts fit well within f64 mantissa for cost accounting"
        )]
        let output_cost = (output_tokens as f64 / 1_000_000.0) * self.output_per_million_usd;
        input_cost + output_cost
    }
}

/// Aggregate LLM execution metadata across all agents for `run.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunLlmTelemetry {
    /// True when the run executed with `--no-ai` (deterministic checks only).
    pub no_ai: bool,
    /// True when `functional` and `security` resolved to the same `(provider, model)`.
    pub shared_planner_model: bool,
    /// Per-agent usage records keyed by agent name (`functional`, `security`, `report`).
    pub agents: BTreeMap<String, AgentUsageRecord>,
}

impl RunLlmTelemetry {
    /// Metadata returned in `--no-ai` mode: no provider calls, deterministic only.
    #[must_use]
    pub fn deterministic_only() -> Self {
        Self {
            no_ai: true,
            shared_planner_model: false,
            agents: BTreeMap::new(),
        }
    }

    /// Initializes telemetry for an AI-enabled run.
    #[must_use]
    pub fn new(shared_planner_model: bool) -> Self {
        Self {
            no_ai: false,
            shared_planner_model,
            agents: BTreeMap::new(),
        }
    }

    /// Stores or replaces the usage record for `agent`.
    pub fn set_agent(&mut self, agent: AgentKind, record: AgentUsageRecord) {
        self.agents.insert(agent.to_string(), record);
    }

    /// Returns the usage record for `agent`, if present.
    #[must_use]
    pub fn agent(&self, agent: AgentKind) -> Option<&AgentUsageRecord> {
        self.agents.get(&agent.to_string())
    }

    /// Total input tokens summed across all agents.
    #[must_use]
    pub fn total_input_tokens(&self) -> u64 {
        self.agents
            .values()
            .fold(0, |acc, r| acc.saturating_add(r.input_tokens))
    }

    /// Total output tokens summed across all agents.
    #[must_use]
    pub fn total_output_tokens(&self) -> u64 {
        self.agents
            .values()
            .fold(0, |acc, r| acc.saturating_add(r.output_tokens))
    }

    /// Total USD cost summed across all agents.
    #[must_use]
    pub fn total_cost_usd(&self) -> f64 {
        self.agents.values().map(|r| r.cost_usd).sum()
    }
}
