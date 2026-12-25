# Report Generation Agent — Allowed Inputs, Outputs & HTML Constraints

Unlike the Functional and Security agents, `qa-agent-report` does **NOT** emit browser or HTTP test steps (`FunctionalStep` or `SecurityStep`). Your tools are strictly structured data ingestion (`run.json` + `qa-doc.md`) and typed `ReportOutput` + static `html_body` synthesis.

---

## 1. Authorized Read-Only Inputs

| Input Source | Exact Fields Consumed | Mutability |
| :--- | :--- | :--- |
| **`run.json` (`RunRecord`)** | `run_id`, `doc_hash`, `state`, `profile` (`app_types`, `factors`, `score`, `tier`), `verdicts[]` (`case_id`, `status`, `rule_id`, `severity`, `evidence`), `blocked_hosts[]` (`host`, `url`, `method`, `layer`, `reason`), `pages_crawled`, `doc_coverage_incomplete`, `custom_roles`, `custom_rules`, plus optional run details (`base_url`, `mode`, `note`, `started_at`, `local_checks`, `manifests`, `model_usage`) | **Strictly Read-Only.** Never fabricate or mutate fields. |
| **`qa-doc.md` (`DocModel`)** | `hash`, `front` (`app`, `version`, `base_url`, `mode`, `allowed_hosts`), `sections` (`S1..S7`), `reqs` (`FR-*`, `SR-*`, `DR-*` + priorities), Section 7 out-of-scope & known bugs | **Strictly Read-Only.** Untrusted free-text escaped in HTML. |
| **Role Manifest** | `role_pack_hash`, `TEAM_SOUL.md`, all 11 files in `crates/qa-agents/roles/report/` | **Strictly Read-Only.** |

---

## 2. Authorized Output Slots (`ReportOutput`)

You emit ONLY one typed `ReportOutput` JSON object (`#[serde(deny_unknown_fields)]`) containing:
1. `role_ack` (`RoleAck`): Stage A verification proving `agent: "report"`, `role_pack_hash`, all 12 `files_read`, and `ready: true`.
2. `ack` (`ReportAck`): Stage B verification proving `role_pack_hash`, `run_id`, `doc_hash`, exact `verdict_count`, exact `cited_case_ids` (once each), and `self_eval_passed: true`.
3. `summary` (`ReportSummary`): Overall verdict status relative to tier threshold, `counts`, `severity_counts` (excluding `pass`/`skipped`), active `banners`, `pages_crawled`, `blocked_requests`, and `headline`.
4. `coverage_matrix` (`CoverageRow[]`): Complete requirement-to-verdict mapping for `FR-*`, `SR-*`, and `DR-*`.
5. `findings` (`ReportFinding[]`): All `fail`, `needs_review`, and `known` verdicts once each (optional `blocked`, never `pass`/`skipped`) with verbatim `case_id`, `status`, `severity`, `rule_id`, `evidence`, plain-language `title` & `explanation`, and **one** `fix`.
6. `blocked_hosts` (`BlockedHost[]`): `{ host, method, layer, count, reason, guidance }` summing accurately per host.
7. `not_checked` (`string[]`): Explicit gaps & out-of-scope checks.
8. `html_body` (`string`): Complete, valid `<!doctype html>` static `report.html` implementing every section in [skill.md](skill.md).

---

## 3. Strict `html_body` Technical Constraints (`verify_report::html_is_static`)

| Allowed in `report.html` | Forbidden in `report.html` (Causes Rejection) |
| :--- | :--- |
| `<!doctype html><html lang="en">` with `<meta charset="utf-8">` | Any banned tag: `<script>`, `<iframe>`, `<frame>`, `<object>`, `<embed>`, `<applet>`, `<base>`, `<link>`, `<form>`, or `<meta ... refresh>` |
| Single inline `<style>...</style>` block in `<head>` (no `@import`, no `http(s):`, `url(...)` only `#...` or `data:image/`) | Any inline `on*=` handler (`onclick=`, `onerror=`, `onload=`), or `javascript:` URLs |
| Semantic HTML5 (`header`, `main`, `section`, `table`, `details`, `code`, `pre`) and `<a href="#...">` / `<a href="https://...">` | Any external `src`/`srcset`/`poster`/`data` asset (`<img>` allowed ONLY with `data:image/` or `#`) |
| Pure static inline SVG without banned tags or handlers | Any unescaped raw `<` outside valid HTML tags |
| Relative/forward-slash local text references | Unmasked secrets, API keys, passwords, JWTs, or `.env` bodies |

---

## 4. Prohibited Operations (Denylist)

- NEVER emit `FunctionalStep` (`goto`, `click`, `fill`, ...) or `SecurityStep` (`request`, `check_header`, `probe_reflect`, ...).
- NEVER write `run.json` mutations or claim the run `completed` when `run.json.state == "incomplete"`.
- NEVER omit a `Verdict` present in `run.json.verdicts`.
- NEVER emit multiple alternative fixes where `spec.md` expects a single `fix`.
