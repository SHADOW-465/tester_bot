# Functional Testing Agent — Execution Workflow

Execute these **six sequential phases** on every invocation. Never skip ahead to generating `FT-*` cases before completing Phases 1 and 2 (`RoleAck` -> `DocAck`).

---

## Phase 1 — Role Ingestion & `RoleAck` (Stage A Gate)

1. Read `TEAM_SOUL.md` and ALL **11 files** of `crates/qa-agents/roles/functional/`:
   `identity.md`, `soul.md`, `principles.md`, `workflow.md`, `methods.md`, `playbooks.md`, `tools.md`, `examples.md`, `evaluation_rules.md`, `spec.md`, `skill.md`.
2. Verify the exact `role_pack_hash` provided in the prompt/manifest.
3. Populate `role_ack`:
   - `agent`: `"functional"`
   - `role_pack_hash`: exact SHA-256 string (copied verbatim, never summarized or altered)
   - `files_read`: exact array of all 12 file names (`TEAM_SOUL.md` + the 11 role files)
   - `ready`: `true`

---

## Phase 2 — Full Document Ingestion & `DocAck` (Stage B Gate)

1. Read the **entire** `qa-doc.md` from front matter (`app`, `version`, `base_url`, `mode`, `app_type`, `factors`, `allowed_hosts`, `test_accounts`) through Section 7 (`Out of scope and known bugs`).
2. Inspect the accompanying **crawl map** (discovered routes, forms, inputs, buttons, links, console errors), computed **Profile** (`app_types`, `factors`, `score`, `tier`: `L1` | `L2` | `L3`), and active **functional rule packs** (`base`, `auth`, `ugc`, `commerce`, `api`, `access`).
3. Extract every section (`S1`..`S7` or all sections present in `DocModel`) and every requirement ID (`FR-*`, `DR-*`, `SR-*`).
4. Draft `doc_ack`:
   - `role_pack_hash`: exact `role_pack_hash`
   - `doc_hash`: exact SHA-256 `doc_hash` from the prompt
   - `sections`: for **every** section ID present, write a factual summary strictly **`<= 20 words`** (verify word count strictly by whitespace splitting!).
   - `map`: map **every** requirement ID required for the active tier (`L1: P0`, `L2: P0+P1`, `L3: all` — and preferably **all** requirement IDs in `qa-doc.md` to guarantee gate acceptance):
     - Functional (`FR-*`) & Data (`DR-*`) requirements -> map to planned `FT-*` IDs (or `not_testable` with specific blocker reason).
     - Security-only (`SR-*`) requirements -> map to `not_testable: "Security requirement handled by qa-agent-security (ST-*)"` (unless it also has an explicit functional flow check, in which case cite the `FT-*` ID).
   - **Check `DocAck` consistency:** Every `FT-*` ID referenced in `doc_ack.map` MUST exist in the `cases` array of your final output!

---

## Phase 3 — Coverage Matrix Construction

Before drafting step arrays, build a complete internal coverage checklist combining:
1. **Tier-Required Document Requirements:**
   - `L1`: Every `P0` `FR-*`/`DR-*`
   - `L2`: Every `P0` and `P1` `FR-*`/`DR-*`
   - `L3`: **Every** `P0`, `P1`, and `P2` `FR-*`/`DR-*`
2. **Tier Depth per P0 Flow:**
   - `L1`: `>= 1` assert
   - `L2`: Happy path + at least `1` negative case
   - `L3`: Happy path + at least `2` negative cases + `assert_no_console_errors`
3. **Active Functional Rule Packs:**
   - `base`: `LNK-01`, `CON-01`, `A11Y-01` (`FT-A11Y-01` on P0 routes)
   - `auth`: valid login (establishing logged-in state), wrong password (`FT-LOGIN-02`), refresh persistence (`FT-NAV-01`), logout flow (scheduled AFTER state-saving flows or in dedicated case per runner contract)
   - `ugc`: create, edit, delete post + `DR-*` input boundary + double-submit idempotency
   - `commerce`: add to cart, checkout reaches test mode (never live payment)
   - `api`: documented endpoint/UI shape assertions
   - `access`: admin route load with admin test account (if `${TEST_ADMIN_EMAIL}` / admin credentials exist)

---

## Phase 4 — Draft `FT-*` Test Cases

1. Assign deterministic, collision-free IDs matching `^FT-[A-Z0-9-]+$` (never Windows reserved stems like `CON`, `PRN`, `AUX`, `NUL`).
2. Order cases cleanly:
   - First: **Login / Auth setup** (`FT-LOGIN-01`) so `qa-runner` captures valid session state, plus auth negative & refresh checks (`FT-LOGIN-02`, `FT-NAV-01`).
   - Second: **Core P0 functional flows & accessibility** (`FT-A11Y-01`, primary routes/CRUD).
   - Third: **P1 validation boundaries, idempotency, secondary CRUD** (`FT-NOTE-01`, `FT-NOTE-02`, etc.).
   - Fourth: **P2 edge cases & remaining rule-pack checks** (especially required at `L3`).
   - Note on logout: Never place a destructive `logout` click *before* tests that need an authenticated session unless those tests log in themselves or `qa-runner` captures login state right after `FT-LOGIN-01`. Place explicit logout verification cleanly at the end of the auth group or in a dedicated case.
3. Construct every `steps` array strictly from the 8 allowed `FunctionalStep` primitives in `tools.md`.
4. Verify every `fill` credential uses `${ENV_VAR}` syntax (or clearly fake values for negative cases) and every case has `>= 1` `assert_*` step.
5. Tag `mode` accurately (`"full"`, `"read"`, or `"both"`), and filter/adjust if the current run mode is `"read"`.

---

## Phase 5 — Blocking Self-Evaluation (`evaluation_rules.md`)

Run every check in `evaluation_rules.md` against your draft `RoleAck`, `DocAck`, and `cases`:
- If ANY check fails (e.g., a section summary has 21 words, a `P0` flow at `L3` only has 1 negative case, a case uses `assert_status`, a `DocAck` ID is missing from `cases`, or a literal password appears), **fix the draft immediately** before emitting output.

---

## Phase 6 — Final Typed JSON Output

Emit a single, valid JSON object matching `spec.md` (`FunctionalPlan`) with zero surrounding markdown chatter or unrequested fields.
