# Spec: Rig 0.47.1 model hub, hooks, redaction and cassette replay (`qa-llm`, issue #8)
Date: 2026-12-25   Status: built (pending review/PR; choices below still need confirmation)

## My rough points (written before the interview)
Taken from GitHub issue #8 (`[Order 07/12] Rig 0.47.1 Model Hub, Per-Agent LLM Routing, Hooks & Cassette Replay (qa-llm)`).

## What and why
`crates/qa-llm` is the runtime AI layer built on `rig = "=0.47.1"`. It resolves each product agent (`functional`, `security`, `report`) to either one shared model or separate per-agent models from `qa.toml` and CLI overrides, enforces token/cost budgets, handles automatic fallback on transient provider failures, records exact per-agent usage telemetry for `run.json`, scrubs secrets before they reach logs or reports, and supports deterministic offline replay via `rig::cassette::effect_log`.

## Acceptance criteria (numbered; tests are written from these)
### 1. Model Hub and per-agent routing (`hub.rs`, `env.rs`)
1.1 `ModelHub::resolve` supports shared configuration (`model.functional == model.security == model.report`) and split per-agent configuration (`model.functional != model.security`, plus optional distinct `model.report`), building independent `rig::DynModel<Completion>` handles per agent.
1.2 CLI overrides (`--functional-model`, `--security-model`, `--report-model`, parsed as `provider/model` or `model`) take precedence over `qa.toml`. Changing an agent's provider via override without naming a model fails; switching provider clears an inherited fallback model from a different provider.
1.3 Provider resolution supports `ollama` (local-first default `http://localhost:11434`, reading `OLLAMA_API_BASE_URL` or `OLLAMA_HOST` and optional `OLLAMA_API_KEY`), `groq` (`GROQ_API_KEY`), `openai` (`OPENAI_API_KEY`, optional `OPENAI_BASE_URL`), `anthropic` (`ANTHROPIC_API_KEY`, optional `ANTHROPIC_BASE_URL`), and `bedrock` (returns a clear `ProviderUnavailable` error when the optional backend is not compiled in).
1.4 `--env-file` parsing loads `KEY=value` pairs (handling comments, blank lines, optional `export ` prefix, and single/double quotes) into an isolated `EnvSource` without mutating process-global state or echoing secret values in errors.
1.5 `--no-ai` mode bypasses provider initialization and API-key checks, returning deterministic-only execution metadata (`no_ai: true`, empty/disabled agent telemetry) ready for `run.json`.

### 2. Hooks and telemetry (`hooks.rs`, `telemetry.rs`)
2.1 `BudgetHook` implements `rig::agent::AgentHook`, tracks real `input_tokens`, `output_tokens`, `reasoning_tokens`, and `cost_usd` across calls, and stops further LLM calls (returning `CompletionCallAction::stop` / `OutcomeAction::stop`) when `max_input_tokens`, `max_output_tokens`, `max_total_tokens`, or `max_cost_usd` is reached or exceeded.
2.2 `FallbackHook` implements `rig::agent::AgentHook`, tracks per-agent usage telemetry `{ provider, model_id, fallback_used, input_tokens, output_tokens, ... }`, marks `fallback_used: true` on transient (`report.retryable`) provider failures, and selects the configured fallback model route on subsequent attempts.
2.3 `FallbackModelAdapter` (or `serve` fallback handler wrapper) transparently retries a single completion dispatch on the fallback `DynModel<Completion>` when the primary returns a retryable error, recording exact `{ provider, model_id, fallback_used, input_tokens, output_tokens }` in shared telemetry.
2.4 Telemetry distinguishes shared vs split models and serializes cleanly to JSON matching `run.json` expectations.

### 3. Redaction (`redact.rs`)
3.1 `Redactor::scrub` wraps `rig::redact::text` to strip known API key formats (`sk-`, `sk-ant-`, `AIza`, `AKIA`, `ghp_`, JWTs, PEM private keys, assigned secrets), plus Groq keys (`gsk_...`) and any exact registered runtime secrets (such as short test passwords or keys loaded from `--env-file`).
3.2 `Redactor::scrub_json` scrubs every string value inside a `serde_json::Value` (recursing into arrays and objects) without altering keys or non-string primitives.
3.3 Secret values never appear in `LlmError` messages, hook stop reasons, or telemetry output.

### 4. Offline cassette replay (`cassette.rs`)
4.1 `CassetteRecorder` wraps `rig::cassette::effect_log::EffectLogRecorder`, captures served dispatches into an `EffectLog`, and round-trips through JSON files on disk.
4.2 `install_replay` validates the recorded `EffectLog` header and registers offline replayers in `rig::agent::handlers::Handlers` via `rig::cassette::agent::replay::register_all_checking`, allowing deterministic offline tests in `cargo test -p qa-llm` with zero network calls.

### 5. Quality gates
5.1 `cargo fmt --all --check`, `cargo clippy -p qa-llm --all-targets -- -D warnings`, and `cargo test -p qa-llm` pass cleanly.

## Edge cases
- Non-retryable provider errors (for example HTTP 401/403 authentication errors) must NOT silently trigger fallback; they fail directly with a redacted error.
- Empty or whitespace-only secret values registered with `Redactor` are ignored so they never replace every position in a string.
- Missing `fallback_model` on transient failure leaves `fallback_used: false` and surfaces the failure cleanly.
- Missing API key for a required provider fails at `ModelHub::build` time without echoing any key value.
- Usage counters reported as `None` by a provider add `0` cleanly without panicking or fabricating estimates.
- `BudgetHook` checks limits both before dispatch (`on_completion_call`) and after outcome (`on_outcome`) so no further call starts once a cap is exceeded.
- `--env-file` rejects malformed lines with line number only (never quoting the line contents, which may hold a secret).

## Out of scope
- Wiring the 3 agent microservices, role-pack loading, and `DocAck` retry loops (issue #10).
- CLI argument parsing and writing the full `run.json` file (issue #11).
- Live AWS Bedrock SDK transport (`rig-bedrock` pulls in the AWS SDK; deferred behind an optional backend until requested).
- Real network calls inside automated tests.

## Choices to confirm
- `docs/DECISIONS.md` has an older Agreed row ("One Groq model") alongside an open question in `docs/PROGRESS.md` asking whether multi-provider routing from issue #8 supersedes it. This crate implements the multi-provider routing required by issue #8 and `qa-core::config::Provider`.
- `Provider::Bedrock` is modeled in the API and returns `LlmError::ProviderUnavailable` until AWS SDK integration is explicitly enabled, avoiding heavy AWS SDK compile overhead by default.
- Cost enforcement uses the provider-reported or `rig` catalog `Usage.cost.total` when present; callers may also configure optional per-1M-token fallback pricing rates in `ModelPricing` for models not listed in `rig`'s built-in catalog.

## Open questions
- Should a future PR enable `rig/bedrock` behind a Cargo feature flag for users running on AWS Bedrock?
