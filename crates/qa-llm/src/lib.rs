//! Rig (`=0.47.1`) per-agent model hub, hooks, redaction, and offline cassette replay.
//!
//! - [`hub`]: resolves shared or per-agent `rig::DynModel<Completion>` instances from `qa.toml`
//!   and CLI overrides (`--functional-model`, `--security-model`, `--report-model`), plus `--no-ai`
//! - [`env`]: isolated `--env-file` loading without mutating process-global state
//! - [`hooks`]: `BudgetHook`, `FallbackHook`, and `FallbackModelHandler`
//! - [`telemetry`]: per-agent usage telemetry serialized into `run.json`
//! - [`redact`]: secret scrubbing wrapping `rig::redact::text`
//! - [`cassette`]: `EffectLogRecorder` and `rig::cassette` offline replay helpers

pub mod cassette;
pub mod env;
pub mod error;
pub mod hooks;
pub mod hub;
pub mod redact;
pub mod telemetry;

pub use cassette::{
    CassetteRecorder, install_replay, install_replay_checking, load_effect_log, save_effect_log,
};
pub use env::{EnvSource, parse_env_file};
pub use error::LlmError;
pub use hooks::{BudgetHook, BudgetLimits, FallbackHook, FallbackModelHandler, TelemetryHandle};
pub use hub::{ModelHub, ModelOverrides, ResolvedAgentModel};
pub use redact::{REDACTED, Redactor, scrub_text};
pub use telemetry::{AgentUsageRecord, ModelPricing, RunLlmTelemetry};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use qa_core::config::{Provider, QaConfig};
    use qa_core::types::AgentKind;
    use rig::agent::{AgentBuilder, HookContext};
    use rig::completion::{CompletionRequest, Usage};
    use rig::effect::{Answered, EffectKind, model_key};
    use rig::error::ErrorReport;
    use rig::handlers::Handlers;
    use rig::serve::adapters::ModelAdapter;
    use rig::test_utils::{MockCompletionModel, MockTurn};

    use super::*;

    const SHARED_TOML: &str = r#"
[model.default]
provider = "groq"
model = "llama-3.3-70b-versatile"
fallback_model = "llama-3.1-8b-instant"
temperature = 0.2
max_tokens = 4096
"#;

    const SPLIT_TOML: &str = r#"
[model.default]
provider = "groq"
model = "llama-3.3-70b-versatile"
fallback_model = "llama-3.1-8b-instant"
temperature = 0.2
max_tokens = 4096

[model.security]
provider = "anthropic"
model = "claude-sonnet-4-20250514"
fallback_model = "claude-haiku-4-5"

[model.report]
provider = "ollama"
model = "qwen2.5:14b"
"#;

    fn test_env() -> EnvSource {
        EnvSource::from_map(std::collections::BTreeMap::new())
            .with_var("GROQ_API_KEY", "gsk_testGroqKey1234567890")
            .with_var("ANTHROPIC_API_KEY", "sk-ant-testAnthropicKey1234567890")
            .with_var("OPENAI_API_KEY", "sk-testOpenAiKey12345678901234567890")
            .with_var("OLLAMA_HOST", "http://127.0.0.1:11434")
    }

    fn usage_with(input: u64, output: u64) -> Usage {
        let mut usage = Usage::new();
        usage.input_tokens = Some(input);
        usage.output_tokens = Some(output);
        usage.total_tokens = Some(input + output);
        usage
    }

    #[test]
    fn c1_1_shared_and_split_model_hub_resolution() {
        let env = test_env();

        let shared_cfg = QaConfig::parse(SHARED_TOML).unwrap();
        let shared = ModelHub::build(&shared_cfg, &ModelOverrides::default(), &env).unwrap();
        assert!(!shared.is_no_ai());
        assert!(shared.shares_planner_model());
        let f = shared.model_for(AgentKind::Functional).unwrap();
        let s = shared.model_for(AgentKind::Security).unwrap();
        assert_eq!(f.config.provider, s.config.provider);
        assert_eq!(f.config.model, s.config.model);
        assert_eq!(f.model.id(), Some("llama-3.3-70b-versatile"));
        assert_eq!(s.model.id(), Some("llama-3.3-70b-versatile"));
        assert!(f.fallback_model.is_some());

        let split_cfg = QaConfig::parse(SPLIT_TOML).unwrap();
        let split = ModelHub::build(&split_cfg, &ModelOverrides::default(), &env).unwrap();
        assert!(!split.shares_planner_model());
        let f = split.model_for(AgentKind::Functional).unwrap();
        let s = split.model_for(AgentKind::Security).unwrap();
        let r = split.model_for(AgentKind::Report).unwrap();
        assert_eq!(
            (f.config.provider, f.model.id()),
            (Provider::Groq, Some("llama-3.3-70b-versatile"))
        );
        assert_eq!(
            (s.config.provider, s.model.id()),
            (Provider::Anthropic, Some("claude-sonnet-4-20250514"))
        );
        assert_eq!(
            (r.config.provider, r.model.id()),
            (Provider::Ollama, Some("qwen2.5:14b"))
        );
        assert!(s.fallback_model.is_some());
        assert!(r.fallback_model.is_none());
    }

    #[test]
    fn c1_2_cli_overrides_precedence_and_validation() {
        let cfg = QaConfig::parse(SHARED_TOML).unwrap();
        let overrides = ModelOverrides {
            functional: Some("llama-3.1-8b-instant".to_owned()),
            security: Some("openai/gpt-4o-mini".to_owned()),
            report: Some("ollama/qwen2.5:14b".to_owned()),
        };
        let resolved = ModelHub::resolve_configs(&cfg, &overrides).unwrap();
        assert_eq!(
            resolved[&AgentKind::Functional].provider,
            Provider::Groq,
            "model-only override keeps qa.toml provider"
        );
        assert_eq!(
            resolved[&AgentKind::Functional].model,
            "llama-3.1-8b-instant"
        );
        assert_eq!(resolved[&AgentKind::Security].provider, Provider::OpenAi);
        assert_eq!(
            resolved[&AgentKind::Security].fallback_model,
            None,
            "switching provider clears inherited fallback model"
        );
        assert_eq!(resolved[&AgentKind::Report].provider, Provider::Ollama);

        let bad_missing_model = ModelOverrides {
            security: Some("anthropic/".to_owned()),
            ..ModelOverrides::default()
        };
        assert!(matches!(
            ModelHub::resolve_configs(&cfg, &bad_missing_model),
            Err(LlmError::InvalidOverride {
                agent: AgentKind::Security,
                ..
            })
        ));
    }

    #[test]
    fn c1_3_missing_key_and_bedrock_unavailable() {
        let cfg = QaConfig::parse(SHARED_TOML).unwrap();
        let empty_env = EnvSource::from_map(std::collections::BTreeMap::new());
        let err = ModelHub::build(&cfg, &ModelOverrides::default(), &empty_env).unwrap_err();
        assert!(matches!(
            err,
            LlmError::MissingEnv {
                provider: Provider::Groq,
                var: "GROQ_API_KEY"
            }
        ));

        let bedrock_cfg = QaConfig::parse(
            "[model.default]\nprovider = 'bedrock'\nmodel = 'anthropic.claude-3'\n",
        )
        .unwrap();
        let err =
            ModelHub::build(&bedrock_cfg, &ModelOverrides::default(), &empty_env).unwrap_err();
        assert!(matches!(
            err,
            LlmError::ProviderUnavailable {
                provider: Provider::Bedrock,
                ..
            }
        ));
    }

    #[test]
    fn c1_4_env_file_parsing_and_no_secret_echo() {
        let env_text = "\u{feff}# comment\n\
            export GROQ_API_KEY=\"gsk_secretvalue1234567890\"\n\
            TEST_USER_PASS='my-short-pw'\n\
            OLLAMA_HOST=http://127.0.0.1:11434\n";
        let map = parse_env_file(env_text).unwrap();
        assert_eq!(map["GROQ_API_KEY"], "gsk_secretvalue1234567890");
        assert_eq!(map["TEST_USER_PASS"], "my-short-pw");
        assert_eq!(map["OLLAMA_HOST"], "http://127.0.0.1:11434");

        let bad_env = "GROQ_API_KEY=gsk_supersecret1234567890\nbadline_without_equals_SECRETKEY\n";
        let err = parse_env_file(bad_env).unwrap_err();
        assert!(err.to_string().contains("line 2"));
        assert!(!err.to_string().contains("SECRETKEY"));
    }

    #[test]
    fn c1_5_no_ai_mode_bypasses_providers() {
        let hub = ModelHub::no_ai();
        assert!(hub.is_no_ai());
        assert!(hub.model_for(AgentKind::Functional).is_none());
        let telemetry = hub.initial_telemetry();
        assert!(telemetry.no_ai);
        assert!(telemetry.agents.is_empty());
        let json = serde_json::to_value(&telemetry).unwrap();
        assert_eq!(json["no_ai"], true);
    }

    #[tokio::test]
    async fn c2_1_budget_hook_stops_further_calls_on_token_and_cost_limits() {
        let model = MockCompletionModel::from_turns([
            MockTurn::text("first").with_usage(usage_with(60, 50)),
            MockTurn::text("second").with_usage(usage_with(60, 50)),
        ]);
        let telemetry = TelemetryHandle::new(
            AgentKind::Functional,
            Provider::Groq,
            "mock-model",
            Some(ModelPricing {
                input_per_million_usd: 100.0,
                output_per_million_usd: 100.0,
            }),
        );
        let budget = BudgetHook::new(
            BudgetLimits {
                max_total_tokens: Some(100),
                ..BudgetLimits::default()
            },
            telemetry.clone(),
        );
        let agent = AgentBuilder::new(model).add_hook(budget).build();
        let err = agent.prompt("hello").await.unwrap_err();
        assert!(err.to_string().contains("budget exceeded"), "{err}");
        let snap = telemetry.snapshot();
        assert_eq!(snap.input_tokens, 60);
        assert_eq!(snap.output_tokens, 50);
        assert_eq!(snap.calls, 1);

        let cost_telemetry = TelemetryHandle::new(
            AgentKind::Security,
            Provider::Anthropic,
            "mock-cost",
            Some(ModelPricing {
                input_per_million_usd: 10_000.0,
                output_per_million_usd: 10_000.0,
            }),
        );
        let cost_budget = BudgetHook::new(
            BudgetLimits {
                max_cost_usd: Some(0.50),
                ..BudgetLimits::default()
            },
            cost_telemetry.clone(),
        );
        let cost_model = MockCompletionModel::from_turns([
            MockTurn::text("expensive").with_usage(usage_with(40, 20))
        ]);
        let cost_agent = AgentBuilder::new(cost_model).add_hook(cost_budget).build();
        let err = cost_agent.prompt("check").await.unwrap_err();
        assert!(err.to_string().contains("cost limit reached"), "{err}");
        assert!(cost_telemetry.snapshot().cost_usd >= 0.50);
    }

    #[tokio::test]
    async fn c2_2_c2_3_fallback_handler_and_hook_switch_on_transient_failure() {
        let status_turn = |status: u16, body: &str| {
            serde_json::from_value::<MockTurn>(serde_json::json!({
                "response": {
                    "Err": {
                        "ProviderResponse": {
                            "status": status,
                            "body": body,
                            "provider_request_id": null,
                            "code": null,
                            "transient": null,
                            "refusal": false
                        }
                    }
                }
            }))
            .unwrap()
        };
        let primary = MockCompletionModel::from_turns([status_turn(
            503,
            "overloaded with key gsk_abcdefghijklmnop1234",
        )]);
        let fallback = MockCompletionModel::from_turns([
            MockTurn::text("fallback answer").with_usage(usage_with(12, 8))
        ]);
        let telemetry = TelemetryHandle::new(
            AgentKind::Functional,
            Provider::Groq,
            "llama-3.3-70b-versatile",
            None,
        );
        let redactor = Redactor::new();
        let handler = FallbackModelHandler::new(
            "default",
            primary.erase(),
            Some(("llama-3.1-8b-instant".to_owned(), fallback.erase())),
            telemetry.clone(),
        )
        .with_redactor(redactor);

        let handlers = Handlers::default();
        let key = model_key("qa/default");
        handlers.register(key.clone(), handler).unwrap();
        let agent = AgentBuilder::over_handlers(handlers, "qa", key)
            .add_hook(BudgetHook::new(BudgetLimits::default(), telemetry.clone()))
            .build();
        let response = agent.prompt("plan cases").await.unwrap();
        assert!(
            response.output().contains("fallback answer"),
            "{}",
            response.output()
        );

        let record = telemetry.snapshot();
        assert!(record.fallback_used);
        assert_eq!(record.provider, Provider::Groq);
        assert_eq!(record.model_id, "llama-3.1-8b-instant");
        assert_eq!(record.input_tokens, 12);
        assert_eq!(record.output_tokens, 8);
        assert!(
            !record
                .fallback_reason
                .as_deref()
                .unwrap_or_default()
                .contains("gsk_"),
            "fallback reason must be scrubbed"
        );

        // Non-retryable 401 must NOT fall back.
        let auth_primary = MockCompletionModel::from_turns([status_turn(401, "nope")]);
        let auth_fallback = MockCompletionModel::from_turns([MockTurn::text("should not run")]);
        let auth_telemetry =
            TelemetryHandle::new(AgentKind::Security, Provider::Groq, "primary", None);
        let auth_handler = FallbackModelHandler::new(
            "default",
            auth_primary.erase(),
            Some(("fallback".to_owned(), auth_fallback.erase())),
            auth_telemetry.clone(),
        );
        let auth_handlers = Handlers::default();
        let auth_key = model_key("qa/sec");
        auth_handlers
            .register(auth_key.clone(), auth_handler)
            .unwrap();
        let auth_agent = AgentBuilder::over_handlers(auth_handlers, "qa", auth_key).build();
        assert!(auth_agent.prompt("check").await.is_err());
        assert!(!auth_telemetry.snapshot().fallback_used);

        // Direct FallbackHook unit check for retryable error activating fallback route selection.
        let hook_telemetry =
            TelemetryHandle::new(AgentKind::Report, Provider::Groq, "primary", None);
        let hook = FallbackHook::new(
            Some("fallback".into()),
            Some("llama-3.1-8b-instant".to_owned()),
            hook_telemetry.clone(),
        );
        let retryable =
            ErrorReport::new(rig::error::ErrorKind::Http, "timeout").with_retryable(true);
        assert!(hook.record_failure(&retryable));
        assert!(hook.fallback_used());
        assert!(hook_telemetry.snapshot().fallback_used);
        let _ = std::mem::size_of::<HookContext>();
    }

    #[test]
    fn c2_4_telemetry_serializes_cleanly_for_run_json() {
        let mut run = RunLlmTelemetry::new(false);
        let mut f = AgentUsageRecord::new(Provider::Groq, "llama-3.3-70b-versatile");
        f.record_usage(&usage_with(100, 50), None);
        let mut s = AgentUsageRecord::new(Provider::Anthropic, "claude-sonnet-4-20250514");
        s.mark_fallback("claude-haiku-4-5", "503".to_owned());
        s.record_usage(&usage_with(200, 80), None);
        run.set_agent(AgentKind::Functional, f);
        run.set_agent(AgentKind::Security, s);

        let value = serde_json::to_value(&run).unwrap();
        assert_eq!(value["no_ai"], false);
        assert_eq!(value["shared_planner_model"], false);
        assert_eq!(value["agents"]["functional"]["input_tokens"], 100);
        assert_eq!(value["agents"]["security"]["fallback_used"], true);
        assert_eq!(value["agents"]["security"]["model_id"], "claude-haiku-4-5");
        assert_eq!(run.total_input_tokens(), 300);
        assert_eq!(run.total_output_tokens(), 130);
    }

    #[test]
    fn c3_1_c3_2_redactor_strips_keys_and_registered_passwords() {
        let redactor = Redactor::new().with_secrets(["pw!", "my-test-password"]);
        let raw = "ANTHROPIC_API_KEY=sk-ant-api03-abcdefghijklmnopqrstuvwxyz \
                   GROQ=gsk_abcdefghijklmnopqrstuvwxyz1234 \
                   OPENAI=sk-abcdefghijklmnopqrstuvwxyz1234567890 \
                   PASS=my-test-password short=pw!";
        let scrubbed = redactor.scrub(raw);
        for leaked in [
            "sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
            "gsk_abcdefghijklmnopqrstuvwxyz1234",
            "sk-abcdefghijklmnopqrstuvwxyz1234567890",
            "my-test-password",
            "pw!",
        ] {
            assert!(!scrubbed.contains(leaked), "leaked {leaked} in {scrubbed}");
        }
        assert!(scrubbed.contains(REDACTED));

        let mut payload = serde_json::json!({
            "msg": "token=gsk_abcdefghijklmnopqrstuvwxyz1234",
            "nested": ["my-test-password", 42, true],
            "ok": "nothing secret"
        });
        assert!(redactor.scrub_json(&mut payload));
        assert_eq!(payload["nested"][0], REDACTED);
        assert_eq!(payload["nested"][1], 42);
        assert_eq!(payload["ok"], "nothing secret");
        assert!(!payload["msg"].as_str().unwrap().contains("gsk_"));
    }

    #[tokio::test]
    async fn c4_1_c4_2_cassette_record_and_offline_replay() {
        let key = model_key("qa/model:functional");
        let recorded_handlers = Handlers::default();
        recorded_handlers
            .register(
                key.clone(),
                ModelAdapter::new(
                    "functional",
                    MockCompletionModel::from_turns([
                        MockTurn::text("{\"ready\":true}").with_usage(usage_with(21, 9))
                    ]),
                ),
            )
            .unwrap();
        let recorder = CassetteRecorder::new();
        recorded_handlers.record_to(recorder.recorder());

        let kind = EffectKind::Completion {
            request: Arc::new(CompletionRequest::new("ack role pack")),
            stream: false,
        };
        let live_answer = recorded_handlers
            .dispatch(&key, kind.clone())
            .await
            .unwrap();
        let log = recorder.take();
        assert!(!log.is_empty());

        let tmp_path =
            std::env::temp_dir().join(format!("qa-llm-cassette-test-{}.json", std::process::id()));
        save_effect_log(&log, &tmp_path).unwrap();
        let loaded = load_effect_log(&tmp_path).unwrap();
        let _ = std::fs::remove_file(&tmp_path);

        let replay_handlers = Handlers::default();
        install_replay(&loaded, &replay_handlers).unwrap();
        let replay_answer = replay_handlers.dispatch(&key, kind).await.unwrap();
        let (Answered::Completion(live), Answered::Completion(replayed)) =
            (live_answer, replay_answer)
        else {
            panic!("expected completion answers");
        };
        assert_eq!(live.choice, replayed.choice);
        assert_eq!(live.usage, replayed.usage);
    }
}
