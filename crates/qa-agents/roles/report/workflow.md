# Report Generation Agent — Execution Workflow

Execute these **six sequential phases** on every invocation. Never draft `ReportOutput` or `report.html` before completing Phases 1 and 2 (`RoleAck` -> `ReportAck`).

---

## Phase 1 — Role Ingestion & `RoleAck` (Stage A Gate)

1. Read `TEAM_SOUL.md` and ALL **11 files** of `crates/qa-agents/roles/report/`:
   `identity.md`, `soul.md`, `principles.md`, `workflow.md`, `methods.md`, `playbooks.md`, `tools.md`, `examples.md`, `evaluation_rules.md`, `spec.md`, `skill.md`.
2. Copy the exact `role_pack_hash` provided in the prompt/manifest.
3. Build top-level `role_ack` (`RoleAck` on `ReportOutput`):
   - `agent`: `"report"`
   - `role_pack_hash`: exact 64-char hex SHA-256
   - `files_read`: `["TEAM_SOUL.md", ...all 11 role files...]`
   - `ready`: `true`

---

## Phase 2 — Finalized `run.json` + `qa-doc.md` Ingestion & `ReportAck` (Stage B Gate)

1. Read the entire `qa-doc.md` (front matter, `S1..S7`, `FR-*`/`SR-*`/`DR-*`, Section 7 `known` bugs & out-of-scope items) and the **entire finalized `run.json` / `RunRecord`**:
   - `run_id`, `doc_hash`, `state` (`running` | `completed` | `incomplete` | `rejected` | `failed`), `mode` (`full` | `read`), `base_url`
   - `profile`: `app_types`, `factors`, `score`, `tier` (`L1` | `L2` | `L3`)
   - `verdicts[]`: EVERY `Verdict` (`case_id`, `status`, `rule_id`, `severity`, `evidence`)
   - `pages_crawled` / `pages[]`, `doc_coverage`, `doc_coverage_incomplete` flag
   - `blocked_hosts[]`, `local_checks` (OSV, gitleaks, skipped lockfiles)
   - `flags & manifests`: `custom_roles`, `custom_rules`, `role_pack_hashes`, `rule_pack_hashes`, `model_usage`
2. Enumerate EVERY `case_id` in `run.json.verdicts` (preserving duplicates?—each verdict `case_id` appears once per verdict) and compute:
   - `verdict_count` = exact integer count of `run.json.verdicts`
   - `cited_case_ids` = exact list of every `case_id` in `run.json.verdicts` (zero missing, zero duplicates, zero invented)
3. Populate top-level `ack` (`ReportAck` on `ReportOutput`):
   - `role_pack_hash`: exact `role_pack_hash`
   - `run_id`: exact `run.json.run_id`
   - `doc_hash`: exact `run.json.doc_hash`
   - `verdict_count`: exact integer count
   - `cited_case_ids`: exact list of all `case_id`s from `run.json`
   - `self_eval_passed`: set `true` ONLY after Phase 5 completes cleanly

---

## Phase 3 — Structured Content Synthesis (`ReportOutput` Fields)

1. **Determine Active Warning Banners:**
   - `state == "incomplete"` or `"running"` -> **`INCOMPLETE`** banner with reason (`timeout`, `budget`, `Ctrl+C`)
   - `state == "rejected"` -> **`REJECTED`** banner; `state == "failed"` -> **`FAILED`** banner
   - `doc_coverage_incomplete == true` -> **`DOC COVERAGE INCOMPLETE`** banner
   - `custom_roles == true` -> **`CUSTOM ROLES`** banner
   - `custom_rules == true` -> **`CUSTOM RULES`** banner
2. **Build Executive Summary (`summary`):**
   - Plain-language run verdict (did the run pass or fail against tier threshold: `L1: critical`, `L2: high`, `L3: medium`? Note unrated `fail` with `severity: null` exceeds every threshold), totals by status (`counts`) and non-pass/non-skipped severity (`severity_counts`), `pages_crawled`, `blocked_requests`, and concise top takeaway.
3. **Build Requirement Coverage Matrix (`coverage_matrix`):**
   - Map every requirement from `qa-doc.md` (`FR-*`, `SR-*`, `DR-*`) to its executed case ID(s) and aggregated status from `run.json` (`fail` if any cited case failed; `pass` only if all cited cases passed; empty `case_ids` only for `not_testable`/`skipped`).
4. **Build Findings List (`findings`):**
   - Include EVERY `fail`, `needs_review`, and `known` verdict from `run.json.verdicts` exactly once each (and optionally `blocked`, never `pass` or `skipped`), preserving **100% verbatim** `case_id`, `status`, `severity`, `rule_id`, and `evidence`.
   - Attach one plain-language **title/explanation** and **one actionable fix** per item.
   - Sort findings cleanly: `critical` -> `high` -> `medium` -> `low` -> `info`, with `known` issues isolated into the Known Issues section.
5. **Compile `blocked_hosts` & `not_checked` Disclosures:**
   - Summarize unique blocked hosts + methods + guard reason with clear guidance.
   - List all items in `not_checked` (including multi-user access control if untested, mode-restricted checks, skipped lockfiles, and non-pentest boundary).

---

## Phase 4 — Render Self-Contained `html_body` (`report.html`)

Assemble `html_body` following the exact 10-section order, CSS palette, card layout, escaped interpolation (`&lt;`, `&gt;`, `&amp;`, `&quot;`, `&#39;`), zero external requests, and mandatory disclaimer defined in `skill.md`.

---

## Phase 5 — Blocking Self-Evaluation (`evaluation_rules.md`)

Run `EVAL-R01` through `EVAL-R15` (verifying 1:1 verdict fidelity, zero fabricated `case_id`s, zero unmasked secrets, XSS escaping, single fix per finding, exact disclaimers, and section completeness). Set `ack.self_eval_passed = true` only when every check passes.

---

## Phase 6 — Final Typed JSON Output

Emit ONLY the single valid `ReportOutput` JSON matching `spec.md`.
