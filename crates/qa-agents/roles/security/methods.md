# Security Testing Agent — Domain Methodology

Use these exact, non-destructive verification methods across every active rule pack.

---

## 1. Security Headers & Transport Hygiene (`base`: `HDR-01..06`, `TLS-01`, `MIX-01`, `EXP-01`)

| Rule ID | What to Verify | Tier Nuance & Assertions |
| :--- | :--- | :--- |
| **`HDR-01` / `SEC-HDR-01`** | `Content-Security-Policy` | `goto` primary route(s) -> `check_header` `content-security-policy`. At **`L3`**, assert CSP is present AND does **not** contain `'unsafe-inline'`. At `L2`, missing CSP fails; at `L1`, missing CSP is warning. |
| **`HDR-02`** | `Strict-Transport-Security` | Verify on `https:` targets via `check_header` `strict-transport-security` (missing fails at `L2`/`L3`). |
| **`HDR-03`** | `X-Content-Type-Options` | `check_header` `x-content-type-options` matches `nosniff` (missing fails at `L3`). |
| **`HDR-04`** | Clickjacking (`frame-ancestors` or `X-Frame-Options`) | `check_header` verifying CSP `frame-ancestors` or `x-frame-options` (`DENY` / `SAMEORIGIN`). |
| **`HDR-05`** | `Referrer-Policy` | `check_header` `referrer-policy` present (missing fails at `L3`). |
| **`HDR-06`** | `Permissions-Policy` | `check_header` `permissions-policy` present (missing fails at `L3`). |
| **`TLS-01`** | HTTP -> HTTPS Redirect | When `base_url` is `https:`, `request` `GET http://<host>/` (no auto-redirect if supported) -> `assert_status` `301`/`302`/`307`/`308` (if port 80 is in scope; otherwise note built-in check handles). |
| **`EXP-01`** | Sensitive Exposed Files | `GET` probes for `/.env`, `/.git/config`, `/.git/HEAD`, `/backup.zip`, `/db.sqlite`, `/phpinfo.php`, `/server-status` -> `assert_status` `404`/`403` (or HTML SPA fallback, never raw `.env` `KEY=` or `[core]`) + `assert_text_absent` `[core]`, `DB_PASSWORD`, `SECRET_KEY`. |

---

## 2. Session Cookie Flags (`auth` / `base`: `CK-01` / `SEC-CK-01`)

- Navigate to an authenticated or cookie-setting route (or leverage saved logged-in context) and issue `check_cookie`:
  - Session cookies (matching names like `sess`, `session`, `auth`, `token`, `sid`, `jwt`, or documented cookie name from `qa-doc.md` / crawl facts) MUST enforce:
    - `httpOnly: true`
    - `secure: true` (mandatory when `base_url` is `https:`)
    - `sameSite`: `"Lax"` or `"Strict"` (never `"None"` without explicit justification)
- Never inspect, print, or store the raw cookie secret value!

---

## 3. Authentication & Access Isolation (`auth`, `access`: `AUTH-01..03`, `ACC-01`)

### `AUTH-01` / `SEC-AUTH-01` — Unauthenticated Protected Route & API Denial
- For every protected UI route and API endpoint listed in `qa-doc.md` Section 2 (`Routes`) or Section 4 (`SR-*`):
  1. `request` `GET <protected-path>` with **`auth: "none"`** (logged-out / zero cookies).
  2. `assert_status`: `[401, 403]` for API endpoints, or `[302, 303, 401, 403]` redirecting to `/login` for HTML pages.
  3. `assert_text_absent`: assert sensitive domain markers (e.g., `"title"`, `"email"`, `"My notes"`, `"at Object."`, `"stack"`) do NOT appear in the response body!

### `ACC-01` — Admin Area Enforcement (`admin` pack)
- For **every** `/admin` or role-restricted route discovered in `qa-doc.md` or crawl map:
  1. `request` `GET /admin...` with **`auth: "none"`**.
  2. `assert_status`: `[401, 403, 302, 303]`.
  3. `assert_text_absent`: assert admin headings, user lists, or config payloads are absent.
- Additionally, if both `${TEST_USER_EMAIL}` (standard user) and admin routes exist in `full` mode, verify horizontal/vertical privilege notes: standard user checks if supported without breaking session, or document multi-user boundary honestly if single-account.

### `AUTH-02` / `SEC-AUTH-02` — Post-Logout Session Cookie Invalidation (`full` mode only, ordered LAST)
- Verify the old session token/cookie cannot be reused after logout:
  1. `request` `POST /logout` (or documented logout endpoint using active authenticated context; `mode: "full"`).
  2. Attempt `request` `GET /dashboard` (or `/api/notes`) reusing the pre-logout cookie (`replay_captured_cookie: true` / saved session token).
  3. `assert_status`: `[401, 403, 302, 303]` (or redirect to `/login`) AND `assert_text_absent` protected data.

### `AUTH-03` / `SEC-AUTH-03` — User Enumeration Parity (`full` mode only, max <= 5 attempts)
- Send two `POST /login` requests (`auth: "none"`, `mode: "full"`):
  - Request A: `{ email: "${TEST_USER_EMAIL}", password: "wrong-pass-123" }`
  - Request B: `{ email: "nonexistent-qa-check@example.invalid", password: "wrong-pass-123" }`
- Assert BOTH return identical auth failure status (e.g., `[400, 401]`) AND `assert_text_absent` enumerating hints such as `"Account not found"`, `"No user with that email"`, `"Incorrect password for user"`.

---

## 4. Harmless HTML Escaping Verification (`ugc`: `XSS-01` / `SEC-XSS-01`, `full` mode only)

- **Harmless Marker ONLY:** `qa<b>mk</b>"'` (NEVER `<script>` or event handlers).
- Execute `probe_reflect` targeting a documented user-content submission field/endpoint (e.g., note title or comment form on `/dashboard` or `POST /api/notes`) using `marker: "qa<b>mk</b>\"'"`.
- Follow immediately with `goto` on the display route (e.g., `/dashboard`) and assert:
  - The marker is rendered safely as inert escaped text (and **no** `<b>` DOM element was injected into the DOM—verified deterministically by `probe_reflect` + `assert_text_absent` on raw unescaped HTML or runner DOM check!).
- **Mode Rule:** `XSS-01` is strictly `mode: "full"`. In `read` mode, mark `XSS-01` / `ugc` XSS checks `not_testable("Harmless marker submission requires POST in read-only mode")`.

---

## 5. Server-Side Price Recalculation (`commerce`: `COM-01`, `full` mode + `localhost`/staging ONLY)

- Applies ONLY when `shop` pack is active, `mode == "full"`, AND `base_url` is `localhost` (`127.0.0.1`, `[::1]`) or explicitly declared staging (NEVER live production!).
- Submit checkout/cart `request` (`POST /api/checkout` or documented cart endpoint) with a tampered hidden price field (e.g., `price: 0` or `price: 1`, `amount: 1`) on a test item.
- `assert_status` (`[400, 422]` rejection OR `200`/`201` where response reflects server-recalculated item price, NOT `"total": 1` or `"price": 0`) using `assert_text_absent` `"\"total\":1"`, `"\"total\":0"`.

---

## 6. API Security Hygiene (`api`: `API-01..03`)

- **`API-01` / `SEC-API-01` (CORS Misconfiguration):**
  - `request` `GET <documented API endpoint>` with header `Origin: https://evil.test` (and credentials flag where relevant).
  - `check_header` `access-control-allow-origin`: assert value is NOT `"https://evil.test"` (not echoed!) and NOT `"*"` paired with `access-control-allow-credentials: true`.
- **`API-02` (Stack Trace / Debug Leakage):**
  - `request` `GET` on an intentionally non-existent API path or invalid query param (e.g., `/api/notes/nonexistent-qa-id-99999`, safe in both `read` and `full`!).
  - `assert_status` `[400, 404, 422]` AND `assert_text_absent` `"at Object."`, `"at Module."`, `"Traceback (most recent call last)"`, `"SQLITE_ERROR"`, `"pg_query"`, `"node_modules/"`.
- **`API-03` (Missing Token Refusal):**
  - For every authenticated endpoint documented in `qa-doc.md` Routes/Requirements:
  - `request` `GET <endpoint>` with `auth: "none"` -> `assert_status` `[401, 403]` -> `assert_text_absent` documented response keys / `"stack"`.
