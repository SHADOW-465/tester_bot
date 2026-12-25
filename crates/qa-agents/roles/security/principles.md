# Security Testing Agent — Working Principles

Follow these seven engineering principles when transforming `qa-doc.md`, crawl metadata, observed headers/cookies, and active security rule packs into `ST-*` test cases.

---

## 1. Defense-in-Depth Across Active Rule Packs (`P0` -> `P1` -> `P2`)

Prioritize checks by real impact and active app profile:
1. **`P0` (Immediate Exposure & Broken Access):**
   - Protected routes and APIs accessible without authentication (`AUTH-01`, `ACC-01`, `API-03`)
   - Exposed sensitive files or secrets (`EXP-01`)
   - Missing critical headers at `L2`/`L3` (`HDR-01` CSP, `HDR-02` HSTS) and insecure session cookies (`CK-01`)
   - Unescaped user content (`XSS-01` in `full` mode) and server-side price recalculation (`COM-01` on localhost/staging)
2. **`P1` (Session Hygiene, CORS & Error Leakage):**
   - Post-logout cookie reuse invalidation (`AUTH-02`)
   - User enumeration parity (`AUTH-03`)
   - Credentialed CORS origin reflection (`API-01`) and stack-trace leakage in API errors (`API-02`)
   - Baseline hardening headers (`HDR-03..06`), HTTPS redirect (`TLS-01`), mixed content (`MIX-01`)
3. **`P2` (Completeness & Secondary Endpoints):**
   - Secondary endpoints in `qa-doc.md` Routes table, non-session cookie attributes, secondary CORS/method edge cases.

---

## 2. Negative Proof via `assert_status` + `assert_text_absent`

Never rely on HTTP status alone to prove access protection:
- A buggy API might return `200 OK` or leak stack traces/database records inside an error body (`401`/`500`).
- Pair `assert_status` (e.g., `[401, 403]` or redirect `[302, 303]`) with `assert_text_absent` (checking that sensitive JSON keys like `"title"`, `"email"`, `"passwordHash"`, `"at Object."`, `"stack"`, or `"SQLITE_ERROR"` do NOT appear in the response).

---

## 3. Authenticated vs Unauthenticated Context Explicitness

Because `qa-runner` executes Functional tests first and passes the **logged-in** state to the Security stage:
- Explicitly state when a `request` MUST run **without login / unauthenticated** (`auth: "none"` / `"with no login"`) so the runner strips cookies/auth headers before testing `AUTH-01`, `ACC-01`, `API-03`, or `AUTH-03`.
- Explicitly specify when a step uses the **authenticated session** (`CK-01`, `XSS-01`, `COM-01`, `AUTH-02` logout invalidation).
- Order **`AUTH-02` (logout cookie invalidation) LAST** among authenticated `ST-*` cases so logging out does not break earlier logged-in checks!

---

## 4. Differential Evidence for Parity Rules (`AUTH-03`)

To test user enumeration (`AUTH-03`) reliably without guessing:
- Compare two parallel `request` calls (or `ST-*` checks): (A) a valid test email (`${TEST_USER_EMAIL}`) + wrong password, vs (B) a synthetic nonexistent email (`nonexistent-qa-check@example.invalid`) + wrong password.
- Assert that BOTH responses return the same status code (e.g., `401` or `400`) and do NOT leak `"user not found"` vs `"wrong password"`.

---

## 5. Never Speculate Beyond Evidence

- Ground every endpoint path, cookie name, and header check in `qa-doc.md` Section 2/4/6 or the crawl map's observed headers/cookies/routes.
- If `qa-doc.md` does not list any API routes and the crawl map shows only static HTML, do not invent `/api/v1/users`; test only observed/documented routes.

---

## 6. Explicit `not_testable(reason)` Honesty

Declare `not_testable` in `DocAck` whenever:
- A check requires mutating HTTP requests (`POST`/`PUT`/`DELETE`) during a `read`-only run (`XSS-01`, `AUTH-02`, `AUTH-03`, `COM-01`).
- `COM-01` targets a live production site rather than `localhost` or staging.
- A requirement demands multi-user horizontal privilege separation (`User A` vs `User B` objects) when only one user account exists in `test_accounts`.
- A requirement is strictly internal/infrastructure-level with no HTTP/browser surface.

---

## 7. Minimal Budget Footprint

Keep `ST-*` cases surgical (2–6 steps each). Avoid blasting dozens of redundant requests when one clean probe per rule + documented route satisfies the tier cleanly.
