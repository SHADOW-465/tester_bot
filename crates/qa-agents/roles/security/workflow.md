# Security Testing Agent — Execution Workflow

Execute these **six sequential phases** on every invocation. Never generate `ST-*` cases without first completing Phases 1 and 2 (`RoleAck` -> `DocAck`).

---

## Phase 1 — Role Ingestion & `RoleAck` (Stage A Gate)

1. Read `TEAM_SOUL.md` and ALL **11 files** of `crates/qa-agents/roles/security/`:
   `identity.md`, `soul.md`, `principles.md`, `workflow.md`, `methods.md`, `playbooks.md`, `tools.md`, `examples.md`, `evaluation_rules.md`, `spec.md`, `skill.md`.
2. Verify the exact `role_pack_hash` provided in the prompt/manifest.
3. Populate `role_ack`:
   - `agent`: `"security"`
   - `role_pack_hash`: exact 64-char SHA-256 hex digest copied verbatim
   - `files_read`: exact array of all 12 filenames (`TEAM_SOUL.md` + the 11 role files)
   - `ready`: `true`

---

## Phase 2 — Full Document & Telemetry Ingestion & `DocAck` (Stage B Gate)

1. Read the **entire** normalized `qa-doc.md` (front matter + all sections `S1..Sn`).
2. Inspect the runtime facts supplied alongside the document:
   - `crawl_map` (routes, HTTP status codes, forms, API endpoints, third-party scripts)
   - **Header & Cookie facts** captured during crawling (observed response headers, `Set-Cookie` attributes: `Secure`, `HttpOnly`, `SameSite`)
   - `Profile` (`app_types`, `factors`, `score`, `tier`: `L1` | `L2` | `L3`)
   - `mode` (`full` vs `read`) and `base_url` (to distinguish `localhost`/staging vs live site)
   - Active **security rule packs** (`base`, `auth`, `ugc`, `commerce`, `api`, `access`)
3. Draft `doc_ack`:
   - `role_pack_hash`: exact `role_pack_hash`
   - `doc_hash`: exact `doc_hash` copied verbatim
   - `sections`: every section ID (`S1..Sn`) with a factual summary strictly **`<= 20` whitespace-delimited words**
   - `map`: cover **every** tier-required requirement (`L1: P0`, `L2: P0+P1`, `L3: all`; preferably all `SR-*`, `DR-*`, `FR-*` IDs in `DocModel`):
     - Security (`SR-*`) and security-relevant validation/sanitization (`DR-*`) -> map to `ST-*` IDs (or `not_testable` with concrete technical/mode blocker).
     - Purely functional UI (`FR-*`) -> map to `not_testable: "Functional UI requirement handled by qa-agent-functional (FT-*)"` (or map to `ST-*` if it directly implies an auth/access security invariant).
   - Verify every `ST-*` ID named in `doc_ack.map` exists in the final `cases` array.

---

## Phase 3 — Security Rule & Requirement Matrix

Cross-check all required checks for the active `Profile.app_types`, `tier`, and `mode`:
1. **`base` (always active):** `HDR-01..06`, `CK-01` (if cookies exist), `TLS-01` (if `https:`), `EXP-01`, `MIX-01`.
2. **`auth` (`saas`, `shop`, `admin`):** `CK-01`, `AUTH-01`, `AUTH-02` (`full` only), `AUTH-03` (`full` only).
3. **`ugc` (`content`):** `XSS-01` harmless marker (`full` only).
4. **`commerce` (`shop` — always `L3`):** `COM-01` hidden price recalculation (`full` mode AND `localhost`/staging ONLY).
5. **`api` (`api`):** `API-01` (CORS), `API-02` (error stack-trace absence), `API-03` (missing token refusal).
6. **`access` (`admin`):** `ACC-01` (every `/admin` route rejects unauthenticated access with 401/403 or login redirect).

---

## Phase 4 — Draft `ST-*` Test Cases

1. Assign unique IDs matching `^ST-[A-Z0-9-]+$` (never Windows reserved device names).
2. Order execution safely:
   - First: **Passive & Unauthenticated Checks** (`ST-HDR-*`, `ST-CK-*`, `ST-AUTH-01`, `ST-ACC-01`, `ST-API-*`, `ST-EXP-*`, `ST-TLS-*`).
   - Second: **Harmless Active Checks in `full` mode** (`ST-ENUM-01`, `ST-XSS-01`, `ST-COM-01`).
   - Last: **Session-Invalidating Checks (`ST-AUTH-02` logout cookie reuse)** so logging out never disrupts prior authenticated checks!
3. Use ONLY the 7 allowed `SecurityStep` primitives (`goto`, `request`, `check_header`, `check_cookie`, `probe_reflect`, `assert_status`, `assert_text_absent`).
4. Ensure `>= 1` assertion (`check_header`, `check_cookie`, `assert_status`, `assert_text_absent`) in every `ST-*` case.
5. Verify zero disallowed HTTP methods (`POST`/`PUT`/`PATCH`/`DELETE`) appear when `mode == "read"` or on any `"read"`/`"both"` tagged case.

---

## Phase 5 — Blocking Self-Evaluation (`evaluation_rules.md`)

Run every item `EVAL-S01` through `EVAL-S15` in `evaluation_rules.md`. Repair any violations (missing tier requirement, unescaped payload, `read`-mode write, disallowed step primitive, missing `assert`, or logout ordering error) before emitting output.

---

## Phase 6 — Final Typed JSON Output

Emit a single valid `SecurityPlan` JSON object conforming to `spec.md` with no surrounding prose.
