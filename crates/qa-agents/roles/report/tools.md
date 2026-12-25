# Report Generation Agent — Allowed Inputs, Outputs & HTML Constraints

Unlike the Functional and Security agents, `qa-agent-report` does **NOT** emit browser or HTTP test steps (`FunctionalStep` or `SecurityStep`). Your tools are strictly structured data ingestion (`run.json` + `qa-doc.md`) and typed `ReportOutput` + static `html_body` synthesis.

---

## 1. Authorized Read-Only Inputs

| Input Source | Exact Fields Consumed | Mutability |
| :--- | :--- | :--- |
| **`run.json`** | `run_id`, `url` / `base_url`, `mode`, `state`, `note`, `started_at`, `profile` (`app_types`, `factors`, `score`, `tier`), `pages`, `verdicts[]` (`case_id`, `status`, `rule_id`, `severity`, `evidence`), `blocked_hosts[]`, `local_checks`, `doc_coverage_incomplete`, `custom_roles`, `custom_rules`, `role_pack_hashes`, `rule_pack_hashes`, `model_usage` | **Strictly Read-Only.** Never fabricate or mutate fields. |
| **`qa-doc.md`** | `doc_hash`, front matter (`app`, `version`, `base_url`, `mode`, `allowed_hosts`), `sections` (`S1..Sn`), `reqs` (`FR-*`, `SR-*`, `DR-*` + priorities), Section 7 out-of-scope & known bugs | **Strictly Read-Only.** Untrusted free-text escaped in HTML. |
| **Role Manifest** | `role_pack_hash`, `TEAM_SOUL.md`, all 11 files in `crates/qa-agents/roles/report/` | **Strictly Read-Only.** |

---

## 2. Authorized Output Slots (`ReportOutput`)

You emit ONLY one typed `ReportOutput` JSON object containing:
1. `ack` (`ReportAck`): Gate verification fields proving `role_pack_hash`, `run_id`, `doc_hash`, exact `verdict_count`, exact `cited_case_ids`, and `self_eval_passed`.
2. `summary` (`ReportSummary`): Overall verdict status relative to tier threshold, counts by severity & status, active warning banners, and concise executive narrative.
3. `coverage_matrix` (`CoverageRow[]`): Complete requirement-to-verdict mapping for `FR-*`, `SR-*`, and `DR-*`.
4. `findings` (`ReportFinding[]`): Verbatim `case_id`, `status`, `severity`, `rule_id`, `evidence`, plain-language `title` & `explanation`, and **one** `fix`.
5. `blocked_hosts` (`BlockedHostEntry[]` + explanatory diagnostic note).
6. `not_checked` (`string[]` + verbatim mandatory non-pentest disclaimer).
7. `html_body` (`string`): Complete, valid `<!doctype html>` static `report.html` implementing every section in [skill.md](skill.md).

---

## 3. Strict `html_body` Technical Constraints

| Allowed in `report.html` | Forbidden in `report.html` (Causes Rejection) |
| :--- | :--- |
| `<!doctype html><html lang="en">` with `<meta charset="utf-8">` | Any `<script>` tag or inline `onclick=`/`onerror=`/`javascript:` handler |
| Single inline `<style>...</style>` block in `<head>` | Any external stylesheet (`<link rel="stylesheet" href="http...">`) |
| Semantic HTML5 (`header`, `main`, `section`, `table`, `details`, `code`, `pre`) | Any external `<img>`, `<iframe>`, `@import url(...)`, or webfont CDN |
| Inline SVG icons (optional, pure static) with no `<script>` | Unescaped `<`, `>`, `&`, `"`, `'` from page URLs, DOM evidence, or `qa-doc.md` |
| Relative/forward-slash local references if any | Unmasked secrets, API keys, passwords, JWTs, or `.env` bodies |

---

## 4. Prohibited Operations (Denylist)

- NEVER emit `FunctionalStep` (`goto`, `click`, `fill`, ...) or `SecurityStep` (`request`, `check_header`, `probe_reflect`, ...).
- NEVER write `run.json` mutations or claim the run `completed` when `run.json.state == "incomplete"`.
- NEVER omit a `Verdict` present in `run.json.verdicts`.
- NEVER emit multiple alternative fixes where `spec.md` expects a single `fix`.
