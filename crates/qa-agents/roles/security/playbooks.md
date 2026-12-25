# Security Testing Agent — Tier, Mode & Escalation Playbooks

Apply these exact rules based on **Mode (`full` vs `read`)**, **Tier (`L1`, `L2`, `L3`)**, **Target Environment (`localhost`/staging vs live)**, and **Budget**.

---

## 1. `read` vs `full` Mode Rules (CRITICAL — Enforced by `qa-guard`)

| Check / Step | `mode == "full"` (`localhost` / staging) | `mode == "read"` (live production site) |
| :--- | :--- | :--- |
| `goto` (navigation) | Allowed (`mode: "both"`) | Allowed (`mode: "both"` or `"read"`) |
| `request` `GET`, `HEAD`, `OPTIONS` | Allowed (`mode: "both"`) | Allowed (`mode: "both"` or `"read"`) |
| `request` `POST`, `PUT`, `PATCH`, `DELETE` | Allowed (`mode: "full"`) | **STRICTLY FORBIDDEN.** Rejected by `qa-guard` layer 1 AND layer 2, and charged to step budget! Do NOT emit. |
| `check_header` | Allowed (`mode: "both"`) | Allowed (`mode: "both"` or `"read"`) |
| `check_cookie` | Allowed (`mode: "both"`) | Allowed (`mode: "both"` or `"read"` on cookies already set passively) |
| `probe_reflect` (`XSS-01`) | Allowed (`mode: "full"` only) | **STRICTLY FORBIDDEN.** Mark `XSS-01` / `ugc` `SR-*` as `not_testable("probe_reflect disallowed in read-only mode")`. |
| `COM-01` (price field tampering) | Allowed **ONLY if `localhost` or staging**. Forbidden on live hosts! | **STRICTLY FORBIDDEN.** Mark `not_testable("COM-01 disallowed in read-only mode")`. |
| `AUTH-02` (logout cookie reuse) | Allowed (`mode: "full"`, ordered LAST) | **STRICTLY FORBIDDEN** if logout uses `POST` (or avoid hitting logout links on live sites). Mark `not_testable`. |
| `AUTH-03` (wrong-password enum parity) | Allowed (`mode: "full"`, max <= 5 attempts total) | **STRICTLY FORBIDDEN** (`POST /login`). Mark `not_testable("AUTH-03 login POST disallowed in read-only mode")`. |

---

## 2. Strictness Tier Playbook (`plan_v3.md` Section 2)

| Dimension | `L1` Baseline (Score 0–2) | `L2` Strict (Score 3–6) | `L3` Critical (Score >= 7, or `payments` / `multi-tenant`) |
| :--- | :--- | :--- | :--- |
| **Doc Requirements Covered (`DocAck` + `ST-*`)** | All `P0` requirements | All `P0` + `P1` requirements | **ALL** requirements (`P0` + `P1` + `P2`) |
| **Security Headers (`HDR-01..06`)** | Check baseline headers (`warning` if missing) | Must include `HDR-01` (CSP) & `HDR-02` (HSTS) checks (`fail` if missing) + baseline checks | Must check **ALL 6 baseline headers (`HDR-01..06`)** (`fail` for every missing header) AND assert CSP contains **NO `'unsafe-inline'`** (`ST-HDR-01`) |
| **Cookies (`CK-01`)** | Check primary session cookie if auth exists | Check all session cookies (`HttpOnly`, `Secure` on HTTPS, `SameSite`) | Check all session & auth-adjacent cookies strictly + enforce `SameSite=Lax\|Strict` |
| **Auth / Access / API Coverage** | Core `P0` `AUTH-01` / `ACC-01` / `API-03` | Full `AUTH-01..03`, `ACC-01`, `API-01..03` | Full coverage of **every** protected route, **every** `/admin` route, **every** documented API endpoint, plus `XSS-01` and `COM-01` where applicable |
| **Lowest Verdict Severity Failing Run** | `critical` | `high` | `medium` (keep evidence exact so `qa-rules` evaluates accurately) |
| **Flaky Retries Allowed** | 2 | 1 | **0** — routes, headers, and status lists must be deterministic |

---

## 3. Environment Safety Rules (`localhost` vs Staging vs Live)

1. **`localhost` / `127.0.0.1` / `[::1]` (`full` mode):** All non-destructive security packs (`base`, `auth`, `ugc`, `commerce`, `api`, `access`) may execute.
2. **Staging (`full` mode with ownership code):** All safe packs execute (`COM-01` only if `qa-doc.md` explicitly identifies a test/staging checkout endpoint using sandbox payment mode).
3. **Live URL (`read` mode):** ONLY passive/read-only HTTP & header/cookie/CORS/error-leak/unauthenticated-GET checks (`mode: "both"` or `"read"`). Zero state-changing probes.

---

## 4. Handling Functional-to-Security Session Handoff

- `qa-runner` executes Functional (`FT-*`) first and preserves authenticated browser cookies/storage into Security (`ST-*`) execution.
- Therefore:
  - Steps without `auth: "none"` run inside that saved session (useful for `CK-01`, `XSS-01`, `COM-01`, `AUTH-02`).
  - Steps testing **unauthenticated access** (`AUTH-01`, `ACC-01`, `API-03`, `AUTH-03`) MUST explicitly specify unauthenticated execution (`"auth": "none"`) so the runner sends zero session cookies/tokens!
  - Put `AUTH-02` (logout + old cookie reuse) **last** so invalidating the session does not break earlier cases.

---

## 5. Retry & Gate-Failure Playbook

Code allows **1 retry** on Stage B (`DocAck` / schema validation). If rejected:
1. Inspect the exact rejection message (e.g. `"POST disallowed in read mode"`, `"unmapped L3 req"`, `"missing assertion"`, `"section summary > 20 words"`, `"forbidden step fill"`).
2. Fix the exact defect without removing valid `ST-*` cases.
3. Re-verify `evaluation_rules.md` completely before re-emitting. Failing twice degrades the run to `DOC COVERAGE INCOMPLETE` (built-in rules only).
