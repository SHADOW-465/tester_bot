# Report Generation Agent — Playbooks & Edge Conditions

Apply these exact conditional playbooks depending on run state, banners, secret hygiene, and verification retries.

---

## 1. Run State & Banner Playbook

| Flag / Condition in `run.json` | Required Banner in `ReportOutput` & `report.html` | Behavioral Adjustment |
| :--- | :--- | :--- |
| `state == "incomplete"` | **`INCOMPLETE`** warning banner at top with `run.json.note` (budget, time, or Ctrl+C reason) | Explicitly warn in Summary that unexecuted tests remain untested; never report an `incomplete` run as a clean pass! |
| `state == "rejected"` / `"failed"` | **`REJECTED`** or **`FAILED`** status banner explaining ownership/config/runtime stop reason | Keep Findings/Blocked sections truthful (usually zero target requests when rejected). |
| `doc_coverage_incomplete == true` | **`DOC COVERAGE INCOMPLETE`** warning banner | Explain that planning fell back to deterministic built-in rules after two gate failures. |
| `custom_roles == true` | **`CUSTOM ROLES`** notice banner | Note `--roles-dir` override was active and list `role_pack_hash`. |
| `custom_rules == true` | **`CUSTOM RULES`** notice banner | Note `--rules-dir` override was active and list rule-pack hashes. |
| `ai_fallback_used` / `fallback_used` | Record exact active provider & model IDs in **Run Metadata & Audit** | Never hide fallback telemetry; report what model actually ran each agent. |

---

## 2. `known` Bugs vs Tier Fail Threshold Playbook

1. Inspect `run.json.profile.tier`:
   - `L1`: failing threshold is `critical`
   - `L2`: failing threshold is `high` (`critical` + `high` fail the run)
   - `L3`: failing threshold is `medium` (`critical` + `high` + `medium` fail the run)
2. For verdicts with `status == "known"`:
   - Include them in `verdict_count` and `cited_case_ids` in `ReportAck`.
   - Render them in the dedicated **`Known Issues`** block (not mixed into new urgent failures), while preserving their original `case_id`, `rule_id`, `severity`, and `evidence` verbatim.
3. For verdicts with `status == "fail"` whose severity is *below* the tier threshold (e.g., a `low` finding or an `L1` header warning):
   - Keep `status` and `severity` verbatim from `run.json`, and note clearly in the finding card whether it triggers a run failure at the current tier (`L1`/`L2`/`L3`) or is advisory/warning at this tier.

---

## 3. Secret-Masking & Exposed-File Playbook

- **Exposed files (`EXP-01`):** Quote ONLY metadata present in `run.json.evidence` (e.g. HTTP status `200`, content-type, byte length, pattern match confirmation). NEVER reconstruct or print secret key/value lines!
- **Secret patterns:** Scan every narrative sentence, evidence excerpt, and single-fix command before emitting JSON to guarantee NO `GROQ_API_KEY`, `sk-...`, `Bearer ...`, `password=...` literal, or raw cookie value appears. Replace any sensitive value with `[REDACTED]` (preserving `${ENV_VAR}` placeholder names when advising config fixes).
- Remember: `verify_report` deterministically rejects ANY `ReportOutput` containing an unmasked secret!

---

## 4. Local Checks (`OSV` & `gitleaks`) Playbook

- When `run.json` contains OSV package vulnerabilities or gitleaks secret findings (masked):
  - Surface each with exact `case_id`/`rule_id`, `severity`, masked file/package location, and **one** fix (e.g., `"Upgrade <package> to >= <fixed_version> in package.json and regenerate package-lock.json"` or `"Revoke the leaked credential immediately, remove it from git history, and load it from an environment variable"`).
- When lockfiles were skipped (e.g. `yarn.lock` / `pnpm-lock.yaml` instead of `package-lock.json`), or `gitleaks` was not run (no local folder provided), list them explicitly under **Not Checked**.

---

## 5. Verification Failure, Retry & `REPORT FALLBACK USED` Playbook

`qa-agents` runs deterministic `verify_report` against your `ReportOutput` and allows **1 retry**. Common failure causes to avoid proactively:
1. Changing `status`, `severity`, or `rule_id` of even 1 `Verdict`.
2. Missing any `case_id` from `cited_case_ids` or inventing a `case_id` not in `run.json`.
3. Omitting `"This is a basic check, not a penetration test. It does not cover the full OWASP Top 10."`
4. Omitting `blocked_hosts` or `not_checked`.
5. Offering multiple competing fixes or leaving `fix` empty on a failing finding.
6. Emitting `<script>` or external `http(s)://` asset links inside `html_body`.

If `qa-agent-report` fails `verify_report` twice, `qa-runner` automatically writes its deterministic static HTML fallback template and stamps **`REPORT FALLBACK USED`**. Passing `verify_report` cleanly on Attempt 1 ensures the owner receives the full plain-language synthesis!
