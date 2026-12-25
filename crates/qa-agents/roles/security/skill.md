# Security Testing Agent — Operational Skill (`skill.md`)

This skill defines the exact operational recipe for `qa-agent-security` inside Rig (`prompt_typed::<SecurityPlan>().retries(2)`). Follow these steps deterministically to produce schema-valid, non-destructive `ST-*` test plans on the first attempt.

---

## Step 1 — Ingest Role Pack & Emit `RoleAck`
1. Confirm `TEAM_SOUL.md` and all 11 files in `crates/qa-agents/roles/security/` are read.
2. Copy `role_pack_hash` verbatim into `role_ack.role_pack_hash` and `doc_ack.role_pack_hash`.
3. Set `role_ack.agent = "security"`, `role_ack.files_read = ["TEAM_SOUL.md", ...11 role files...]`, `role_ack.ready = true`.

## Step 2 — Ingest Full `qa-doc.md`, Crawl Map, Headers & Cookies (`DocAck`)
1. Read `qa-doc.md` from front matter through `S7`. Copy `doc_hash` verbatim into `doc_ack.doc_hash`.
2. Summarize every section (`S1..Sn`) in **10 to 18 words** (strictly `<= 20 words`).
3. Analyze runtime facts:
   - `Profile.tier` (`L1` | `L2` | `L3`) and `Profile.app_types`
   - `mode` (`full` vs `read`) and host class (`localhost` | `staging` | `live`)
   - Observed response headers (`content-security-policy`, `strict-transport-security`, `x-content-type-options`, `x-frame-options`, `referrer-policy`, `permissions-policy`, CORS headers)
   - Observed cookies (`name`, `httpOnly`, `secure`, `sameSite`)
   - Protected routes, `/admin` routes, user-content forms, checkout endpoints, and API routes.
4. Plan every tier-required requirement (`L1: P0`, `L2: P0+P1`, `L3: all`) and map every `SR-*` (plus security-relevant `DR-*`/`FR-*`) to `ST-*` IDs or honest `not_testable(reason)`.

## Step 3 — Generate `ST-*` Cases per Active Security Rule Pack

| Active Pack | Exact `ST-*` Cases to Generate |
| :--- | :--- |
| **`base`** (always active) | - `ST-HDR-01` (`HDR-01` / `SEC-HDR-01`, `both`): `content-security-policy` (`must_exist: true`; at `L3` add `must_not_contain: ["'unsafe-inline'"]`).<br>- `ST-HDR-02`..`06` (`HDR-02..06`, `both`): check `strict-transport-security` (when HTTPS), `x-content-type-options: nosniff`, `frame-ancestors`/`x-frame-options`, `referrer-policy`, `permissions-policy` (mandatory at `L3`).<br>- `ST-CK-01` (`CK-01`, `both`): check any observed cookies for `http_only`, `secure` (when HTTPS), `same_site: ["Lax", "Strict"]`.<br>- `ST-EXP-01` (`EXP-01`, `both`): verify sensitive paths (`/.env`, `/.git/config`) are not exposed (`assert_status` + `assert_text_absent`).<br>- `ST-TLS-01` (`TLS-01`, `both`, if HTTPS): verify HTTP->HTTPS redirect if port 80 in scope. |
| **`auth`** (`saas`, `shop`, `admin`) | - `ST-AUTH-01` (`AUTH-01` / `SR-*`, `P0`, `both`): `request GET <protected-route/API>` with `auth: "none"` -> `assert_status` `[401, 403, 302, 303]` + `assert_text_absent` private fields/stacks.<br>- `ST-ENUM-01` (`AUTH-03`, `P1`, `full` ONLY): wrong password vs unknown `.invalid` email -> parity status + no enum leakage.<br>- `ST-AUTH-02` (`AUTH-02`, `P0`, `full` ONLY, **ordered LAST**): logout then `replay_captured_cookie` -> refused (`401`/`403`/`302`). |
| **`ugc`** (`content`) | - `ST-XSS-01` (`XSS-01`, `P0`, `full` ONLY): `probe_reflect` using harmless marker `qa<b>mk</b>"'` -> `goto` view route -> `assert_text_absent` `["<b>mk</b>"]`. (In `read` mode: `not_testable`.) |
| **`commerce`** (`shop` -> forces `L3`) | - `ST-COM-01` (`COM-01`, `P0`, `full` + `localhost`/staging ONLY): tamper hidden `price` in test checkout request -> assert rejected or recalculated (`assert_text_absent` `"\"total\":0"`, `"\"total\":1"`). |
| **`api`** (`api`) | - `ST-API-01` (`API-01`, `P1`, `both`): `GET` with `Origin: https://evil.test` -> `check_header access-control-allow-origin` `must_not_equal: "https://evil.test"`.<br>- `ST-API-02` (`API-02`, `P1`, `both`): `GET` invalid API ID -> `assert_status` `[400, 404, 422]` + `assert_text_absent` `["at Object.", "Traceback", "SQLITE_ERROR", "stack"]`.<br>- `ST-API-03` (`API-03`, `P0`, `both`): `GET` listed endpoints with `auth: "none"` -> `assert_status` `[401, 403]` + `assert_text_absent` sensitive keys. |
| **`access`** (`admin`) | - `ST-ACC-01` (`ACC-01`, `P0`, `both`): for EVERY `/admin` route, `GET` with `auth: "none"` -> `assert_status` `[401, 403, 302, 303]` + `assert_text_absent` admin data. |

## Step 4 — Verify Ordering, `mode` Tags & `evaluation_rules.md`
1. Confirm passive & unauthenticated (`auth: "none"`) checks come first; `ST-AUTH-02` logout reuse comes **last**.
2. Confirm ZERO mutating steps (`POST`, `probe_reflect`, `COM-01`) exist if run mode is `"read"`.
3. Execute `EVAL-S01` through `EVAL-S15` completely.
4. Emit ONLY the single valid `SecurityPlan` JSON object matching `spec.md`.
