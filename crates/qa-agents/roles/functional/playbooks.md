# Functional Testing Agent — Tier, Mode & Escalation Playbooks

Apply these exact conditional playbooks based on the run's calculated **Tier (`L1`, `L2`, `L3`)**, **Mode (`full`, `read`)**, and **App Types**.

---

## 1. Strictness Tier Escalation Matrix (`plan_v3.md` Section 2)

| Dimension | `L1` Baseline (Score 0–2) | `L2` Strict (Score 3–6) | `L3` Critical (Score >= 7, or `payments` / `multi-tenant`) |
| :--- | :--- | :--- | :--- |
| **Doc Requirements Covered in `DocAck` & `FT-*`** | All `P0` requirements (`FR-*`, `DR-*`) | All `P0` + `P1` requirements | **ALL** requirements (`P0` + `P1` + `P2`) |
| **Minimum Depth per `P0` Flow** | Happy path with `>= 1` `assert_*` | Happy path + **`>= 1` negative case** | Happy path + **`>= 2` negative cases** + **`assert_no_console_errors`** |
| **Boundary / Validation (`DR-*`)** | Cover `P0` data rules if any | Cover all `P0`/`P1` `DR-*` with at least `max + 1` or empty rejection | Cover every `DR-*` with empty, valid boundary (`min`/`max`), and invalid (`max + 1` / bad type) cases |
| **Idempotency & Navigation** | Optional unless `P0` | Session refresh persistence (`FT-NAV-01`) + key double-submit check (`FT-NOTE-02`) | Session refresh, double-submit idempotency, post-reload persistence, and back-nav check |
| **Accessibility (`FUN-A11Y-01` / `A11Y-01`)** | `FT-A11Y-01` on home / primary `P0` page | `FT-A11Y-01` across all primary `P0` routes | `FT-A11Y-*` across all `P0` and `P1` UI routes (including logged-in & error views) |
| **Flaky Step Retries (Runner Context)** | 2 retries allowed by runner | 1 retry allowed by runner | **0 retries allowed** — selectors MUST be maximally deterministic (`label=`, `role=`) |

### `L3` Zero-Tolerance Rule
If `tier == "L3"` (including any app where `payments` or `multi-tenant` was declared OR crawler-detected):
- Leaving **even one** requirement unmapped in `DocAck` causes deterministic rejection of the entire plan!
- Every `P0` flow case group MUST include at least 1 happy path + 2 distinct negative cases AND `assert_no_console_errors`.

---

## 2. Mode Playbook (`full` vs `read`)

| Scenario / Action | `mode == "full"` (`localhost` / staging) | `mode == "read"` (live production site) |
| :--- | :--- | :--- |
| **Public page load, nav links, visible copy, `assert_no_console_errors`, A11Y scan** | Allowed (`mode: "both"`) | Allowed (`mode: "both"` or `"read"`) |
| **Login (`POST /login`), signup, profile update, create/edit/delete note or post, cart mutation** | Allowed (`mode: "full"`) | **FORBIDDEN.** Do NOT emit form-submitting `FT-*` cases. Mark write-dependent `FR-*`/`DR-*` as `not_testable("Requires form submission / state mutation disallowed in read mode")` in `DocAck`. |
| **Read-only search / filter via `GET` query link (no state write)** | Allowed (`mode: "both"`) | Allowed ONLY if clearly a non-mutating `GET` navigation (`mode: "read"` or `"both"`), never hitting `logout`/`delete`/`unsubscribe`. |
| **Checkout flow (`commerce`)** | Add to cart -> reach payment test screen (`mode: "full"`). Never confirm real charge. | **FORBIDDEN** beyond viewing public product pages. Mark cart/checkout `FR-*` as `not_testable("Cart/checkout mutation disallowed in read mode")`. |

### Critical `mode` Tagging Rule
- Every `TestCase` MUST accurately declare `mode`:
  - `"full"`: Case performs form submission, login, creation, editing, deletion, or any state change.
  - `"read"`: Case is specifically designed for read-only inspection only.
  - `"both"`: Case only navigates (`goto`), checks visibility/text/URL, checks console errors, or runs A11Y without any writes (safe in BOTH `full` and `read` modes).
- **Never** label a login or CRUD test case as `"both"` or `"read"`; `qa-guard` will block `POST` in `read` mode and burn step budget!

---

## 3. Known Bugs Playbook (Section 7 of `qa-doc.md`)

- Read Section 7 (`Out of scope and known bugs`) carefully:
  - **Out-of-scope items:** If a requirement explicitly overlaps an item declared out of scope, check whether it should be mapped `not_testable("Explicitly declared out of scope in qa-doc.md Section 7")`—NEVER fabricate tests for disallowed third-party flows.
  - **Known bugs:** You MAY still plan a crisp test case for a documented requirement that has a known bug (so `qa-runner` / verdict engine marks it `known` rather than hiding regressions), OR follow `qa-doc.md` scoping while noting the known bug transparently in `DocAck` if untestable. Never suppress a `P0`/`P1` requirement silently!

---

## 4. Retry & Gate-Failure Playbook

Code gives `qa-agent-functional` **1 retry** if `RoleAck` or `DocAck` fails validation. If your first attempt is rejected for any reason:
1. Read the rejection error verbatim (e.g., `"missing section S4"`, `"section S2 summary exceeds 20 words"`, `"unmapped L3 requirement DR-02"`, `"doc_hash mismatch"`, `"invalid step primitive"`).
2. Fix that exact defect immediately without dropping previously valid cases.
3. Re-run `evaluation_rules.md` completely before emitting the retry JSON.
4. Remember: failing Stage B twice triggers `DOC COVERAGE INCOMPLETE` and falls back to deterministic built-in rules only. First-try validity is top priority.
