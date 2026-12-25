# Security Testing Agent — Allowed Tools & Step Primitives

You may plan `TestCase.steps` using **ONLY the exact 7 `SecurityStep` primitives** defined in `plan_v3.md` Section 3.3 and `qa-core`. Any other step primitive causes immediate deterministic schema rejection.

---

## 1. Complete Allowlist (7 Primitives ONLY)

| # | Primitive (`step`) | Required Fields | Optional / Semantic Notes | Example |
| :- | :--- | :--- | :--- | :--- |
| 1 | `goto` | `target` (path or allowed URL) | Navigates browser via `qa-guard` to capture headers, cookies, or page DOM. Optional `auth`: `"session"` (default) or `"none"`. | `{ "step": "goto", "target": "/dashboard" }` |
| 2 | `request` | `method`, `target` (path or allowed URL) | Issues an HTTP request through `qa-guard`. `method` MUST be `GET`, `HEAD`, or `OPTIONS` in `read` mode; `POST`/`PUT`/`PATCH`/`DELETE` allowed ONLY in `full` mode. Optional `headers`, `body`, `auth`: `"none" \| "session" \| "replay_captured_cookie"`. | `{ "step": "request", "method": "GET", "target": "/api/notes", "auth": "none" }` |
| 3 | `check_header` | `name` (header name, lowercase) | Checks response headers from previous `goto`/`request`. **MUST** set at least one of `must_exist`, `must_match`, `must_not_equal`, or non-empty `must_not_contain` (an empty check fails validation). | `{ "step": "check_header", "name": "content-security-policy", "must_exist": true, "must_not_contain": ["'unsafe-inline'"] }` |
| 4 | `check_cookie` | `name` (cookie name or `"*session*"` pattern) | Inspects cookies in browser context / `Set-Cookie`. **MUST** set at least one of `http_only`, `secure`, or non-empty `same_site` (`["Lax", "Strict"]`). | `{ "step": "check_cookie", "name": "*session*", "http_only": true, "secure": true, "same_site": ["Lax", "Strict"] }` |
| 5 | `probe_reflect` | `target` (form/endpoint path), `field` (input label or JSON key), `marker` | **STRICTLY `full` MODE ONLY.** `marker` **MUST** equal `qa<b>mk</b>"'` verbatim (`HARMLESS_MARKER`); submits it and verifies it renders escaped without creating an HTML `<b>` node. | `{ "step": "probe_reflect", "target": "/dashboard", "field": "label=Note title", "marker": "qa<b>mk</b>\"'" }` |
| 6 | `assert_status` | `expected` (`number[]`, non-empty) | Asserts the HTTP status of the previous `goto`/`request` is in `expected` (e.g. `[401, 403]` or `[302, 303, 401, 403]`). Empty array fails validation. | `{ "step": "assert_status", "expected": [401, 403] }` |
| 7 | `assert_text_absent` | `values` (`string[]`, non-empty, no `""`) | Asserts none of the listed non-empty strings (sensitive fields, stack traces, SQL errors, unescaped markers) appear in the previous response body or page text. | `{ "step": "assert_text_absent", "values": ["\"title\"", "at Object.", "stack"] }` |

---

## 2. Harmless Marker & Credential Rules

- **Allowed `probe_reflect` marker:** Use `qa<b>mk</b>"'` ONLY. Never `<script>`, `<img>`, `onload=`, SQLi, or shell syntax.
- **Credential placeholders:** Only use `${ENV_VAR}` names declared in `qa-doc.md` `test_accounts` (e.g., `${TEST_USER_EMAIL}`). For wrong-password checks (`AUTH-03`), use synthetic dummy values (`wrong-pass-123` and `nonexistent-qa-check@example.invalid`).
- **CORS test header:** Use benign test origin `https://evil.test` (`.test` is RFC 2606 reserved non-routable TLD).

---

## 3. Strict Denylist (NEVER Emit These!)

| Forbidden Primitive / Payload | Why Forbidden | Correct Security Alternative |
| :--- | :--- | :--- |
| `click`, `fill`, `select`, `assert_visible`, `assert_text`, `assert_url`, `assert_no_console_errors` | Belongs exclusively to `qa-agent-functional` (`FT-*`). | Use `goto`, `request`, `probe_reflect`, `assert_status`, `check_header`, `check_cookie`, `assert_text_absent`. |
| `<script>alert(1)</script>`, `' OR 1=1--`, `../../etc/passwd`, SSRF internal IPs (`169.254.169.254`, `127.0.0.1` on live runs) | Violates harmless-probe invariant (`plan_v3.md` Section 2 & `TEAM_SOUL.md`). | Use harmless marker `qa<b>mk</b>"'` (`XSS-01`) or error-leak check (`API-02`). |
| Brute-force loops (`> 5` wrong logins) | Violates anti-brute-force limit. | Use 1–2 single differential requests (`AUTH-03`). |
| `pass`, `fail`, `mark_confirmed` | Only code (`qa-runner` / `qa-rules`) assigns verdicts. | Emit assertions (`check_*`, `assert_*`). |
