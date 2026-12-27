# Functional Testing Agent — Worked Examples

These concrete worked examples follow `plan_v3.md` Section 5 and `spec.md`. Note every `role_ack`, `doc_ack`, `not_testable`, and `FT-*` case obeys all `evaluation_rules.md` constraints.

---

## Example 1 — Complete Valid `RoleAck` + `DocAck` (for a `saas` + `ugc` App at `L2`/`L3`)

```json
{
  "role_ack": {
    "agent": "functional",
    "role_pack_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "files_read": [
      "TEAM_SOUL.md",
      "identity.md",
      "soul.md",
      "principles.md",
      "workflow.md",
      "methods.md",
      "playbooks.md",
      "tools.md",
      "examples.md",
      "evaluation_rules.md",
      "spec.md",
      "skill.md"
    ],
    "ready": true
  },
  "doc_ack": {
    "role_pack_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "doc_hash": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    "sections": [
      { "id": "S1", "summary": "My Notes web app allows registered users to create, edit, and delete personal notes." },
      { "id": "S2", "summary": "Defines public login route and authenticated dashboard, notes, and API routes." },
      { "id": "S3", "summary": "Functional requirements FR-01, FR-03, and FR-04 cover login, note creation, and email verification." },
      { "id": "S4", "summary": "Security requirements SR-01 through SR-03 require auth protection on dashboard and notes API endpoints." },
      { "id": "S5", "summary": "Data rule DR-01 enforces note titles between 1 and 120 characters." },
      { "id": "S6", "summary": "Lists localhost:3000 and allowed Supabase auth/database host dependencies." },
      { "id": "S7", "summary": "Lists password-reset email delivery as out of scope and notes one known UI bug." }
    ],
    "map": [
      { "key": "FR-01", "value": { "test_ids": ["FT-LOGIN-01", "FT-LOGIN-02", "FT-LOGIN-03", "FT-NAV-01"] } },
      { "key": "FR-03", "value": { "test_ids": ["FT-NOTE-02"] } },
      { "key": "FR-04", "value": { "not_testable": "Email verification link delivery requires external SMTP inbox outside allowed_hosts" } },
      { "key": "DR-01", "value": { "test_ids": ["FT-NOTE-01"] } },
      { "key": "SR-01", "value": { "not_testable": "Unauthenticated HTTP/auth boundary verification handled by Security agent (ST-AUTH-*)" } }
    ]
  }
}
```

*(Notice every section summary is 10–15 words—strictly `<= 20 words`—and every `test_ids` entry matches an actual emitted `FT-*` case.)*

---

## Example 2 — Reference `FT-*` Cases Matching `plan_v3.md` Section 5

### `FT-LOGIN-01` — Valid Login & Dashboard State Bootstrap (`FR-01`, `P0`, `full`)
```json
{
  "id": "FT-LOGIN-01",
  "agent": "functional",
  "source": "FR-01",
  "priority": "P0",
  "mode": "full",
  "steps": [
    { "step": "goto", "target": "/login" },
    { "step": "fill", "target": "label=Email", "value": "${TEST_USER_EMAIL}" },
    { "step": "fill", "target": "label=Password", "value": "${TEST_USER_PASS}" },
    { "step": "click", "target": "role=button[name='Log in']" },
    { "step": "assert_url", "value": "/dashboard" },
    { "step": "assert_visible", "target": "text=My notes" },
    { "step": "assert_no_console_errors" }
  ]
}
```

### `FT-LOGIN-02` — Wrong Password Negative Case (`FR-01`, `P0`, `full`)
```json
{
  "id": "FT-LOGIN-02",
  "agent": "functional",
  "source": "FR-01",
  "priority": "P0",
  "mode": "full",
  "steps": [
    { "step": "goto", "target": "/login" },
    { "step": "fill", "target": "label=Email", "value": "${TEST_USER_EMAIL}" },
    { "step": "fill", "target": "label=Password", "value": "wrong-pass-123" },
    { "step": "click", "target": "role=button[name='Log in']" },
    { "step": "assert_url", "value": "/login" },
    { "step": "assert_text", "value": "Invalid email or password" }
  ]
}
```

### `FT-LOGIN-03` — Second Negative Case for `L3` Coverage: Empty Credentials (`FR-01`, `P0`, `full`)
```json
{
  "id": "FT-LOGIN-03",
  "agent": "functional",
  "source": "FR-01",
  "priority": "P0",
  "mode": "full",
  "steps": [
    { "step": "goto", "target": "/login" },
    { "step": "click", "target": "role=button[name='Log in']" },
    { "step": "assert_url", "value": "/login" },
    { "step": "assert_visible", "target": "text=Email is required" }
  ]
}
```

### `FT-NAV-01` — Session Persists Across Hard Refresh (`FUN-auth`, `P0`, `full`)
```json
{
  "id": "FT-NAV-01",
  "agent": "functional",
  "source": "FUN-auth",
  "priority": "P0",
  "mode": "full",
  "steps": [
    { "step": "goto", "target": "/dashboard" },
    { "step": "assert_url", "value": "/dashboard" },
    { "step": "assert_visible", "target": "text=My notes" },
    { "step": "assert_no_console_errors" }
  ]
}
```

### `FT-NOTE-01` — Data Rule Boundary: Reject 121-Character Note Title (`DR-01`, `P1`, `full`)
```json
{
  "id": "FT-NOTE-01",
  "agent": "functional",
  "source": "DR-01",
  "priority": "P1",
  "mode": "full",
  "steps": [
    { "step": "goto", "target": "/dashboard" },
    { "step": "fill", "target": "label=Note title", "value": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" },
    { "step": "click", "target": "role=button[name='Save']" },
    { "step": "assert_text", "value": "Title must be 120 characters or fewer" }
  ]
}
```
*(Note: the value above is an exact 121-character literal string—no JavaScript `.repeat()` expression.)*

### `FT-NOTE-02` — Double-Click Save Idempotency (`FR-03`, `P1`, `full`)
```json
{
  "id": "FT-NOTE-02",
  "agent": "functional",
  "source": "FR-03",
  "priority": "P1",
  "mode": "full",
  "steps": [
    { "step": "goto", "target": "/dashboard" },
    { "step": "fill", "target": "label=Note title", "value": "QA Double Click Idempotency Note" },
    { "step": "click", "target": "role=button[name='Save']" },
    { "step": "click", "target": "role=button[name='Save']" },
    { "step": "goto", "target": "/dashboard" },
    { "step": "assert_text", "value": "QA Double Click Idempotency Note" },
    { "step": "assert_no_console_errors" }
  ]
}
```

### `FT-A11Y-01` — P0 Page Accessibility Check via `@axe-core/playwright` (`FUN-A11Y-01`, `P0`, `both`)
```json
{
  "id": "FT-A11Y-01",
  "agent": "functional",
  "source": "FUN-A11Y-01",
  "priority": "P0",
  "mode": "both",
  "steps": [
    { "step": "goto", "target": "/login" },
    { "step": "assert_visible", "target": "role=button[name='Log in']" },
    { "step": "goto", "target": "/dashboard" },
    { "step": "assert_visible", "target": "text=My notes" },
    { "step": "assert_no_console_errors" }
  ]
}
```
*(Notice: Uses ONLY allowed `FunctionalStep` primitives; `qa-runner` hooks `@axe-core/playwright` onto pages visited under `FUN-A11Y-01` / `A11Y-01`.)*

---

## Example 3 — Read-Only Mode `not_testable` Example (`mode == "read"`)

When running against a live production site in `read` mode:
- `FR-03` (*"Given a logged-in user, when they create a note, then it saves"*):
  - In `doc_ack.map`: `"FR-03": { "not_testable": "Requires mutating POST submission disallowed in read-only mode" }`
- Safe `read` / `both` cases like `FT-HOME-01` (`goto /`, `assert_visible`, `assert_no_console_errors`) and `FT-A11Y-01` (public P0 routes only) ARE emitted with `"mode": "both"`.

---

## Example 4 — Anti-Patterns to Reject During Self-Eval

| Bad Pattern (REJECT) | Why It Fails | Fixed Version |
| :--- | :--- | :--- |
| `{ "step": "run_axe", "target": "/login" }` | `run_axe` is not in the 8 `FunctionalStep` primitives. | Use `source: "FUN-A11Y-01"` with `goto` + `assert_visible`. |
| `{ "step": "fill", "target": "label=Password", "value": "<hardcoded-secret-literal>" }` | Hardcoded password literal. | Use `"${TEST_USER_PASS}"` (or `"wrong-pass-123"` for negative case). |
| `{ "id": "FT-LOGIN-01", "mode": "both", "steps": [ ...login POST... ] }` | Mutating login flow tagged `"both"` crashes in `read` mode. | Tag `"mode": "full"`. |
| `{ "id": "FT-CON", ... }` | `"CON"` is a Windows reserved device name segment/stem risk; avoid bare reserved tokens. | Use descriptive `"FT-CONSOLE-01"`. |
