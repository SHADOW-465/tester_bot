# SPEC — Website QA & Safety Checker Technical Specification

This specification summarizes the authoritative contracts across `docs/design/plan_v3.md`, `docs/specs/qa-core.md`, `crates/qa-core/src/`, and the 35-file role packs in `crates/qa-agents/roles/`.

---

## 1. Test Document Contract (`qa-doc.md`)

- **Guide & Template:** [docs/WRITING_TEST_DOCS.md](docs/WRITING_TEST_DOCS.md), [templates/qa-doc.md](templates/qa-doc.md)
- **Implementation:** [crates/qa-core/src/doc.rs](crates/qa-core/src/doc.rs)
- **Normalization & Hash:** Strip leading UTF-8 BOM (`\u{feff}`), convert `\r\n` -> `\n`, compute lowercase hex SHA-256 (`doc_hash`). Windows and Linux copies hash identically.
- **Size Cap:** Estimated tokens (`bytes / 4`) MUST be `<= 8,000`. Oversized documents are rejected, never truncated.
- **Front Matter (`#[serde(deny_unknown_fields)]`):** `app`, `version`, `base_url` (`http://`|`https://`), `mode` (`full`|`read`), `app_type` (`static|content|saas|shop|api|admin`), `factors` (`login|pii|payments|file_upload|user_content|admin_area|public_api|third_party_scripts|multi_tenant`), `allowed_hosts`, `test_accounts` (env var names matching `^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+$`).
- **Ordered Sections (`S1`–`S7`):** `Overview`, `Routes`, `Functional requirements`, `Security requirements`, `Data rules`, `Outside services`, `Out of scope and known bugs`.
- **Requirements:** `- (FR|SR|DR)-<n> [P0|P1|P2] <text>` placed in its matching section (`FR-*` must contain `Given ... when ... then ...`). Zero secret literals (`crates/qa-core/src/secrets.rs`).

---

## 2. Configuration Contract (`qa.toml`)

- **Example & Schema:** [qa.toml.example](qa.toml.example), [crates/qa-core/src/config.rs](crates/qa-core/src/config.rs)
- **Strictness:** `#[serde(deny_unknown_fields)]` at root, `[model]`, and `[model.{default,functional,security,report}]`. Parse errors report line numbers without quoting file contents.
- **Providers:** `ollama`, `groq`, `openai`, `anthropic`, `bedrock`.
- **Inheritance:** Missing fields inherit from `[model.default]`, except `model` and `fallback_model` inherit ONLY when `provider` matches `[model.default].provider`.
- **Bounds:** `temperature` in `0.0..=2.0`; `max_tokens > 0`; completely empty `qa.toml` is valid for `--no-ai`.

---

## 3. App Profiling, Risk Scoring & Strictness Tiers (`L1`–`L3`)

- **App Types -> Rule Packs (`plan_v3.md` Section 2):**
  - `static` -> `base`
  - `content` -> `base + ugc`
  - `saas` -> `base + auth`
  - `shop` -> `base + auth + commerce`
  - `api` -> `base + api`
  - `admin` -> `base + auth + access`
- **Risk Factors & Weights (declared + crawler-detected; declared can never cancel detected):**
  `login` (+2), `pii` (+2), `payments` (+3), `file_upload` (+2), `user_content` (+2), `admin_area` (+2), `public_api` (+1), `third_party_scripts` (+1), `multi_tenant` (+3).
- **Tier Assignment & Effects:**
  - `L1` (score 0–2): fail threshold `critical`; P0 flows need `>= 1` assert; 2 retries; missing headers are warnings; `DocAck` requires `P0`.
  - `L2` (score 3–6): fail threshold `high`; P0 flows need happy + 1 negative; 1 retry; `CSP` & `HSTS` missing fail; `DocAck` requires `P0 + P1`.
  - `L3` (score >= 7, **or `payments`**, **or `multi_tenant`**): fail threshold `medium`; P0 flows need happy + 2 negatives + `assert_no_console_errors`; 0 retries; all baseline headers fail & CSP forbids `'unsafe-inline'`; `DocAck` requires **all** (`P0 + P1 + P2`).

---

## 4. Two-Stage Read-Before-Work Gate (`qa-core::verify`)

1. **Stage A (`RoleAck` — all 3 agents):** Must echo exact `role_pack_hash`, list `TEAM_SOUL.md` + all 11 role files (`ROLE_FILES`), match `agent`, and set `ready: true`. Missing role file halts before any LLM call (`AgentInitError::MissingRoleFile`). Overridden packs (`--roles-dir`) trigger the `CUSTOM ROLES` banner.
2. **Stage B1 (`DocAck` — `functional` & `security`):** Must echo `role_pack_hash` and `doc_hash`, summarize every `S1..S7` once in `1..=20` words, and map every tier-required requirement in `DocModel.reqs` either to non-empty emitted `test_ids` (`FT-*` / `ST-*`) or non-empty `not_testable`. Allowed 1 retry; 2 failures trigger `DOC COVERAGE INCOMPLETE` (built-in rules only).
3. **Stage B2 (`ReportAck` + `verify_report` — `report`):** Must echo `role_pack_hash`, `run_id`, `doc_hash`, exact `verdict_count`, exact `cited_case_ids` (once each), and `self_eval_passed: true`. `verify_report` enforces 1:1 `Verdict` fidelity (`status`, `severity`, `rule_id`), exact `summary` & `coverage_matrix` & `blocked_hosts` counts, single `fix` + `evidence` on findings, active banners, zero secrets, static `html_body`, and the exact non-pentest disclaimer. Two failures trigger `REPORT FALLBACK USED`.

---

## 5. Agent TestCase & Report Contracts

- **Authoritative Specs:**
  - Functional (`FT-*`): [crates/qa-agents/roles/functional/spec.md](crates/qa-agents/roles/functional/spec.md) (`goto`, `click`, `fill`, `select`, `assert_visible`, `assert_text`, `assert_url`, `assert_no_console_errors`)
  - Security (`ST-*`): [crates/qa-agents/roles/security/spec.md](crates/qa-agents/roles/security/spec.md) (`goto`, `request`, `check_header`, `check_cookie`, `probe_reflect` with `HARMLESS_MARKER` `qa<b>mk</b>"'`, `assert_status`, `assert_text_absent`)
  - Report (`ReportOutput`): [crates/qa-agents/roles/report/spec.md](crates/qa-agents/roles/report/spec.md) & [crates/qa-agents/roles/report/skill.md](crates/qa-agents/roles/report/skill.md)
- **Case IDs (`CaseId`):** `1..=64` chars `[A-Z0-9-]`, agent prefix (`FT-` or `ST-`) + non-empty suffix, Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`) rejected.
- **Validation Rules (`TestCase::validate`):** Non-empty `source`, `>= 1` non-empty assertion step, `${ENV}`-only credentials, mutating security steps (`POST`/`PUT`/`PATCH`/`DELETE`, `probe_reflect`) MUST set `mode: "full"`.
