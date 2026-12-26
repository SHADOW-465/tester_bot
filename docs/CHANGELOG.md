# Changelog
Newest first. One line per merged change, written for users.

- 2026-12-26: Local models on Ollama now get a 16K context window, so they see the whole test document instead of the first 2000 tokens. Found by running the tool with `llama3.1:8b` on Colab
- 2026-12-26: A slow or stuck AI model can no longer cost you the whole run: the planners and the report agent each get a third of `--max-seconds`, then the built-in checks and the code-written report take over. A planner that gives no plan now says why on screen
- 2026-12-26: Added `eval/` golden evaluation suite (`RUBRIC.md`, `requests.yaml`, `juice_shop_expected.yaml`, `run_eval.py`), 13 reference cases (`tests/cases/*.yaml`), and Section 9 Done Criteria / Juice Shop integration tests (`crates/qa-server/tests/eval_done_criteria.rs`, issue #12).
- 2026-12-25: Added `crates/qa-agents` (compile-time and `--roles-dir` role-pack loader, two-stage Read-Before-Work gates, three Rig `=0.47.1` agent microservices, Axum HTTP routers and `AgentOrchestrator`, issue #10). Not yet wired into the CLI
- 2026-12-25: Added the Rust `qa` command and web API (`crates/qa-server`, issue #11): `qa run` with Ctrl+C handling, `qa serve`, `qa lint-doc`, `qa setup`, `qa doctor`, `qa version`. The TypeScript tool still works
- 2026-12-25: Added the Rust runner and its Playwright sidecar (`crates/qa-runner`, `services/playwright-runner/`, issue #9). Nothing changes for users yet
- 2026-12-25: Added the rule packs (`rules/`) and the Rust rule engine (`crates/qa-rules`, issue #7). Nothing changes for users yet
- 2026-12-25: Added the Rust guard (`crates/qa-guard`, issue #5). Nothing changes for users yet; the tool still uses the TypeScript guard
- 2026-12-25: The Windows ZIP no longer includes the `crates/` and `docs/` folders, which the tool never used
- 2026-12-25: Added `crates/qa-llm` (Rig `=0.47.1` model hub, per-agent routing, budget/fallback hooks, secret redaction and offline cassette replay, issue #8). Not yet wired into the CLI
- 2026-12-25: Added the Rust foundation (`crates/qa-core`, issue #3). Nothing changes for users yet
- 2026-12-25: First working version. `qa run --url <site>` crawls a site through the guard and writes report.html and run.json (no AI yet)

| Date | What changed for users | Spec |
| - | - | - |
