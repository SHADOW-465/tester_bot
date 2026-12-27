# Spec: Role pack loader, Read-Before-Work gates, and 3 Rig agents (`qa-agents`, issue #10)
Date: 2026-12-25   Status: built (branch `bot`)

## My rough points (written before the interview)
Taken from GitHub issue #10 (`[Order 09/12] Role Pack Loader, Read-Before-Work Gates & 3 Rig Agent Microservices (qa-agents)`), `docs/design/plan_v3.md`, `crates/qa-core`, `crates/qa-llm`, and the 35-file role packs under `crates/qa-agents/roles/`.

## What and why
`crates/qa-agents` implements **Rig `0.47.1` Option B** ("rig inside every agent role"): compile-time and runtime validation of all role documents (`TEAM_SOUL.md` + 11 files for each of `functional`, `security`, and `report`), the two-stage **Read-Before-Work Gate** (`RoleAck` -> `DocAck` / `ReportAck`), deterministic validation against `qa-core`, one retry before safe degradation (`DOC COVERAGE INCOMPLETE` / `REPORT FALLBACK USED`), and three independent Rig agent microservices (`POST /v1/agents/{functional,security,report}/...`) alongside an orchestrator supporting both in-process and HTTP microservice dispatch.

## Acceptance criteria (numbered; tests are written from these)
### 1. Compile-time and startup role-pack loading (`build.rs`, `prompts.rs`)
1.1 `build.rs` validates at compile time that `roles/TEAM_SOUL.md` and all 11 files (`ROLE_FILES`) exist and are non-empty for `functional`, `security`, and `report`, embedding normalized (BOM-stripped, `\r\n -> \n`) contents and SHA-256 digests.
1.2 `RolePackStore::from_roles_dir` normalizes BOM + CRLF -> LF, computes per-file and `combined_sha256` (`RolePackManifest`), and fails immediately with `AgentInitError::MissingRoleFile` or `AgentInitError::EmptyRoleFile` if `TEAM_SOUL.md` or any of the 11 role files is missing or empty for any agent **before any LLM call is made**.
1.3 Overriding via `--roles-dir` flags `custom_roles = true` whenever any agent's `combined_sha256` differs from the bundled release hash, and leaves `custom_roles = false` when contents match after CRLF/BOM normalization.

### 2. Read-Before-Work Gates (`agents/mod.rs`)
2.1 **Stage A (`RoleAck`):** Rejects any output whose `role_ack` mismatches `agent`, `role_pack_hash`, `ready != true`, or omits any file in `ROLE_FILES`.
2.2 **Stage B1 (`DocAck` — `functional`, `security`):** Rejects any `DocAck` with wrong `doc_hash`, wrong `role_pack_hash`, missing/duplicate/unknown section, summary `> 20` words, or any missing tier-required requirement (`L1: P0`, `L2: P0+P1`, `L3: all` — one unmapped requirement at `L3` rejects the entire plan).
2.3 **Plan Case Validation:** Rejects duplicate `case_id`s, invalid `TestCase::validate()` cases (cross-agent steps, missing asserts, non-harmless `probe_reflect`), `mode == "full"` or mutating steps during a `read`-only run, targets outside `allowed_hosts`, secret literals (`qa_core::secrets`), `> 5` wrong-login attempts, and `COM-01` on live non-local/non-staging targets.
2.4 **Retry & Degradation (Planners):** On Stage A/B or case validation failure, feeds all collected `Rejection` reasons into 1 explicit retry (`prompt_typed::<T>().retries(2)`). After 2 failed attempts (or `--no-ai` / LLM budget failure), returns `DocCoverageIncomplete { doc_coverage_incomplete: true, cases: [] }` so built-in rules run alone.
2.5 **Stage B2 (`ReportAck` & `verify_report` — `report`):** Enforces `qa_core::verify::verify_report` (1:1 `Verdict` status/severity/rule parity, exact `cited_case_ids` and `verdict_count`, non-empty `fix` and `evidence`, exact `blocked_hosts` sums, active banners, verbatim disclaimer, zero unmasked secrets, static `html_body`). After 2 failures (or `--no-ai`), returns `ReportOutcome::FallbackUsed { report_fallback_used: true }` alongside a deterministic fallback HTML report.

### 3. Three Rig Microservices, Axum Handlers & Orchestrator (`agents/*.rs`, `orchestrator.rs`)
3.1 `FunctionalAgent`, `SecurityAgent`, and `ReportAgent` wrap `rig::agent::AgentBuilder` + `prompt_typed::<T>().retries(2)`, binding to `ModelHub` (`qa-llm`) for live/mock execution or `Handlers` + `rig_cassette::effect_log` (`qa_llm::install_replay`) for offline replay, recording per-agent `AgentUsageRecord` and `RunLlmTelemetry` (`shared_planner_model` accurate for shared vs distinct LLMs).
3.2 Axum routers serve `POST /v1/agents/functional/plan`, `POST /v1/agents/security/plan`, `POST /v1/agents/report/generate`, and `GET /health`.
3.3 `AgentClient` and `AgentOrchestrator` support both `InProcessAgentClient` (single-machine CLI) and `HttpAgentClient` (distributed HTTP microservices over `reqwest::Client` with `.no_proxy()`), assembling combined `RunLlmTelemetry`, `custom_roles`, `doc_coverage_incomplete`, and `report_fallback_used`.

### 4. Quality Gates & Offline Cassette Tests
4.1 Both shared-LLM (`functional == security`) and split-LLM (`functional != security != report`) flows pass offline via `rig_cassette` record/replay tests with zero network calls.
4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, and `cargo test --workspace --locked` pass cleanly.

### 5. Answer schemas fit strict providers (added 2026-12-27)
Found by a real run with Groq: its models refused the plan schemas (HTTP 400), so neither planner wrote a plan. Cassette tests never sent a schema to a real provider. Strict providers refuse a free-form map, a schema that accepts anything, an `anyOf` with a `null` branch, and a `format` on an integer.
5.1 The schemas of `FunctionalPlan`, `SecurityPlan` and `ReportOutput` contain none of those four.
5.2 `doc_ack.map` and a request step's `headers` are asked for as a list of `{ "key", "value" }`. The old object form (`{ "FR-01": ... }`) still parses, so recorded runs and the YAML cases keep working.
5.3 A request step's `body` is asked for as JSON text or `null`. Text holding a JSON object or array becomes that value; any other text stays text; an object still parses.
5.4 `auth` (page and request) and the report finding's `severity` may be `null`, written as one `enum` list that includes `null`.
5.5 Counts are plain integers (`minimum: 0`), with no `format`.
5.6 Checked by hand on 2026-12-27 with a captured Groq request: the three schemas, with these changes applied, are accepted by `openai/gpt-oss-20b`. After the fix, the CI-built installer was run against Groq (`openai/gpt-oss-120b`, `gpt-oss-20b`, `qwen/qwen3.8-27b`): the schemas are accepted, but Groq's free tier then refuses every request as too large (limit 7000 to 8000 tokens a minute; our request is about 22,000 tokens, mostly the role pack). So a full AI run on Groq needs a paid tier, or another provider.

## Edge cases
- A `qa-doc.md` edited with CRLF and UTF-8 BOM hashes identically to LF (`qa_core::doc::parse`), and `--roles-dir` files with CRLF + BOM match bundled LF SHA-256 hashes without spuriously setting `custom_roles = true`.
- Relative URL targets (`/login`, `?q=1`, `#section`) pass `allowed_hosts` validation; absolute URLs targeting unlisted external hosts (`https://evil.example/steal`) are rejected deterministically.
- `probe_reflect` or `POST`/`PUT`/`PATCH`/`DELETE` in `read` mode is rejected at the agent gate even before `qa-runner` executes.

## Out of scope
- Running browser steps, saving Playwright storage state, or running OSV/gitleaks checks (`qa-runner`, issue #9).
- App profiling, risk scoring, and computing `Verdict` from `run.json` (`qa-rules`, issue #7).
- CLI subcommands (`qa run`, `qa serve`) and writing `run.json` to disk (`qa-server`, issue #11).

## Choices to confirm
- Add `axum` (`0.8`, minimal `default-features = false` with `json`, `tokio`, `http1`) to `[workspace.dependencies]` for the three agent HTTP endpoints (`POST /v1/agents/*/plan|generate`), matching `docs/DECISIONS.md` (`hyper 1` / `Axum (#11)`).
- Define `FunctionalPlan` and `SecurityPlan` in `qa-agents` (`#[serde(deny_unknown_fields)]`, `{ role_ack, doc_ack, cases }`) matching `crates/qa-agents/roles/{functional,security}/spec.md`, while using `qa_core::types::ReportOutput` directly for the Report agent.
- Include a lightweight deterministic HTML fallback generator in `agents/report.rs` when `ReportOutcome::FallbackUsed` triggers, keeping the crate self-contained until `qa-runner` (#9) provides its own fallback renderer.

## Open questions
- Once `qa-rules` (#7) and `qa-runner` (#9) merge, should `qa-server` (#11) share the exact rule/crawl summary DTOs or map them into `qa-agents` request structs? (Designed with clean serializable DTOs in `prompts.rs` so either is trivial.)
