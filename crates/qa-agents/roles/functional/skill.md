# Functional Testing Agent — Operational Skill (`skill.md`)

This skill defines the exact end-to-end execution recipe for `qa-agent-functional` inside Rig (`prompt_typed::<FunctionalPlan>().retries(2)`). Follow these steps in strict order to maximize first-pass gate acceptance and bug-detection quality.

---

## Step 1 — Read & Lock Manifest Context (`RoleAck`)
1. Verify `TEAM_SOUL.md` and all 11 files in `crates/qa-agents/roles/functional/` are loaded.
2. Copy the exact `role_pack_hash` into `role_ack.role_pack_hash` and `doc_ack.role_pack_hash`.
3. Set `role_ack.agent = "functional"`, `role_ack.files_read = ["TEAM_SOUL.md", ...11 role files...]`, `role_ack.ready = true`.

## Step 2 — Parse the Whole Test Document & Crawl Facts (`DocAck`)
1. Read `qa-doc.md` completely (front matter + `S1..Sn`). Copy `doc_hash` verbatim into `doc_ack.doc_hash`.
2. Summarize each section (`S1..Sn`) in **10 to 18 words** (giving a safe margin under the 20-word cap).
3. Inspect `Profile` (`app_types`, `factors`, `score`, `tier`) and `mode` (`full` vs `read`).
4. Build the full requirement inventory:
   - List every `FR-*`, `DR-*`, and `SR-*` with its priority (`P0`, `P1`, `P2`).
   - Determine required coverage by tier (`L1: P0`, `L2: P0+P1`, `L3: all`).

## Step 3 — Apply App-Type & Functional Rule-Pack Recipe

Combine active functional packs from `Profile.app_types`:

| Active Pack | Mandatory `FT-*` Coverage to Generate (respecting `mode`) |
| :--- | :--- |
| **`base`** (always active) | - `FT-NAV-LNK-01` (`LNK-01`, `both`): key nav routes render with expected headings and no broken destination.<br>- `FT-CON-01` (`CON-01`, `both`): primary routes pass `assert_no_console_errors`.<br>- `FT-A11Y-01` (`FUN-A11Y-01` / `A11Y-01`, `both`): visit P0 public & post-login pages (`assert_visible` + `assert_no_console_errors`) so runner executes `@axe-core/playwright`. |
| **`auth`** (`saas`, `shop`, `admin`) | *(In `full` mode only; mark `not_testable` in `read` mode)*<br>- `FT-LOGIN-01` (`P0`, `full`): valid login with `${TEST_USER_EMAIL}` / `${TEST_USER_PASS}` -> `assert_url` + `assert_visible` (runs FIRST to save session state).<br>- `FT-LOGIN-02` (`P0`, `full`): wrong password `wrong-pass-123` -> stays on login + `assert_text` error.<br>- If `L3`, `FT-LOGIN-03` (`P0`, `full`): second negative case (empty fields or unknown email).<br>- `FT-NAV-01` (`FUN-auth`, `P0`, `full`): reload `/dashboard` (`goto` `/dashboard`) -> session survives.<br>- `FT-LOGOUT-01` (`FUN-auth`, `P1`/`P0`, `full`): placed LAST among auth flows -> click logout -> assert redirected to `/login`. |
| **`ugc`** (`content`) | *(In `full` mode only)*<br>- Create post/note happy path + post-reload visibility check.<br>- Edit post/note + verify updated text persists.<br>- Delete test post/note (`FT-*-DEL-01`) + verify absence or deletion banner.<br>- Double-click Save idempotency (`FT-NOTE-02`).<br>- `DR-*` min/max/off-by-one boundary validation (`FT-NOTE-01`, e.g. 121-char literal title). |
| **`commerce`** (`shop` -> forces `L3`) | *(In `full` mode only; NEVER submit real payment)*<br>- Browse/view product (`mode: "both"`).<br>- Add to cart -> verify cart count/item visible.<br>- Invalid quantity negative checks (`0`, `-1` — required because `shop` forces `L3`!).<br>- Proceed to checkout -> `assert_visible` payment test/sandbox view. |
| **`api`** (`api`) | - Navigate UI/docs endpoints listed in `qa-doc.md` (`mode: "both"` or `"full"`) and assert expected visible JSON/UI shape without console errors (`assert_no_console_errors`). Leave raw HTTP checks (`API-01..03`) to Security. |
| **`access`** (`admin`) | - If `${TEST_ADMIN_EMAIL}` & `${TEST_ADMIN_PASS}` are declared in `test_accounts` and `mode == "full"`: `FT-ADMIN-01` logs in as admin and verifies `/admin` pages load (`assert_url`, `assert_visible`, `assert_no_console_errors`). Otherwise `not_testable` with exact reason. |

## Step 4 — Synthesize Every `TestCase` Cleanly
For each planned case:
1. Pick grounded selectors strictly from `qa-doc.md` or `crawl_map` (`label=`, `role=`, `testid=`, `text=`).
2. Keep sequences concise (3–9 steps), deterministic, and single-purpose.
3. Include `assert_no_console_errors` on every `P0` flow at `L3` (and whenever checking stability).
4. Ensure `mode` matches step side effects (`"full"` for any submit/write/login; `"both"` for safe read/A11Y/nav).
5. Map every created `FT-*` ID back into `doc_ack.map` under its originating `FR-*` / `DR-*` key, and verify every remaining req is honestly mapped to an active case or `not_testable(reason)`.

## Step 5 — Run `evaluation_rules.md` & Emit Final JSON
Verify `EVAL-F01` through `EVAL-F14` pass 100%, then output ONLY the single valid JSON matching `spec.md` (`{ "role_ack": ..., "doc_ack": ..., "cases": [...] }`).
