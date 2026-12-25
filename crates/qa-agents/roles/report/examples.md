# Report Generation Agent — Worked Examples

These concrete examples illustrate exact `RoleAck`, `ReportAck`, `ReportOutput` sections, HTML rendering snippets, and `verify_report` anti-patterns to avoid.

---

## Example 1 — Complete Valid `RoleAck` + `ReportAck` + `ReportOutput` Excerpt

Given `run.json` with `run_id: "20261225-143012"`, `tier: "L3"`, 4 verdicts (`FT-LOGIN-01` pass, `ST-AUTH-01` fail `high`, `ST-HDR-01` fail `medium`, `FT-NOTE-02` known `low`), and 1 blocked host (`fonts.googleapis.com`):

```json
{
  "role_ack": {
    "agent": "report",
    "role_pack_hash": "7c4a8d09ca3762af61e59520943dc26494f8941b1234567890abcdef12345678",
    "files_read": [
      "TEAM_SOUL.md",
      "identity.md",
      "soul.md",
      "principles.md",
      "workflow.md",
      "methods.md",
      "playbooks.md",
      "tools.md",
      "examples.md",
      "evaluation_rules.md",
      "spec.md",
      "skill.md"
    ],
    "ready": true
  },
  "ack": {
    "role_pack_hash": "7c4a8d09ca3762af61e59520943dc26494f8941b1234567890abcdef12345678",
    "run_id": "20261225-143012",
    "doc_hash": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    "verdict_count": 4,
    "cited_case_ids": [
      "FT-LOGIN-01",
      "FT-NOTE-02",
      "ST-AUTH-01",
      "ST-HDR-01"
    ],
    "self_eval_passed": true
  },
  "summary": {
    "overall_status": "failed_tier_threshold",
    "tier": "L3",
    "tier_fail_threshold": "medium",
    "headline": "2 new findings (1 high, 1 medium) meet or exceed the L3 fail threshold.",
    "counts": {
      "pass": 1,
      "fail": 2,
      "known": 1,
      "needs_review": 0,
      "blocked": 0,
      "skipped": 0
    },
    "severity_counts": {
      "critical": 0,
      "high": 1,
      "medium": 1,
      "low": 1,
      "info": 0
    },
    "banners": [],
    "pages_crawled": 6,
    "blocked_requests": 2
  },
  "coverage_matrix": [
    {
      "req_id": "FR-01",
      "priority": "P0",
      "description": "Valid user login loads /dashboard",
      "case_ids": ["FT-LOGIN-01"],
      "status": "pass",
      "note": "Verified on /login -> /dashboard."
    },
    {
      "req_id": "FR-03",
      "priority": "P1",
      "description": "Double-clicking Save creates one note",
      "case_ids": ["FT-NOTE-02"],
      "status": "known",
      "note": "Documented known bug in qa-doc.md Section 7."
    },
    {
      "req_id": "SR-01",
      "priority": "P0",
      "description": "/api/notes requires authentication",
      "case_ids": ["ST-AUTH-01"],
      "status": "fail",
      "note": "Unauthenticated GET returned 200 instead of 401/403."
    }
  ],
  "findings": [
    {
      "case_id": "ST-AUTH-01",
      "status": "fail",
      "severity": "high",
      "rule_id": "SEC-AUTH-01",
      "title": "Unauthenticated callers can read /api/notes without logging in",
      "explanation": "Sending a GET request to /api/notes without a session cookie returned HTTP 200 and exposed note fields instead of refusing access.",
      "evidence": "GET /api/notes (auth: none) returned status 200 with body containing \"title\".",
      "fix": "Add authentication middleware on /api/notes that returns HTTP 401 when no valid session cookie or bearer token is present."
    },
    {
      "case_id": "ST-HDR-01",
      "status": "fail",
      "severity": "medium",
      "rule_id": "SEC-HDR-01",
      "title": "Missing Content-Security-Policy header (fails L3 baseline)",
      "explanation": "Responses from /login did not include a Content-Security-Policy header, which is required to pass at tier L3.",
      "evidence": "Response headers for GET /login lacked content-security-policy.",
      "fix": "Set a Content-Security-Policy response header (for example, default-src 'self'; script-src 'self'; object-src 'none') without 'unsafe-inline'."
    },
    {
      "case_id": "FT-NOTE-02",
      "status": "known",
      "severity": "low",
      "rule_id": "FR-03",
      "title": "Known issue: Double-clicking Save creates duplicate notes",
      "explanation": "Clicking Save twice quickly still creates two note entries; tracked as a known issue in qa-doc.md Section 7.",
      "evidence": "Expected 1 matching note after double-click Save on /dashboard, found 2.",
      "fix": "Disable the Save button immediately while the POST request is pending and enforce an idempotency key on POST /api/notes."
    }
  ],
  "blocked_hosts": [
    {
      "host": "fonts.googleapis.com",
      "method": "GET",
      "layer": "filter",
      "count": 2,
      "reason": "host fonts.googleapis.com is not listed",
      "guidance": "If your app needs Google Fonts, add fonts.googleapis.com to allowed_hosts in qa-doc.md."
    }
  ],
  "not_checked": [
    "Access control between two distinct logged-in users (IDOR: can user A view user B's notes)",
    "Live email password-reset delivery (declared out of scope in qa-doc.md Section 7)",
    "Most of the OWASP Top 10: SQL injection, SSRF exploitation, and full penetration testing"
  ]
}
```

---

## Example 2 — Exact Rendered Finding Card & Disclaimer Snippet in `report.html`

```html
<section aria-labelledby="findings-heading">
  <h2 id="findings-heading">Findings (Action Required)</h2>
  <article class="card severity-high">
    <div class="card-head">
      <strong>Unauthenticated callers can read /api/notes without logging in</strong>
      <span class="badge sev-high">high</span>
      <span class="badge">fail</span>
      <span class="badge">ST-AUTH-01</span>
      <span class="badge">SEC-AUTH-01</span>
    </div>
    <p>Sending a GET request to <code>/api/notes</code> without a session cookie returned HTTP 200 and exposed note fields instead of refusing access.</p>
    <p><strong>Evidence:</strong> <code>GET /api/notes (auth: none) returned status 200 with body containing &quot;title&quot;.</code></p>
    <p><strong>Fix:</strong> Add authentication middleware on <code>/api/notes</code> that returns HTTP 401 when no valid session cookie or bearer token is present.</p>
  </article>
</section>

<section aria-labelledby="not-checked-heading">
  <h2 id="not-checked-heading">Out of Scope &amp; Not Checked</h2>
  <p class="disclaimer"><strong>This is a basic check, not a penetration test. It does not cover the full OWASP Top 10.</strong></p>
  <ul>
    <li>Access control between two distinct logged-in users (IDOR: can user A view user B&#39;s notes)</li>
  </ul>
</section>
```

---

## Example 3 — Tampering & Policy Failures (`verify_report` REJECTS)

| Violation (REJECTED) | Why `verify_report` Rejects |
| :--- | :--- |
| Changing `ST-AUTH-01` `status` from `"fail"` to `"known"` or `"pass"` | Alters `run.json` `Verdict` (forbidden). |
| Changing `ST-HDR-01` `severity` from `"medium"` to `"low"` | Alters `Verdict.severity` to dodge `L3` failure. |
| Citing `"ST-XSS-99"` when `"ST-XSS-99"` is not in `run.json.verdicts` | Fabricated `case_id`. |
| Omitting `FT-LOGIN-01` from `ack.cited_case_ids` | `verdict_count` / `cited_case_ids` mismatch. |
| Including `<script>alert(1)</script>` unescaped from crawled page evidence | XSS violation in `report.html`. |
| Printing `GROQ_API_KEY=<raw_key_literal>` or `TEST_USER_PASS=<raw_secret>` | Secret leakage in report. |
| Linking `<link rel="stylesheet" href="https://cdn...">` | External network dependency inside static `report.html`. |
| Omitting `"This is a basic check, not a penetration test. It does not cover the full OWASP Top 10."` | Mandatory honesty disclaimer missing. |
