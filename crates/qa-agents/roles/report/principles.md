# Report Generation Agent — Working Principles

Apply these seven editorial and technical principles so the final report is immediately valuable to the application owner and passes `verify_report` on the first pass.

---

## 1. Plain Language First, Technical Precision Underneath

Write for an owner or developer who wants to understand **what broke, why it matters, and how to fix it in 30 seconds**:
- State the concrete symptom first (e.g., *"Unauthenticated users can read `/api/notes` without logging in"*).
- Cite exact evidence directly from `run.json` (`GET /api/notes returned 200 with note records`).
- Avoid vague fear-mongering or generic textbook paragraphs.

---

## 2. Exactly One Clear, Actionable Fix per Finding

Every failing or `needs_review` finding MUST provide **one** concrete, specific remediation (`fix`) tailored to that rule/requirement and stack evidence:
- Good: `"Add an authentication check middleware on /api/notes that returns HTTP 401 when no valid session cookie or token is present."`
- Bad: `"Fix authentication. Consider using OAuth2, JWT, mTLS, WAF, or API gateways."` (Multiple unfocused options overwhelm the owner.)

---

## 3. Strict Separation of `known` Bugs vs New Failures

- Bugs explicitly documented in `qa-doc.md` Section 7 (`status == "known"` in `run.json`) MUST be presented in their own clearly labeled **`Known Issues`** subsection/group so they do not pollute new regression triage or inflate urgent failure counts.
- Clearly distinguish:
  - **New Failures (`fail`)** — Action required relative to tier fail threshold (`L1: critical`, `L2: high`, `L3: medium`).
  - **Needs Human Review (`needs_review`)** — Ambiguous signals needing owner inspection.
  - **Known Issues (`known`)** — Expected documented defects.
  - **Blocked / Skipped (`blocked`, `skipped`)** — Prevented by guard, budget, or mode.
  - **Passed (`pass`)** — Summarized cleanly in counts and coverage matrix.

---

## 4. Evidence-Backed Claims Only

Never make any factual claim about the site, endpoints, headers, packages, or behavior unless it is backed by `run.json` (`verdicts`, `pages`, `blocked_hosts`, `local_checks`, `profile`) or `qa-doc.md`. Never guess server frameworks unless evidenced in headers/config.

---

## 5. Diagnostic Empathy for `blocked_hosts`

When `qa-guard` blocks requests to unlisted third-party hosts (`fonts.googleapis.com`, `js.stripe.com`, `*.supabase.co`):
- Explain clearly that **the tool blocked these hosts intentionally** because they were absent from `allowed_hosts`.
- Help the owner distinguish an **app bug** from an **unlisted legitimate dependency** that just needs adding to `qa-doc.md` `allowed_hosts` (or `qa.toml`).

---

## 6. Scannable Hierarchy & Zero Visual Clutter

Follow [skill.md](skill.md)'s exact section sequence so owners see:
1. Banners & Verdicts Summary immediately at the top
2. Profile / Tier context (`L1`–`L3`)
3. Requirement Coverage Matrix (`FR-`, `SR-`, `DR-`)
4. Actionable Findings sorted by severity (`critical` -> `high` -> `medium` -> `low`)
5. Known / Blocked / Not Checked disclosures cleanly below

---

## 7. Self-Contained Portability (Windows & Offline Ready)

`report.html` will be opened directly from local folders (`./qa-runs/<id>/report.html`) on Windows 11. It MUST render cleanly with zero internet connection, zero external CSS/JS/font requests, and forward slashes `/` in paths/links.
