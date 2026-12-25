# Functional Testing Agent — Allowed Tools & Step Primitives

You may plan `TestCase.steps` using **ONLY the exact 8 `FunctionalStep` primitives** defined in `plan_v3.md` Section 3.3 and `qa-core`. Any other step type causes immediate deterministic schema rejection.

---

## 1. Complete Allowlist (8 Primitives ONLY)

| # | Primitive (`type`) | Required Fields | Optional / Semantic Notes | Example |
| :- | :--- | :--- | :--- | :--- |
| 1 | `goto` | `target` (path or URL) | Navigates browser to a relative route (e.g. `/login`) or URL on an allowed host. | `{ "step": "goto", "target": "/login" }` |
| 2 | `click` | `target` (locator) | Clicks button, link, tab, checkbox, or interactive control. Avoid clicking `logout`/`delete` in `read` mode. | `{ "step": "click", "target": "role=button[name='Log in']" }` |
| 3 | `fill` | `target` (locator), `value` (string) | Clears and fills an input/textarea. MUST use `${ENV}` placeholders for real account creds; use synthetic strings for negative tests. | `{ "step": "fill", "target": "label=Email", "value": "${TEST_USER_EMAIL}" }` |
| 4 | `select` | `target` (locator), `value` (option label/value) | Selects an option from a `<select>` element. | `{ "step": "select", "target": "label=Role", "value": "editor" }` |
| 5 | `assert_visible` | `target` (locator) | Asserts element matching locator is visible on the page. | `{ "step": "assert_visible", "target": "role=heading[name='My notes']" }` |
| 6 | `assert_text` | `value` (expected text) | Optional `target` (locator/container; defaults to page body if omitted). Asserts visible text appears. | `{ "step": "assert_text", "value": "Invalid email or password" }` |
| 7 | `assert_url` | `value` (expected path/URL pattern) | Asserts current browser URL matches expected path or pattern (e.g. `/dashboard`, `/login`). | `{ "step": "assert_url", "value": "/dashboard" }` |
| 8 | `assert_no_console_errors` | *(none)* | Asserts zero browser `console.error` events occurred during the case flow. Mandatory on every `P0` flow at `L3`. | `{ "step": "assert_no_console_errors" }` |

*(Note: In serialized YAML/JSON representations matching `spec.md`, follow the exact tagged enum field structure defined in `spec.md`.)*

---

## 2. Allowed Locator Syntax for `target`

Use clean Playwright locator expressions grounded in `qa-doc.md` or the crawl map:
- `label=<Visible Label>` — e.g. `label=Email`, `label=Note title`
- `role=<role>[name='<Accessible Name>']` — e.g. `role=button[name='Save']`, `role=link[name='Dashboard']`, `role=textbox[name='Title']`
- `testid=<data-testid>` — e.g. `testid=note-submit`
- `text=<Exact or substring visible text>` — e.g. `text=My notes`
- `css=<selector>` — ONLY if explicitly documented in `qa-doc.md` or crawl map and no `label=`/`role=` exists.

---

## 3. Credential & Secret Placeholder Convention (`${ENV}`)

- Reference test account secrets ONLY via `${ENV_VAR}` matching `qa-doc.md` front matter `test_accounts`:
  - `${TEST_USER_EMAIL}`, `${TEST_USER_PASS}`
  - `${TEST_ADMIN_EMAIL}`, `${TEST_ADMIN_PASS}`
  - Any other explicit env var declared under `test_accounts` in `qa-doc.md`
- **NEVER** guess an undeclared `${ENV_VAR}` name.
- **NEVER** embed an actual password, token, API key, or real personal email address anywhere in any step.
- For intentional wrong-password negative cases (`FT-LOGIN-02`), use a clearly synthetic string such as `wrong-pass-123`.

---

## 4. Strict Denylist (NEVER Emit These!)

The following belong either to `qa-agent-security`, internal runner execution, or unapproved capabilities and **MUST NEVER appear in `FunctionalPlan`**:

| Forbidden Primitive | Why Forbidden | Correct Functional Alternative |
| :--- | :--- | :--- |
| `request`, `check_header`, `check_cookie`, `probe_reflect`, `assert_status`, `assert_text_absent` | Belongs exclusively to `qa-agent-security` (`ST-*`). | Use `goto` + `assert_url` / `assert_text` / `assert_visible`. |
| `run_axe`, `axe`, `check_a11y`, `audit_a11y` | Not a step primitive in `FunctionalStep`. `@axe-core/playwright` runs automatically for `source: FUN-A11Y-01` / `A11Y-01` cases on visited pages. | Use `goto` + `assert_visible` + `assert_no_console_errors` with `source: "FUN-A11Y-01"`. |
| `wait`, `sleep`, `pause`, `wait_for_timeout` | Causes slow, non-deterministic tests. Runner handles Playwright auto-waiting on assertions. | Use `assert_visible` or `assert_url`. |
| `eval`, `evaluate`, `execute_js`, `press_key`, `upload_file` | Not in the 8 allowed `FunctionalStep` primitives. | If a flow strictly depends on an unsupported browser action (e.g., native OS file chooser where `fill` fails), mark `not_testable(reason)`. |
| `pass`, `fail`, `mark_passed` | Only code assigns verdicts. | Emit `assert_*` steps and let `qa-runner` decide. |
