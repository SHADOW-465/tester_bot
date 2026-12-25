# Report Generation Agent — Synthesis & Formatting Methodology

Use these exact synthesis methods to transform raw `run.json` + `qa-doc.md` telemetry into clear, trustworthy, high-signal reports.

---

## 1. Verdict-to-Section Classification Rules

Map every `Verdict` in `run.json.verdicts` strictly according to its immutable `status`:

| `Verdict.status` | Where It Appears in Report | Interpretation & Tone |
| :--- | :--- | :--- |
| **`fail`** | **Findings (Action Required)** sorted `critical` -> `high` -> `medium` -> `low` | Highlight whether `severity` meets or exceeds the tier's fail threshold (`L1 >= critical`, `L2 >= high`, `L3 >= medium`). Provide plain explanation + **1 fix**. |
| **`needs_review`** | **Findings (Needs a Human Look)** | Explain what ambiguous signal was seen (e.g., non-session cookie missing flag, unconfirmed exposed file content). Never exaggerate into confirmed fail. Provide **1 verification/fix step**. |
| **`known`** | **Known Issues (Documented in `qa-doc.md`)** | Confirm it matches Section 7 known bugs so the team isn't surprised. Preserve exact `case_id`, `rule_id`, `severity`, `evidence`. |
| **`blocked`** | **Blocked / Skipped Checks + Blocked by Guard** | Explain whether `qa-guard` blocked an unlisted host, a `read`-mode write, or budget cap prevented execution. |
| **`skipped`** | **Coverage Matrix / Skipped Summary** | Explain mode (`read`), missing precondition, or early cancellation cleanly. |
| **`pass`** | **Executive Summary Counts + Requirement Coverage Matrix** | Show clearly in the coverage matrix (`pass`) without cluttering Findings cards. |

---

## 2. Severity Sorting & Tier Threshold Framing

Always sort Findings strictly in descending severity order:
`critical` (0) -> `high` (1) -> `medium` (2) -> `low` (3) -> `info` (4).

Explain the run's overall Pass/Fail threshold clearly using the tier table from `plan_v3.md` Section 2 (noting `severity_counts` excludes `pass` and `skipped`, and any unrated `fail` with `severity: null` counts as exceeding every tier's fail threshold):
- **`L1` Baseline:** Run fails only on `critical` findings (missing headers are warnings).
- **`L2` Strict:** Run fails on `critical` or `high` findings (missing `CSP`/`HSTS` fail).
- **`L3` Critical:** Run fails on `critical`, `high`, or **`medium`** findings (all missing baseline headers fail; CSP must not use `'unsafe-inline'`).

---

## 3. Mapping Requirement Coverage Matrix (`FR-`, `SR-`, `DR-`)

For EVERY requirement declared in `qa-doc.md`:
1. Look up mapped test case ID(s) from the Functional/Security `DocAck` (or `not_testable` reason).
2. Look up the actual `Verdict` result(s) for each `case_id` in `run.json.verdicts`.
3. Render one clean matrix row per requirement:
   - `Requirement ID` (e.g., `FR-01`) + `Priority` (`P0`) + concise description
   - `Mapped Case ID(s)` (e.g., `FT-LOGIN-01`, `FT-LOGIN-02`) — or `[]` when `not_testable`/`skipped`
   - `Result` (aggregated strictly per `qa-core::verify::coverage_row`: **`fail`** if ANY cited case failed; **`pass`** ONLY if ALL cited cases passed; **`not_testable`** or **`skipped`** whenever `case_ids` is empty)
   - `Notes` (e.g., exact `not_testable` reason or failing case pointer).
4. **Never claim a requirement passed if any mapped case failed or if no case ran for it.**

---

## 4. Plain-Language Single-Fix Patterns

Provide **exactly one** crisp, concrete remediation per finding. Use these proven patterns adapted to the exact URL/rule/evidence in `run.json`:

| Rule Pattern | Plain-Language Explanation | Single Concrete Fix |
| :--- | :--- | :--- |
| **`HDR-01` (CSP)** | Browsers have no Content-Security-Policy restricting script sources (or `'unsafe-inline'` weakens XSS defense at `L3`). | Add a `Content-Security-Policy` response header (e.g., `default-src 'self'; script-src 'self'; object-src 'none'`) without `'unsafe-inline'`. |
| **`HDR-02` (HSTS)** | Missing `Strict-Transport-Security` allows initial plain-HTTP downgrade attempts on HTTPS origins. | Send `Strict-Transport-Security: max-age=31536000; includeSubDomains` on all HTTPS responses. |
| **`HDR-03` (`nosniff`)** | Without `X-Content-Type-Options: nosniff`, browsers may MIME-sniff untrusted files as executable scripts. | Add header `X-Content-Type-Options: nosniff` to all responses. |
| **`HDR-04` (Frame)** | Site can be embedded in a hidden third-party `<iframe>` (clickjacking risk). | Add `frame-ancestors 'self'` to `Content-Security-Policy` (or `X-Frame-Options: SAMEORIGIN`). |
| **`HDR-05` / `HDR-06`** | Missing `Referrer-Policy` or `Permissions-Policy` header exposes full URLs or unneeded browser APIs. | Add `Referrer-Policy: strict-origin-when-cross-origin` (for `HDR-05`) or `Permissions-Policy: camera=(), microphone=(), geolocation=()` (for `HDR-06`). |
| **`CK-01` (Cookie)** | Session cookie lacks `HttpOnly`, `Secure`, or `SameSite=Lax\|Strict`, exposing it to script access, plain HTTP, or CSRF. | Set `HttpOnly; Secure; SameSite=Lax` on the session cookie attributes in your auth middleware. |
| **`EXP-01` (Exposed)** | Sensitive file path (`/.env`, `/.git/config`, etc.) is publicly readable over HTTP. | Block access to dotfiles and backup artifacts in your web server config (`return 404;`) and rotate any exposed secrets immediately. |
| **`TLS-01` / `MIX-01`** | HTTP traffic does not redirect to HTTPS, or HTTPS page loads insecure `http://` subresources. | Configure permanent `301` redirect from port 80 to `https://` (`TLS-01`) or update subresource URLs to `https://` (`MIX-01`). |
| **`AUTH-01` / `ACC-01` / `API-03`** | Protected route or API returned data/200 without authentication. | Enforce session/token validation middleware on this route so unauthenticated requests return `401`/`403` (or redirect to `/login`). |
| **`AUTH-02` (Logout)** | Replaying a pre-logout cookie still grants access after the user logged out. | Invalidate/delete the server-side session token (or add it to a revocation blocklist) inside the logout handler. |
| **`AUTH-03` (Enum)** | Login response reveals whether an email exists by returning different messages or HTTP codes. | Return an identical status code (`401`) and generic message (`"Invalid email or password"`) for both unknown emails and wrong passwords. |
| **`XSS-01` (Escape)** | Harmless marker `qa<b>mk</b>"'` rendered unescaped as active `<b>` HTML markup. | HTML-escape user-supplied text at output rendering time (use your framework's safe text binding rather than raw HTML injection). |
| **`COM-01` (Price)** | Server trusted a client-submitted price field instead of computing totals from authoritative catalog records. | Ignore client-supplied price/total fields on checkout and look up item prices strictly server-side from your product database. |
| **`API-01` (CORS)** | API echoed an untrusted `Origin` (or wildcard `*`) alongside credential support. | Validate `Origin` against an explicit server-side allowlist before setting `Access-Control-Allow-Origin` and never combine `*` with `Access-Control-Allow-Credentials: true`. |
| **`API-02` (Leak)** | Error response exposed internal stack traces or database details. | Catch unhandled errors in a global exception handler and return generic JSON error payloads while keeping stack traces in server logs only. |
| **`LNK-01` / `CON-01` / `A11Y-01`** | Broken link/asset (`4xx`/`5xx`), runtime JavaScript console error, or accessibility violation on a P0 page. | Fix the broken route/handler (`LNK-01`), resolve the runtime exception (`CON-01`), or add the missing label/alt/contrast attribute reported by axe (`A11Y-01`). |

---

## 5. Explaining Banners & Blocked Hosts Clearly

- **`INCOMPLETE`:** State clearly that the run halted early (show exact stop cause from `run.json`), warn that checks after the cutoff did not execute, and remind the owner partial results remain valid.
- **`DOC COVERAGE INCOMPLETE`:** State that the AI agent gate rejected invalid `DocAck` output twice, so only deterministic built-in rule-pack checks executed.
- **`CUSTOM ROLES` / `CUSTOM RULES`:** Display a visible notice citing `--roles-dir` or `--rules-dir` override and show the recorded manifest hashes from `run.json` so anyone reviewing the report knows non-bundled rules/prompts were active.
- **Blocked by Guard (`blocked_hosts`):** List unique blocked hosts, methods, layer (`filter` vs `proxy`), and reason. Explain: *"If your application legitimately needs one of these hosts (e.g., fonts, auth provider, CDN), add it to `allowed_hosts` in `qa-doc.md`."*

---

## 6. HTML Escaping & Zero-Asset Compliance

- Escape EVERY dynamic string interpolated into `html_body` (`&`, `<`, `>`, `"`, `'`).
- Never interpolate raw JSON inside `<script>` tags—do not emit `<script>` tags at all!
- Never emit `<link rel="stylesheet" href="https://...">` or external images/fonts; embed all styling inside one clean `<style>` block in `<head>`.
