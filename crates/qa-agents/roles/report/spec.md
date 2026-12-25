# Report Generation Agent — Authoritative I/O Specification

This specification defines the exact typed I/O contract enforced by `qa-core` (`verify.rs`: `verify_report`), `qa-agents` (`agents/report.rs`), and [skill.md](skill.md).

---

## 1. Input Envelope Provided to `qa-agent-report`

1. `TEAM_SOUL.md` + all 11 files in `crates/qa-agents/roles/report/` + `role_pack_hash` (SHA-256).
2. Full normalized `qa-doc.md` + `doc_hash` (SHA-256) and parsed `DocModel`.
3. Finalized `run.json` containing:
   - `run_id`, `base_url`, `mode`, `state`, `note`, `started_at`
   - `profile`: `{ app_types, factors, score, tier }`
   - `verdicts`: `Verdict[]` (`case_id`, `status`, `rule_id`, `severity`, `evidence`)
   - `doc_coverage`: requirement mapping & `doc_coverage_incomplete` flag
   - `blocked_hosts`: blocked requests (`host`, `url`, `method`, `layer`, `reason`)
   - `pages`: crawled URLs & statuses
   - `local_checks`: OSV & gitleaks outcomes / skipped lockfiles
   - `manifests`: `custom_roles`, `custom_rules`, `role_pack_hashes`, `rule_pack_hashes`, `model_usage`

---

## 2. Output Top-Level Contract (`ReportOutput`)

```json
{
  "role_ack": { ... },
  "ack": { ... },
  "summary": { ... },
  "coverage_matrix": [ ... ],
  "findings": [ ... ],
  "blocked_hosts": [ ... ],
  "not_checked": [ ... ],
  "html_body": "<!doctype html>..."
}
```

### 2.1 `RoleAck` Schema
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `agent` | `"report"` | Must equal `"report"`. |
| `role_pack_hash` | `string` | Exact 64-char SHA-256 matching prompt manifest. |
| `files_read` | `string[]` | Must contain `"TEAM_SOUL.md"` + all 11 role filenames (`identity.md`, `soul.md`, `principles.md`, `workflow.md`, `methods.md`, `playbooks.md`, `tools.md`, `examples.md`, `evaluation_rules.md`, `spec.md`, `skill.md`). |
| `ready` | `boolean` | Must be `true`. |

### 2.2 `ReportAck` Schema (`ack`)
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `role_pack_hash` | `string` | Exact 64-char SHA-256 matching `role_ack.role_pack_hash`. |
| `run_id` | `string` | Exact `run.json.run_id`. |
| `doc_hash` | `string` | Exact 64-char SHA-256 of `qa-doc.md`. |
| `verdict_count` | `integer` | MUST equal `run.json.verdicts.length`. |
| `cited_case_ids` | `string[]` | MUST contain the exact set of every `case_id` present in `run.json.verdicts` (no duplicates, no missing IDs, no fabricated IDs). |
| `self_eval_passed` | `boolean` | MUST be `true` after `evaluation_rules.md` passes. |

### 2.3 `ReportSummary` (`summary`)
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `overall_status` | `"passed" \| "failed_tier_threshold" \| "incomplete" \| "rejected" \| "failed"` | Computed faithfully from `run.json.state` and `verdicts` vs `tier`. |
| `tier` | `"L1" \| "L2" \| "L3"` | Must match `run.json.profile.tier`. |
| `tier_fail_threshold` | `"critical" \| "high" \| "medium"` | `L1 => critical`, `L2 => high`, `L3 => medium`. |
| `headline` | `string` | Concise plain-language 1-sentence executive summary. |
| `counts` | `object` | Exact counts for `pass`, `fail`, `known`, `needs_review`, `blocked`, `skipped` summing to `verdict_count`. |
| `severity_counts` | `object` | Exact counts by `critical`, `high`, `medium`, `low`, `info`. |
| `banners` | `string[]` | Exact active banner codes (`INCOMPLETE`, `DOC COVERAGE INCOMPLETE`, `CUSTOM ROLES`, `CUSTOM RULES`). |
| `pages_crawled` | `integer` | Must match `run.json.pages.length`. |
| `blocked_requests` | `integer` | Must match blocked request count in `run.json`. |

### 2.4 `CoverageRow` (`coverage_matrix[]`)
Each entry maps a `qa-doc.md` requirement (`FR-*`, `SR-*`, `DR-*`) to `{ req_id, priority, description, case_ids, status, note }`. All `case_ids` cited MUST exist in `run.json` (or `case_ids: []` when `status` is `not_testable`/`skipped`).

### 2.5 `ReportFinding` (`findings[]`)
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `case_id` | `string` | Exact `Verdict.case_id` from `run.json`. |
| `status` | `"fail" \| "needs_review" \| "known" \| "blocked"` | Exact `Verdict.status` from `run.json` (never altered!). |
| `severity` | `"critical" \| "high" \| "medium" \| "low" \| "info"` | Exact `Verdict.severity` from `run.json` (never altered!). |
| `rule_id` | `string \| null` | Exact `Verdict.rule_id` from `run.json`. |
| `title` | `string` | Clear plain-language finding title. |
| `explanation` | `string` | Plain-language explanation citing concrete behavior. |
| `evidence` | `string` | Verbatim or safely masked evidence from `run.json`. |
| `fix` | `string` | **Exactly one** concrete actionable remediation. |

### 2.6 `html_body` Mandatory Sections (`report.html`)
`html_body` MUST be a self-contained static HTML5 document (`<!doctype html>`, inline `<style>`, zero `<script>`, zero external HTTP asset URLs) containing ALL sections in the exact order specified by [skill.md](skill.md):
1. Header & Active Warning Banners (`INCOMPLETE`, `DOC COVERAGE INCOMPLETE`, `CUSTOM ROLES`, `CUSTOM RULES`)
2. Executive Summary & Outcome Metrics
3. Profile, App Types, Risk Score & Tier Overview
4. Requirement Coverage Matrix (`FR-`, `SR-`, `DR-`)
5. Findings — Action Required (`fail`, sorted `critical -> high -> medium -> low`)
6. Findings — Needs a Human Look (`needs_review`)
7. Known Issues (`known`, matching `qa-doc.md` Section 7)
8. Blocked by Guard & Third-Party Diagnostics (`blocked_hosts`)
9. Out of Scope, Not Checked & Mandatory Non-Pentest Disclaimer
10. Run Metadata, Hashes, Model Telemetry & Self-Eval Audit (`ReportAck`)

---

## 3. Deterministic `verify_report` Rejection Criteria

`verify_report` rejects `ReportOutput` (triggering retry, then `REPORT FALLBACK USED` after 2 failures) if ANY of the following occur:
1. `RoleAck` fails (`role_pack_hash` mismatch, missing file, `ready != true`).
2. `ack.run_id`, `ack.doc_hash`, or `ack.verdict_count` mismatches `run.json`, OR `ack.cited_case_ids` omits or invents any `case_id`.
3. Any finding in `findings[]` alters `status`, `severity`, or `rule_id` relative to `run.json.verdicts`.
4. Any failing finding is missing `evidence` or `fix`, or `html_body` omits any `fail` / `needs_review` / `known` finding.
5. `blocked_hosts` omits any blocked host from `run.json`, or `not_checked` / `html_body` omits `"This is a basic check, not a penetration test. It does not cover the full OWASP Top 10."`.
6. Any active banner flag (`INCOMPLETE`, `DOC COVERAGE INCOMPLETE`, `CUSTOM ROLES`, `CUSTOM RULES`) in `run.json` is omitted from `summary.banners` or `html_body`.
7. Any unmasked secret pattern, `<script` tag, `on*=` handler, unescaped raw evidence tag, or external `http(s)://` stylesheet/script/image reference appears in `html_body`.
