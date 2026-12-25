//! Rig `DynModel<Completion>` hub resolving shared or per-agent models from `qa.toml` and CLI overrides.

use std::collections::HashMap;

use qa_core::config::{AgentModelConfig, Provider, QaConfig};
use qa_core::types::AgentKind;
use rig::DynModel;
use rig::operation::Completion;
use rig::providers::anthropic::AnthropicConfig;
use rig::providers::ollama::OllamaConfig;
use rig::providers::openai::OpenAIConfig;
use rig::providers::openai::wire::{GROQ, OPENAI};

use crate::env::EnvSource;
use crate::error::LlmError;
use crate::redact::Redactor;
use crate::telemetry::RunLlmTelemetry;

/// Default local Ollama server address when neither `OLLAMA_API_BASE_URL` nor `OLLAMA_HOST` is set.
const DEFAULT_OLLAMA_URL: &str = "http://localhost:11434";

/// CLI overrides matching `--functional-model`, `--security-model`, and `--report-model`.
///
/// Each override accepts either `provider/model` (e.g. `anthropic/claude-sonnet-4-20250514`)
/// or `model` (inherits the agent's provider from `qa.toml`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelOverrides {
    /// `--functional-model`
    pub functional: Option<String>,
    /// `--security-model`
    pub security: Option<String>,
    /// `--report-model`
    pub report: Option<String>,
}

impl ModelOverrides {
    /// Returns the override string for `agent`, if provided.
    #[must_use]
    pub fn for_agent(&self, agent: AgentKind) -> Option<&str> {
        match agent {
            AgentKind::Functional => self.functional.as_deref(),
            AgentKind::Security => self.security.as_deref(),
            AgentKind::Report => self.report.as_deref(),
        }
    }
}

/// Settled configuration and `DynModel<Completion>` handles for one agent.
#[derive(Clone)]
pub struct ResolvedAgentModel {
    /// Which agent this resolution belongs to.
    pub agent: AgentKind,
    /// Settled `provider/model/fallback/temperature/max_tokens` configuration.
    pub config: AgentModelConfig,
    /// Primary erased completion model.
    pub model: DynModel<Completion>,
    /// Optional fallback erased completion model (same provider, `fallback_model` ID).
    pub fallback_model: Option<DynModel<Completion>>,
}

impl std::fmt::Debug for ResolvedAgentModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResolvedAgentModel")
            .field("agent", &self.agent)
            .field("provider", &self.config.provider)
            .field("model", &self.config.model)
            .field("fallback_model", &self.config.fallback_model)
            .finish()
    }
}

/// Resolved per-agent model hub, or a deterministic `--no-ai` bypass.
#[derive(Debug, Clone)]
pub struct ModelHub {
    no_ai: bool,
    configs: HashMap<AgentKind, AgentModelConfig>,
    models: HashMap<AgentKind, ResolvedAgentModel>,
    redactor: Redactor,
}

impl ModelHub {
    /// Constructs a hub for `--no-ai` mode. No providers are initialized and no API keys are checked.
    #[must_use]
    pub fn no_ai() -> Self {
        Self {
            no_ai: true,
            configs: HashMap::new(),
            models: HashMap::new(),
            redactor: Redactor::default(),
        }
    }

    /// Resolves `AgentModelConfig` for all 3 agents from `qa.toml` and CLI overrides without
    /// constructing live HTTP clients or checking API keys.
    ///
    /// # Errors
    /// Returns [`LlmError::Config`] or [`LlmError::InvalidOverride`] if any agent config is invalid.
    pub fn resolve_configs(
        qa_config: &QaConfig,
        overrides: &ModelOverrides,
    ) -> Result<HashMap<AgentKind, AgentModelConfig>, LlmError> {
        let mut resolved = HashMap::new();
        for agent in AgentKind::ALL {
            let base = qa_config.model_for(agent);
            let final_cfg = if let Some(spec) = overrides.for_agent(agent) {
                apply_override(agent, base.ok(), spec)?
            } else {
                base?
            };
            resolved.insert(agent, final_cfg);
        }
        Ok(resolved)
    }

    /// Resolves configs and builds independent `rig::DynModel<Completion>` instances for
    /// `functional`, `security`, and `report` using `env`.
    ///
    /// # Errors
    /// Fails if config/overrides are invalid, required API keys are missing, or a selected
    /// provider transport is unavailable in this build.
    pub fn build(
        qa_config: &QaConfig,
        overrides: &ModelOverrides,
        env: &EnvSource,
    ) -> Result<Self, LlmError> {
        let configs = Self::resolve_configs(qa_config, overrides)?;
        let redactor = Redactor::default().with_secrets(env.secret_values());
        let mut models = HashMap::new();

        for agent in AgentKind::ALL {
            let Some(cfg) = configs.get(&agent) else {
                continue;
            };
            let primary = build_provider_model(cfg.provider, &cfg.model, env)?;
            let fallback_model = match &cfg.fallback_model {
                Some(fb_id) if !fb_id.trim().is_empty() => {
                    Some(build_provider_model(cfg.provider, fb_id, env)?)
                }
                _ => None,
            };
            models.insert(
                agent,
                ResolvedAgentModel {
                    agent,
                    config: cfg.clone(),
                    model: primary,
                    fallback_model,
                },
            );
        }

        Ok(Self {
            no_ai: false,
            configs,
            models,
            redactor,
        })
    }

    /// Returns `true` when running in `--no-ai` mode.
    #[must_use]
    pub fn is_no_ai(&self) -> bool {
        self.no_ai
    }

    /// Returns `true` when `functional` and `security` resolved to the same `(provider, model)`.
    #[must_use]
    pub fn shares_planner_model(&self) -> bool {
        match (
            self.configs.get(&AgentKind::Functional),
            self.configs.get(&AgentKind::Security),
        ) {
            (Some(f), Some(s)) => f.provider == s.provider && f.model == s.model,
            _ => false,
        }
    }

    /// Returns the resolved model config for `agent` (or `None` in `--no-ai` mode).
    #[must_use]
    pub fn config_for(&self, agent: AgentKind) -> Option<&AgentModelConfig> {
        self.configs.get(&agent)
    }

    /// Returns the resolved `DynModel<Completion>` handle bundle for `agent` (or `None` in `--no-ai` mode).
    #[must_use]
    pub fn model_for(&self, agent: AgentKind) -> Option<&ResolvedAgentModel> {
        self.models.get(&agent)
    }

    /// Returns the hub's [`Redactor`], pre-seeded with secrets loaded from `--env-file`.
    #[must_use]
    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    /// Returns initial [`RunLlmTelemetry`] metadata (`deterministic_only()` when `--no-ai` is active).
    #[must_use]
    pub fn initial_telemetry(&self) -> RunLlmTelemetry {
        if self.no_ai {
            RunLlmTelemetry::deterministic_only()
        } else {
            RunLlmTelemetry::new(self.shares_planner_model())
        }
    }
}

/// Applies a CLI override (`provider/model` or `model`) onto an agent's `qa.toml` config.
fn apply_override(
    agent: AgentKind,
    base: Option<AgentModelConfig>,
    raw_spec: &str,
) -> Result<AgentModelConfig, LlmError> {
    let spec = raw_spec.trim();
    if spec.is_empty() {
        return Err(LlmError::InvalidOverride {
            agent,
            message: "override cannot be empty".to_owned(),
        });
    }

    if let Some((provider_str, model_id)) = spec.split_once('/') {
        let provider = parse_provider(agent, provider_str.trim())?;
        let model = model_id.trim();
        if model.is_empty() {
            return Err(LlmError::InvalidOverride {
                agent,
                message: "changing provider requires a model ID after '/'".to_owned(),
            });
        }
        let same_provider = base.as_ref().is_some_and(|b| b.provider == provider);
        let fallback_model = if same_provider {
            base.as_ref().and_then(|b| b.fallback_model.clone())
        } else {
            None
        };
        Ok(AgentModelConfig {
            provider,
            model: model.to_owned(),
            fallback_model,
            temperature: base.as_ref().and_then(|b| b.temperature),
            max_tokens: base.as_ref().and_then(|b| b.max_tokens),
        })
    } else {
        let Some(mut cfg) = base else {
            return Err(LlmError::InvalidOverride {
                agent,
                message: "no provider configured in qa.toml; specify `provider/model`".to_owned(),
            });
        };
        spec.clone_into(&mut cfg.model);
        Ok(cfg)
    }
}

fn parse_provider(agent: AgentKind, raw: &str) -> Result<Provider, LlmError> {
    match raw.to_ascii_lowercase().as_str() {
        "ollama" => Ok(Provider::Ollama),
        "groq" => Ok(Provider::Groq),
        "openai" => Ok(Provider::OpenAi),
        "anthropic" => Ok(Provider::Anthropic),
        "bedrock" => Ok(Provider::Bedrock),
        other => Err(LlmError::InvalidOverride {
            agent,
            message: format!("unknown provider `{other}`"),
        }),
    }
}

/// Builds a `rig::DynModel<Completion>` for the given provider and model ID using `env`.
fn build_provider_model(
    provider: Provider,
    model_id: &str,
    env: &EnvSource,
) -> Result<DynModel<Completion>, LlmError> {
    match provider {
        Provider::Ollama => {
            let base_url = env
                .get("OLLAMA_API_BASE_URL")
                .or_else(|| env.get("OLLAMA_HOST"))
                .unwrap_or_else(|| DEFAULT_OLLAMA_URL.to_owned());
            let mut config = OllamaConfig::new().with_base_url(base_url);
            if let Some(key) = env.get("OLLAMA_API_KEY") {
                config = config.with_api_key(key);
            }
            Ok(config.client().completion(model_id).erase())
        }
        Provider::Groq => {
            let api_key = env.get("GROQ_API_KEY").ok_or(LlmError::MissingEnv {
                provider,
                var: "GROQ_API_KEY",
            })?;
            let mut config = OpenAIConfig::with_key(&GROQ, api_key);
            if let Some(base_url) = env.get("GROQ_BASE_URL") {
                config = config.with_base_url(base_url);
            }
            Ok(config.client().chat(model_id).erase())
        }
        Provider::OpenAi => {
            let api_key = env.get("OPENAI_API_KEY").ok_or(LlmError::MissingEnv {
                provider,
                var: "OPENAI_API_KEY",
            })?;
            let mut config = OpenAIConfig::with_key(&OPENAI, api_key);
            if let Some(base_url) = env.get("OPENAI_BASE_URL") {
                config = config.with_base_url(base_url);
            }
            Ok(config.client().chat(model_id).erase())
        }
        Provider::Anthropic => {
            let api_key = env.get("ANTHROPIC_API_KEY").ok_or(LlmError::MissingEnv {
                provider,
                var: "ANTHROPIC_API_KEY",
            })?;
            let mut config = AnthropicConfig::new(api_key);
            if let Some(base_url) = env.get("ANTHROPIC_BASE_URL") {
                config = config.with_base_url(base_url);
            }
            Ok(config.client().completion(model_id).erase())
        }
        Provider::Bedrock => Err(LlmError::ProviderUnavailable {
            provider,
            reason: "AWS Bedrock SDK transport (`rig/bedrock`) is not enabled in this build; \
                     use ollama, groq, openai, or anthropic instead"
                .to_owned(),
        }),
    }
}
