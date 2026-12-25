//! `qa.toml`: which model each agent uses. Unknown fields are errors.
//!
//! API keys never go in this file. They come from environment variables.

use serde::{Deserialize, Serialize};

use crate::types::AgentKind;

/// Why a `qa.toml` was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    /// Not valid TOML, or it has an unknown or wrongly typed field.
    #[error("qa.toml line {line}: {message}")]
    Parse {
        /// 1-based line number.
        line: usize,
        /// What is wrong, without quoting the file.
        message: String,
    },
    /// The file parses, but an agent's model settings make no sense.
    #[error("qa.toml [model.{agent}]: {message}")]
    Model {
        /// The agent whose settings are wrong.
        agent: AgentKind,
        /// What is wrong.
        message: String,
    },
}

/// A supported model provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    /// A local Ollama server.
    Ollama,
    /// Groq.
    Groq,
    /// `OpenAI` or a compatible API.
    OpenAi,
    /// Anthropic Claude.
    Anthropic,
    /// AWS Bedrock.
    Bedrock,
}

/// The settled model settings for one agent.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgentModelConfig {
    /// Who serves the model.
    pub provider: Provider,
    /// The provider's model ID.
    pub model: String,
    /// Used when the main model fails for a passing reason.
    pub fallback_model: Option<String>,
    /// 0.0 to 2.0. `None` leaves it to the provider.
    pub temperature: Option<f64>,
    /// Most tokens in one answer. `None` leaves it to the provider.
    pub max_tokens: Option<u32>,
}

/// One `[model.*]` block as written. Missing fields come from `[model.default]`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelBlock {
    provider: Option<Provider>,
    model: Option<String>,
    fallback_model: Option<String>,
    temperature: Option<f64>,
    max_tokens: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelBlocks {
    #[serde(default)]
    default: ModelBlock,
    #[serde(default)]
    functional: ModelBlock,
    #[serde(default)]
    security: ModelBlock,
    #[serde(default)]
    report: ModelBlock,
}

/// A parsed `qa.toml`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QaConfig {
    #[serde(default)]
    model: ModelBlocks,
}

impl QaConfig {
    /// Parses and checks a `qa.toml`. A file with no `[model]` settings is fine (`--no-ai`).
    ///
    /// # Errors
    /// If the file has an unknown field, a wrong type, or an agent without a usable model.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text).map_err(|error| {
            // Not `error.to_string()`: that quotes the line, which may hold a pasted key.
            let start = error.span().map_or(0, |span| span.start);
            ConfigError::Parse {
                line: text.bytes().take(start).filter(|b| *b == b'\n').count() + 1,
                message: error.message().to_owned(),
            }
        })?;
        if config != Self::default() {
            for agent in AgentKind::ALL {
                config.model_for(agent)?;
            }
        }
        Ok(config)
    }

    /// The model settings for `agent`: its own block, filled in from `[model.default]`.
    ///
    /// # Errors
    /// If no provider or model is set, or a value is out of range.
    pub fn model_for(&self, agent: AgentKind) -> Result<AgentModelConfig, ConfigError> {
        let fail = |message: &str| ConfigError::Model {
            agent,
            message: message.to_owned(),
        };
        let own = match agent {
            AgentKind::Functional => &self.model.functional,
            AgentKind::Security => &self.model.security,
            AgentKind::Report => &self.model.report,
        };
        let default = &self.model.default;
        let provider = own
            .provider
            .or(default.provider)
            .ok_or_else(|| fail("no provider set"))?;

        // A model ID only means something to its own provider, so don't mix the two.
        let same_provider = default.provider == Some(provider);
        let inherited = |field: &Option<String>| field.clone().filter(|_| same_provider);
        let model = own
            .model
            .clone()
            .or_else(|| inherited(&default.model))
            .filter(|model| !model.trim().is_empty())
            .ok_or_else(|| fail("no model set for this provider"))?;

        let settings = AgentModelConfig {
            provider,
            model,
            fallback_model: own
                .fallback_model
                .clone()
                .or_else(|| inherited(&default.fallback_model)),
            temperature: own.temperature.or(default.temperature),
            max_tokens: own.max_tokens.or(default.max_tokens),
        };
        if settings
            .temperature
            .is_some_and(|t| !(0.0..=2.0).contains(&t))
        {
            return Err(fail("temperature must be between 0 and 2"));
        }
        if settings.max_tokens == Some(0) {
            return Err(fail("max_tokens must be more than 0"));
        }
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHARED: &str = r#"
[model.default]
provider = "groq"
model = "llama-a"
fallback_model = "llama-b"
temperature = 0.2
max_tokens = 4096
"#;

    #[test]
    fn c3_1_unknown_fields_fail_at_every_level() {
        for extra in [
            "surprise = 1",
            "[surprise]",
            "[model.surprise]",
            "[model.report]\nmodle = 'x'",
        ] {
            // Top-level keys must come before the first table.
            let text = format!("{extra}\n{SHARED}");
            let error = QaConfig::parse(&text).unwrap_err();
            assert!(
                matches!(error, ConfigError::Parse { .. }),
                "{extra}: {error}"
            );
        }
    }

    #[test]
    fn c3_2_agents_share_a_model_or_use_different_ones() {
        let shared = QaConfig::parse(SHARED).unwrap();
        assert_eq!(
            shared.model_for(AgentKind::Functional),
            shared.model_for(AgentKind::Security)
        );

        let text =
            format!("{SHARED}\n[model.security]\nprovider = 'anthropic'\nmodel = 'claude-x'\n");
        let split = QaConfig::parse(&text).unwrap();
        let functional = split.model_for(AgentKind::Functional).unwrap();
        let security = split.model_for(AgentKind::Security).unwrap();
        assert_eq!(
            (functional.provider, functional.model.as_str()),
            (Provider::Groq, "llama-a")
        );
        assert_eq!(
            (security.provider, security.model.as_str()),
            (Provider::Anthropic, "claude-x")
        );
        assert_eq!(
            security.fallback_model, None,
            "a Groq fallback is no use to Anthropic"
        );
        assert_eq!(security.temperature, Some(0.2));
    }

    #[test]
    fn c3_3_changing_the_provider_needs_a_model() {
        let text = format!("{SHARED}\n[model.report]\nprovider = 'ollama'\n");
        let error = QaConfig::parse(&text).unwrap_err();
        assert!(
            matches!(
                error,
                ConfigError::Model {
                    agent: AgentKind::Report,
                    ..
                }
            ),
            "{error}"
        );
    }

    #[test]
    fn every_agent_needs_a_model_once_any_is_set() {
        let error = QaConfig::parse("[model.functional]\nprovider='groq'\nmodel='a'").unwrap_err();
        assert!(
            matches!(
                error,
                ConfigError::Model {
                    agent: AgentKind::Security,
                    ..
                }
            ),
            "{error}"
        );
        assert!(QaConfig::parse("").is_ok(), "--no-ai needs no models");
    }

    #[test]
    fn values_out_of_range_fail() {
        for bad in [
            "temperature = 3.0",
            "max_tokens = 0",
            "max_tokens = -1",
            "model = ' '",
        ] {
            let text = format!("{SHARED}\n[model.report]\n{bad}\n");
            assert!(QaConfig::parse(&text).is_err(), "{bad}");
        }
    }

    #[test]
    fn c3_4_errors_never_quote_a_pasted_key() {
        let text = format!("{SHARED}api_key = 'gsk_supersecretvalue123'\n");
        let error = QaConfig::parse(&text).unwrap_err();
        assert!(
            !format!("{error} {error:?}").contains("supersecret"),
            "{error}"
        );
        assert!(error.to_string().contains("line 8"), "{error}");
        assert!(error.to_string().contains("api_key"), "{error}");
    }
}
