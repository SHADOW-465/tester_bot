# Spec: Golden evaluation suite, reference cases, and Done Criteria verification (`qa-eval`, issue #12)
Date: 2026-12-26   Status: built (branch `bot`)

## My rough points
Taken from GitHub issue #12 (`[Order 11/12] Golden Evaluation Suite, Integration Tests & Juice Shop Verification`), `docs/design/plan_v3.md` Sections 5, 6.1, 8, and 9, `docs/design/spec_v2.md` Section 9 criterion 10, `crates/qa-agents`, and `crates/qa-server`.

## What and why
Completes Phase 3 integration verification (`Order 11/12`) before release packaging (`#13`):
1. `eval/` provides the Rigsplan-style golden evaluation suite (`eval/RUBRIC.md`, `eval/requests.yaml`, `eval/juice_shop_expected.yaml`, `eval/run_eval.py`) so model/prompt changes (including single shared models like Groq/Ollama `CyberCrew/notmythos-8b:latest` and split multi-provider configurations) are scored reproducibly against objective criteria.
2. `tests/cases/` provides all 13 hand-written reference YAML test cases from `plan_v3.md` Section 5 (`FT-*` and `ST-*`).
3. `crates/qa-server/tests/eval_done_criteria.rs` verifies every `plan_v3.md` Section 9 Done Criterion end-to-end across the full Rust workspace (`qa-core`, `qa-guard`, `qa-rules`, `qa-llm`, `qa-runner`, `qa-agents`, `qa-server`), including reference case execution, `rig_cassette` end-to-end replay, shared vs split model telemetry in `run.json`, read-mode enforcement, CRLF+BOM `doc_hash` parity, `CUSTOM ROLES`, payment-host `L3` escalation, and OWASP Juice Shop criterion 10 detection scoring.

## Acceptance criteria (numbered; tests are written from these)
### 1. Golden evaluation suite (`eval/`)
1.1 `eval/RUBRIC.md` documents exact scoring criteria and thresholds for Stage A (`RoleAck`), Stage B1 (`DocAck`), `FT-*`/`ST-*` case quality and safety, `evaluation_rules.md` self-eval pass rate (`self_eval_passed`), Stage B2 (`ReportAck` + `verify_report` / `report.html` fidelity), and OWASP Juice Shop detection (`found`, `missed`, `false_alarms`).
1.2 `eval/requests.yaml` defines benchmark scenarios covering `static`, `saas`, `shop` (undeclared payment host forcing `L3`), `api`, `admin`, `read`-mode enforcement, shared vs split LLMs, and `juice_shop`, alongside `eval/juice_shop_expected.yaml` (pre-run defect manifest per `spec_v2.md` criterion 10).
1.3 `eval/run_eval.py` runs cleanly with standard-library Python 3.11+ (`--mode offline`, `--mode ollama`, `--mode juice-shop`), validates all `eval/requests.yaml` scenarios and `tests/cases/*.yaml` files, executes targeted workspace checks, and outputs a structured pass/fail scorecard.

### 2. Hand-written reference cases (`tests/cases/`)
2.1 All 13 YAML files from `plan_v3.md` Section 5 (`FT-LOGIN-01`, `FT-LOGIN-02`, `FT-NOTE-01`, `FT-NOTE-02`, `FT-NAV-01`, `FT-A11Y-01`, `ST-CK-01`, `ST-HDR-01`, `ST-AUTH-01`, `ST-AUTH-02`, `ST-ENUM-01`, `ST-XSS-01`, `ST-API-01`) exist in `tests/cases/`, deserialize as valid `FunctionalCase` or `SecurityCase`, and pass `TestCase::validate()` with `${ENV}` placeholders only.
2.2 Reference cases execute cleanly through `qa-runner` (`run_cases`) + `qa-guard` against a local HTTP fixture site with zero unmasked secrets written to disk.

### 3. Plan v3 Section 9 Done Criteria & `rig_cassette` end-to-end integration (`crates/qa-server/tests/eval_done_criteria.rs`)
3.1 **Role pack & `custom_roles` parity:** Missing any of the 11 role files fails before LLM dispatch; overriding `soul.md` (`--roles-dir`) changes `role_pack_hashes` in `run.json` and stamps `CUSTOM ROLES` in `report.html`.
3.2 **Doc hash & gate enforcement:** `qa-doc.md` with CRLF + UTF-8 BOM produces the identical `doc_hash` as LF across `qa lint-doc` and `run_pipeline`; missing sections in `DocAck` or 1 unmapped requirement at `L3` reject the plan; tampered `Verdict` or fabricated `case_id` in `ReportOutput` fails `verify_report`; every finding in `run.json` cites a `rule_id` or requirement ID (`source`).
3.3 **Read-mode budget, tiers & payment escalation:** Missing CSP yields non-failing verdict at `L1` and failing verdict at `L3`; an undeclared third-party payment host (`js.stripe.com`) detected in crawl escalates `profile.tier` to `L3` in `run.json`; a security agent `POST` in `read` mode is rejected cleanly without touching the target site and recorded against attempt/budget accounting.
3.4 **Shared vs split LLMs & `rig_cassette` end-to-end replay:** Full `run_pipeline` runs with shared LLM (`shared_planner_model: true`) and 3 distinct provider models (`shared_planner_model: false`) record accurate `models` telemetry in `run.json`, capture an `EffectLog` cassette, and replay identically offline via `AgentBackend::from_replay`.

### 4. OWASP Juice Shop verification (`spec_v2.md` criterion 10)
4.1 An automated Juice Shop verification suite scores findings against the pre-written `eval/juice_shop_expected.yaml` checklist (`bugs_found`, `bugs_missed`, `false_alarms`), verifying detection across a deliberately vulnerable local Juice-Shop-parity fixture (offline CI-safe) and supporting live Docker Juice Shop (`http://localhost:3000`) when invoked manually or via `eval/run_eval.py --mode juice-shop`.

## Edge cases
- Running `eval/run_eval.py` in CI or on clean developer machines requires zero external `pip install` dependencies (Python standard library only).
- `tests/cases/*.yaml` reference cases use relative routes (`/login`, `/dashboard`, `/api/notes`) and `${TEST_USER_EMAIL}` / `${TEST_USER_PASS}` placeholders so they remain host-agnostic and secret-free.
- `run.json` and `report.html` generated by eval runs stay out of git (written to `qa-runs/` or system temp directory).

## Out of scope
- Windows ZIP bundling, `node.exe` packaging, and GitHub Release signing/attestation (`#13`).
- Modifying upstream `Mini-project` repository code (tested externally in scratch workspace only).

## Choices to confirm
- Keep `eval/run_eval.py` pure Python stdlib (zero third-party `PyYAML` dependency) so it runs cleanly out of the box in Windows CI and local environments.
- Include an automated local Juice-Shop-parity HTTP fixture in `qa-server` integration tests alongside an optional live Docker Juice Shop target in `eval/run_eval.py --mode juice-shop` because Windows CI runners do not run Linux Juice Shop Docker containers.
