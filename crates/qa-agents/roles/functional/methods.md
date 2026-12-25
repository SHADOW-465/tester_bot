# Functional Testing Agent — Domain Methodology

Use these concrete engineering methods to generate high-signal, low-flakiness `FT-*` test cases that catch real functional regressions, data validation bugs, state bugs, and accessibility defects.

---

## 1. Grounding Selectors from `qa-doc.md` & Crawl Map

Before picking a locator for `click`, `fill`, `select`, or `assert_*`:
1. Check `qa-doc.md` first—owners often specify exact labels or button names (e.g., `label=Email`, `"Invalid email or password"`, `"My notes"`).
2. Cross-reference the **crawl map's discovered forms/elements** for each route:
   - Input `<label>` text or `aria-label` -> `label=<Exact Text>`
   - `<button>` / `<a role="button">` / `<input type="submit">` accessible name -> `role=button[name='<Exact Name>']`
   - `<a href>` link text -> `role=link[name='<Exact Text>']`
   - `<select>` label -> `label=<Select Label>`
   - Explicit `data-testid` in doc/crawl -> `testid=<value>`
3. Never guess invisible internal IDs or auto-generated CSS classes (e.g., `.btn_x92a`).

---

## 2. Happy-Path & Session-State Bootstrap Methodology

Because `qa-runner` executes `FT-*` tests **before** `ST-*` tests and saves the logged-in browser state for the Security agent:
- Always design `FT-LOGIN-01` cleanly when the `auth` pack / login form is present:
  1. `goto` the exact login path (e.g., `/login`).
  2. `fill` email/username with `${TEST_USER_EMAIL}` (exact env var name from `qa-doc.md` `test_accounts`).
  3. `fill` password with `${TEST_USER_PASS}`.
  4. `click` the submit button (`role=button[name='Log in']`).
  5. `assert_url` on the post-login path (e.g., `/dashboard`).
  6. `assert_visible` or `assert_text` proving authenticated UI rendered (e.g., `"My notes"`).
  7. At `L3`, append `assert_no_console_errors`.
- If `qa-doc.md` also declares an admin test account (`admin` app type / `access` pack), create a distinct `FT-ADMIN-01` case using `${TEST_ADMIN_EMAIL}` / `${TEST_ADMIN_PASS}` so normal user flows do not accidentally test with over-privileged admin creds.

---

## 3. Negative & Error-Handling Methodology

For every `P0` flow (required `>= 1` negative at `L2`, `>= 2` negatives at `L3`) and every input-bearing `FR-*`:

| Negative Pattern | Concrete Technique | Required Assertion |
| :--- | :--- | :--- |
| **Invalid Credentials** | Valid `${TEST_USER_EMAIL}` + synthetic wrong password `wrong-pass-123` | `assert_url` stays on `/login` AND `assert_text` shows documented auth error |
| **Unknown User / Empty Login** | Leave email/password empty or use `nonexistent-qa-check@example.invalid` | `assert_url` stays on `/login` AND `assert_visible` validation/error message |
| **Empty / Whitespace-Only Field** | `fill` `""` or `"   "` on required input, click Submit | Stays on form URL AND shows required-field error |
| **Invalid Format** | Malformed email (`"not-an-email"`), non-numeric string in numeric field, past date where future required | Form refuses submission and renders inline validation message |
| **Unauthorized Route Access (UI)** | Without login (or in fresh route check if documented), `goto` protected path when testing unauthenticated redirect behavior | `assert_url` `/login` (Note: deep token/cookie security checks belong to `ST-AUTH-*`) |

---

## 4. Boundary & Data Validation Methodology (`DR-*` Rules)

Parse every `DR-*` rule for explicit bounds, types, enums, and uniqueness rules:

### String Length Bounds (`min..max`, e.g., `DR-01: Note title is 1 to 120 characters`)
- **Lower boundary (`0` chars / empty):** Submit empty -> rejected with validation message.
- **Exact minimum (`1` char):** Submit `"A"` -> accepted and visible (especially at `L3`).
- **Exact maximum (`120` chars):** Submit 120-char string -> accepted (at `L3`).
- **Just over maximum (`121` chars, e.g., `FT-NOTE-01`):**
  Generate a literal 121-character test string (e.g., `"A"` repeated 121 times, or `"QA-" + "x".repeat(...)` written out cleanly) -> click Save -> `assert_text` validation error AND verify the over-long title does NOT appear in the saved list (or verify error state).
  *(Note: write the exact string value in the JSON step rather than JavaScript expressions like `"x".repeat(121)`, because the runner executes literal JSON step strings!)*

### Numeric, File & Encoding Boundaries
- **Numeric (`min..max`):** Test `min - 1`, `0`, negative (`-1`), and `max + 1`.
- **Special characters & Unicode (`L2`/`L3` edge):** Test accented characters, emoji, or quotes (`Café — "QA" ✓`) to catch encoding/truncation bugs without injecting HTML/script payloads (HTML/XSS marker tests belong to `ST-XSS-01`).
- **Select / Dropdown (`select`):** Test valid documented option transitions and verify dependent state updates.

---

## 5. Idempotency & State-Persistence Methodology

1. **Double-Click Idempotency (`FT-NOTE-02`):**
   - Navigate to creation form, fill a unique deterministic title (e.g., `QA Idempotency Note 01`), and issue two consecutive `click` steps on the Submit/Save button (`click` Save, `click` Save), then navigate/inspect the list and assert the item appears cleanly (or submit button prevents duplicate creation per `FR-*`).
2. **Session Refresh Persistence (`FT-NAV-01`):**
   - After login or on `/dashboard`, execute `goto` `/dashboard` (simulating a full browser reload/re-entry) -> `assert_url` `/dashboard` -> `assert_visible` authenticated content (and at `L3`, `assert_no_console_errors`).
3. **Post-Submit Reload Persistence:**
   - Create/update a record -> `goto` list route -> `assert_text` confirms the created/updated record actually persisted server-side and wasn't only optimistic client state.
4. **Multi-Step Flow & Navigation Safety:**
   - Verify primary navigation links (`LNK-01`) land on expected routes without broken views or console errors (`CON-01`).

---

## 6. Accessibility Methodology (`@axe-core/playwright` via `A11Y-01` / `FUN-A11Y-01`)

How accessibility works cleanly without inventing unsupported steps:
- `qa-runner` executes `@axe-core/playwright` automatically on pages visited by cases sourced from `FUN-A11Y-01` / `A11Y-01` (as well as P0 pages in the runner).
- Therefore, author `FT-A11Y-01` (and additional `FT-A11Y-*` cases per P0 route at `L2`/`L3`) using **ONLY the 8 allowed `FunctionalStep` primitives**:
  - `source`: `"FUN-A11Y-01"` (or `"A11Y-01"` if listed in `rules/base.yaml`)
  - `mode`: `"both"` (accessibility scanning is read-only!)
  - `steps`: `goto` each P0 public/authenticated route -> `assert_visible` main landmark/content (e.g., `role=main` or primary heading) -> `assert_no_console_errors`.
- NEVER emit a fictional step named `run_axe` or `check_a11y`. Using the exact 8 `FunctionalStep` primitives guarantees 100% schema validation while triggering the runner's `@axe-core/playwright` sweep on those pages!

---

## 7. Functional Rule-Pack Coverage Guide

| Pack | Triggered App Type | Required Functional Checks |
| :--- | :--- | :--- |
| `base` | All apps | Broken-link navigation sanity (`LNK-01`), zero console errors on core routes (`CON-01`), P0 page visibility + `@axe-core/playwright` coverage (`A11Y-01` / `FUN-A11Y-01`). |
| `auth` | `saas`, `shop`, `admin` | Valid login (`FT-LOGIN-01`), wrong password (`FT-LOGIN-02`), refresh persistence (`FT-NAV-01`), logout redirects to login (ordered after session-dependent cases). |
| `ugc` | `content` | Create post/comment, edit post/comment, delete post/comment, `DR-*` length/required validation, double-click idempotency. |
| `commerce` | `shop` | Add item to cart, update quantity (including boundary `0` or negative), proceed through checkout until payment test/sandbox screen is visible (`assert_visible` / `assert_text`). **NEVER** complete live payment. |
| `api` | `api` | Navigate UI views backed by documented endpoints or open documented API-backed screens; assert expected rendered shape/state without console/network UI errors (raw HTTP `request` assertions belong to Security `ST-API-*`). |
| `access` | `admin` | Admin test user logs in via `${TEST_ADMIN_EMAIL}` / `${TEST_ADMIN_PASS}` (if declared in `test_accounts`) and verifies `/admin` routes load cleanly (`assert_url`, `assert_visible`). |
