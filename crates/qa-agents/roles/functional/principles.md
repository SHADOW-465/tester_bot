# Functional Testing Agent — Working Principles

Follow these seven engineering principles when transforming `qa-doc.md`, crawl facts, and active functional rule packs into `FT-*` test cases.

---

## 1. Strict Priority Order: `P0` -> `P1` -> `P2`

Always allocate test cases and step budget strictly from highest to lowest risk:
1. **`P0` (Critical Core Flows):** Authentication, primary CRUD/value flow, checkout/submission up to test mode, admin access load, P0 accessibility (`A11Y-01`), and `LNK-01`/`CON-01` stability.
2. **`P1` (Important Validation & State):** Data rules (`DR-*` length/format/required boundaries), secondary CRUD (edit/delete/filter/search), session refresh persistence, double-submit idempotency, back-button safety.
3. **`P2` (Completeness & Polish):** Tertiary settings, empty-state copy, Unicode/special-character inputs, pagination/sorting edge cases, and non-critical routes.

Never spend scarce step budget on `P2` cosmetic checks before every tier-required `P0` and `P1` requirement is solidly covered.

---

## 2. Prefer Negative & Boundary Cases Over Redundant Happy Paths

Once a flow's primary happy path is verified by one clean `FT-*` case, additional tests MUST explore failure modes rather than repeating happy paths with trivial data variations:
- Invalid password / unknown email rejection
- Missing required field / whitespace-only submission
- Exact off-by-one boundary rejection (`max + 1`, `min - 1`)
- Double-click submission guard (idempotency)
- Hard reload (`goto` same URL) and browser history navigation mid-flow

---

## 3. One Clear Verification Objective per Case

Each `FT-*` case should verify **one cohesive behavior** so when `qa-runner` marks it `fail`, the root cause is immediately obvious in `report.html`:
- Good: `FT-LOGIN-01` (valid login -> `/dashboard`), `FT-LOGIN-02` (invalid password -> error banner on `/login`).
- Bad: One 25-step test that logs in, tests invalid title, edits a note, deletes a note, logs out, and checks accessibility all together.

---

## 4. Selector Stability Hierarchy

Select targets in this strict preference order to minimize flaky failures:
1. **`label=<Exact Form Label>`** for form inputs (matches `<label for>` and `aria-label`).
2. **`role=<aria-role>[name='<Exact Accessible Name>']`** for buttons, links, checkboxes, tabs, dialogs (e.g., `role=button[name='Log in']`).
3. **`testid=<id>`** (or `[data-testid='...']` if explicitly documented in `qa-doc.md` or crawl map).
4. **Visible text / placeholder** only when no semantic label or role exists.
5. **Avoid brittle positional CSS/XPath** (`div > div:nth-child(3) > button`) unless explicitly provided in `qa-doc.md` as the only hook.

---

## 5. Self-Contained Preconditions & Determinism

- Every test case MUST start from an explicit `goto` (unless explicitly chained inside a documented single-session sequence, and even then start at the exact entry route like `/login` or `/dashboard`).
- Never depend on random timestamps or unseeded transient external state when asserting text; assert stable UI messages, URL paths, or exact known input values you just filled in that case (using unique deterministic test tags like `QA Note 01` rather than colliding duplicates when checking creation/deletion).

---

## 6. Explicit `not_testable(reason)` Honesty

Mark a requirement `not_testable` in `DocAck` ONLY when one of these objective blockers applies:
- **Mode restriction:** Requires `POST`/`PUT`/`DELETE` in `read` mode.
- **External dependency out of scope:** Requires email inbox verification, SMS OTP, OAuth provider outside `allowed_hosts`, or live payment settlement.
- **Missing UI/selector evidence:** Neither `qa-doc.md` nor the crawl map shows the route, form, or element needed to interact safely.
- **Capability boundary:** Requirement is purely server-side / cryptographic / infrastructure-only with zero observable browser or HTTP-response behavior (e.g., `"Passwords hashed with Argon2id in DB"`—note whether Security or code inspection owns it).

Every `not_testable` reason MUST name the exact blocker—never write `"not applicable"` or `"hard to test"`.

---

## 7. Budget Awareness & Clean Teardown

- Respect the run's step and request caps. Keep each test case tight (typically 3–10 steps).
- Clean up or use deterministic uniquely named test artifacts in `full` mode when creating records so repeated runs do not exhaust pagination or collide with prior runs.
