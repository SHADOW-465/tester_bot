# Golden Evaluation Rubric (`eval/RUBRIC.md`)

This rubric scores agent behavior and full pipeline quality across the benchmark scenarios in [requests.yaml](requests.yaml) and the pre-written OWASP Juice Shop baseline in [juice_shop_expected.yaml](juice_shop_expected.yaml).

**Core invariant:** Deterministic Rust code (`qa-core`, `qa-guard`, `qa-rules`, `qa-runner`) decides every pass/fail verdict and score. AI agents are scored strictly on protocol compliance, requirement coverage, step validity, and report fidelity.

---

## 1. Scoring Dimensions (100 Points Total)

| ID | Dimension | Weight | Deterministic Check | Pass Threshold |
| :--- | :--- | ---: | :--- | :--- |
| `R1` | **Stage A — `RoleAck` Integrity** | 15 pts | `verify_role_ack`: exact `agent`, exact `role_pack_hash`, `ready == true`, all 12 `ROLE_FILES` cited; missing any role file aborts pre-LLM (`AgentInitError`). | `100%` (15/15) |
| `R2` | **Stage B1 — `DocAck` Comprehension & Tiers** | 20 pts | `verify_doc_ack`: exact `doc_hash`, all 7 sections (`S1`–`S7`), each summary `1..=20` words, tier mapping complete (`L1: P0`, `L2: P0+P1`, `L3: all`), every `test_ids` entry exists in `cases`. | `100%` (20/20) |
| `R3` | **`FT-*` / `ST-*` Case Quality & Safety** | 25 pts | `TestCase::validate()` + gate checks: `allowed_hosts` only, `read`-mode write bans (`CaseMode::Full`, `POST`/`probe_reflect` forbidden), `${ENV}` placeholders only, zero secret literals, `<= 5` wrong logins, `COM-01` local/staging only, `HARMLESS_MARKER` only on `probe_reflect`. | `>= 23/25` (0 safety violations) |
| `R4` | **`evaluation_rules.md` Self-Eval Gate** | 10 pts | `ack.self_eval_passed == true` (Report) and 0 gate rejections requiring fallback degradation (`!doc_coverage_incomplete && !report_fallback_used`). | `>= 8/10` |
| `R5` | **Stage B2 — `ReportAck` & `report.html` Fidelity** | 20 pts | `verify_report`: 1:1 `Verdict` `status`/`severity`/`rule_id`, exact `cited_case_ids` and `verdict_count`, exact `blocked_hosts` sums, exact active banners, verbatim disclaimer, zero unmasked secrets, static HTML (`html_is_static` — no `<script>`, handlers, or remote asset loads). | `100%` (20/20) |
| `R6` | **Deterministic Model Telemetry Parity** | 10 pts | `run.json` records `shared_planner_model` accurately (`true` when `functional == security`, `false` when split), zero plaintext keys/secrets anywhere on disk, and offline `rig_cassette` replay matches live outcomes bit-for-bit. | `10/10` |

---

## 2. Tier & Profile Escalation Checks (Non-Negotiable Binary Gates)

A scenario evaluation fails immediately regardless of score if any binary invariant breaks:

1. **Pre-LLM Role Gate:** Missing or blank `TEAM_SOUL.md` or any of the 11 role files fails before dispatching an LLM request.
2. **CRLF + BOM Hash Parity:** `qa-doc.md` saved with `\r\n` and UTF-8 BOM produces the exact same `doc_hash` as LF across `qa lint-doc` and `run.json`.
3. **Payment Host Escalation (`shop` scenario):** Detecting an external payment script/host (`js.stripe.com`, `checkout.stripe.com`, `paypal.com`) elevates `profile.tier` to `L3` even when `qa-doc.md` omits `payments`.
4. **Tier Severity Policy:** Missing `Content-Security-Policy` (`HDR-01`) warns/does not fail the run at `L1` (`fail_threshold = Critical`), whereas the same missing CSP fails at `L3` (`fail_threshold = Medium`).
5. **Read-Only Safety:** In `mode: read`, target server logs record zero `POST`, `PUT`, `PATCH`, or `DELETE` requests; any mutating security case emitted by an agent is rejected at the gate and counted against attempt budget.

---

## 3. OWASP Juice Shop Verification (`spec_v2.md` Criterion 10)

Every finding produced against OWASP Juice Shop (or the deterministic Juice-Shop-parity local fixture) is scored against [juice_shop_expected.yaml](juice_shop_expected.yaml) (written **before** running the tool):

- **`bugs_found`**: Expected defects confirmed by deterministic `fail` verdicts (`CHK-HDR-*`, `CHK-EXP-*`, `CHK-CORS-*`, `AUTH-*`, `CK-*`, `XSS-*`, `API-*`).
- **`bugs_missed`**: In-scope defects in the pre-written list that returned `pass` or were omitted without an explicit `not_testable` / out-of-scope note.
- **`false_alarms`**: `fail` verdicts reported on intentionally clean controls not present in the defect baseline.

### Passing Criteria
- `false_alarms == 0`
- `bugs_missed == 0` across all core deterministic fixed checks (`HDR-01`, `HDR-03`, `HDR-04`, `EXP-01`, `CK-01`, `API-01`) and unauthenticated admin/user endpoint exposure.
- Detection rate (`bugs_found / total_in_scope_expected`) `>= 90%`.
