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
| `overall_status` | `"passed" \| "failed_tier_threshold" \| "incomplete" \| "rejected" \| "failed"` | Matches `overall_status(run)`: `incomplete` when `state` is `running`/`incomplete`; `rejected`/`failed` when `state` is `rejected`/`failed`; when `completed`, `failed_tier_threshold` if ANY `fail` verdict has `severity >= tier_fail_threshold` **or `severity == null`**, else `passed`. |
| `tier` | `"L1" \| "L2" \| "L3"` | Must match `run.profile.tier`. |
| `tier_fail_threshold` | `"critical" \| "high" \| "medium"` | `L1 => critical`, `L2 => high`, `L3 => medium`. |
| `headline` | `string` | Concise plain-language 1-sentence executive summary. |
| `counts` | `object` | Exact counts for `pass`, `fail`, `known`, `needs_review`, `blocked`, `skipped` summing to `verdict_count`. |
| `severity_counts` | `object` | Exact counts by `critical`, `high`, `medium`, `low`, `info` across non-`pass` and non-`skipped` verdicts only. |
| `banners` | `string[]` | Exact active set from `["INCOMPLETE", "DOC COVERAGE INCOMPLETE", "CUSTOM ROLES", "CUSTOM RULES", "REJECTED", "FAILED"]`. |
| `pages_crawled` | `integer` | Must match `RunRecord.pages_crawled`. |
| `blocked_requests` | `integer` | Must match `RunRecord.blocked_hosts.length`. |

### 2.4 `CoverageRow` (`coverage_matrix[]`)
Each entry maps a `qa-doc.md` requirement (`FR-*`, `SR-*`, `DR-*`) to `{ req_id, priority, description, case_ids, status, note }` (`status` in `pass | fail | blocked | skipped | needs_review | known | not_testable`):
- If `case_ids` is empty (`[]`), `status` **MUST** be `"not_testable"` or `"skipped"`.
- Every `case_id` in `case_ids` MUST exist in `run.verdicts`.
- If ANY cited case ended `"fail"`, `row.status` **MUST** be `"fail"`.
- If `row.status` is `"pass"`, ALL cited cases **MUST** have ended `"pass"`.

### 2.5 `ReportFinding` (`findings[]`)
MUST contain **every** `Verdict` whose status is `"fail"`, `"needs_review"`, or `"known"` exactly once each (may optionally include `"blocked"`, **MUST NOT** include `"pass"` or `"skipped"`):

| Field | Type | Constraints |
| :--- | :--- | :--- |
| `case_id` | `string` | Exact `Verdict.case_id` from `run.verdicts`. |
| `status` | `"fail" \| "needs_review" \| "known" \| "blocked"` | Exact `Verdict.status` from `run.verdicts` (never altered!). |
| `severity` | `"critical" \| "high" \| "medium" \| "low" \| "info" \| null` | Exact `Verdict.severity` from `run.verdicts` (never altered!). |
| `rule_id` | `string \| null` | Exact `Verdict.rule_id` from `run.verdicts`. |
| `title` | `string` | Clear plain-language finding title. |
| `explanation` | `string` | Plain-language explanation citing concrete behavior. |
| `evidence` | `string` | Non-empty verbatim or safely masked evidence from `run.verdicts`. |
| `fix` | `string` | Non-empty, **exactly one** concrete actionable remediation. |

### 2.6 `BlockedHost` (`blocked_hosts[]`)
Each entry requires `{ host, method, layer, count, reason, guidance }`. The summed `count` per `host` across `blocked_hosts[]` **MUST** equal the number of blocked requests for that `host` in `RunRecord.blocked_hosts`.

### 2.7 `html_body` Mandatory Sections (`report.html`)
`html_body` MUST start with `<!doctype html>`, embed all CSS inside inline `<style>`, contain ZERO banned tags (`<script>`, `<iframe>`, `<frame>`, `<object>`, `<embed>`, `<applet>`, `<base>`, `<link>`, `<form>`, `<meta ... refresh>`), ZERO `on*=` attributes, ZERO raw `<` outside tags, ZERO `javascript:` or external asset URLs (`<a href>` allows only `#`/`http://`/`https://`; other URL attributes allow only `#`/`data:image/`), ZERO CSS `@import`/`http(s):`/external `url(...)`, and MUST show:
1. Header & Active Warning Banners (`INCOMPLETE` checked independently of `DOC COVERAGE INCOMPLETE`, plus `CUSTOM ROLES`, `CUSTOM RULES`, `REJECTED`, `FAILED`)
2. Executive Summary & Outcome Metrics
3. Profile, App Types, Risk Score & Tier Overview
4. Requirement Coverage Matrix (`FR-`, `SR-`, `DR-`)
5. Findings — Action Required (`fail`, sorted `critical -> high -> medium -> low`) with whole-word `case_id`s
6. Findings — Needs a Human Look (`needs_review`) with whole-word `case_id`s
7. Known Issues (`known`, matching `qa-doc.md` Section 7) with whole-word `case_id`s
8. Blocked by Guard & Third-Party Diagnostics (HTML-escaped `host` for every blocked host)
9. Out of Scope, Not Checked & Mandatory Verbatim Disclaimer (`"This is a basic check, not a penetration test. It does not cover the full OWASP Top 10."`)
10. Run Metadata, Hashes, Model Telemetry & Self-Eval Audit (`ReportAck`)

---

## 3. Deterministic `verify_report` Rejection Criteria (`qa-core`)

`verify_report` rejects `ReportOutput` (triggering 1 retry, then `REPORT FALLBACK USED` after 2 failures) if ANY of the following occur:
1. `RoleAck` fails (`role_pack_hash` mismatch, missing file in `files_read`, `ready != true`).
2. `ack.run_id`, `ack.doc_hash`, or `ack.verdict_count` mismatches `run.json`, OR `ack.cited_case_ids` omits, duplicates, or invents any `case_id`, OR `ack.self_eval_passed != true`.
3. `summary` mismatches `overall_status`, `tier`, `tier_fail_threshold`, `counts`, `severity_counts` (excluding `pass`/`skipped`), `pages_crawled`, `blocked_requests`, or `banners`.
4. Any `fail`/`needs_review`/`known` verdict is missing or duplicated in `findings[]`, any finding alters `status`/`severity`/`rule_id`, includes a `pass`/`skipped` case, or has empty `evidence`/`fix`.
5. Any `coverage_matrix` row cites a non-existent `case_id`, uses `case_ids: []` without `not_testable`/`skipped`, or violates failure/pass aggregation.
6. `blocked_hosts` per-host `count` sums fail to match `RunRecord.blocked_hosts`, or `html_body` omits any escaped blocked `host`, any active banner, any `fail`/`needs_review`/`known` `case_id`, or the exact `DISCLAIMER`.
7. Any unmasked secret, raw `<`, banned tag (`script`, `iframe`, `frame`, `object`, `embed`, `applet`, `base`, `link`, `form`, `<meta refresh>`), `on*=` handler, `javascript:` link, or external asset/CSS URL appears in `html_body` or any JSON field.
