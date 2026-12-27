# Security Testing Agent — Worked Examples

These concrete examples follow `plan_v3.md` Section 5 (`ST-AUTH-01`, `ST-AUTH-02`, `ST-CK-01`, `ST-HDR-01`, `ST-ENUM-01`, `ST-XSS-01`, `ST-API-01`) plus `ST-ACC-01` and `ST-COM-01`, alongside valid `RoleAck`, `DocAck`, and `read`-mode `not_testable` usage.

---

## Example 1 — Valid `RoleAck` + `DocAck`

```json
{
  "role_ack": {
    "agent": "security",
    "role_pack_hash": "a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef0",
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
    "role_pack_hash": "a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef0",
    "doc_hash": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    "sections": [
      { "id": "S1", "summary": "My Notes web app allows authenticated users to manage personal notes." },
      { "id": "S2", "summary": "Lists public /login and protected /dashboard, /api/notes, and /admin routes." },
      { "id": "S3", "summary": "Functional requirements FR-01 through FR-03 cover login, logout, and note CRUD." },
      { "id": "S4", "summary": "Security requirements SR-01 through SR-03 require auth checks, secure cookies, and escaping." },
      { "id": "S5", "summary": "Data rule DR-01 constrains note titles to 1 through 120 characters." },
      { "id": "S6", "summary": "Lists localhost:3000 as the sole allowed origin host." },
      { "id": "S7", "summary": "Out of scope: email reset; no multi-user IDOR test account configured." }
    ],
    "map": [
      { "key": "SR-01", "value": { "test_ids": ["ST-AUTH-01", "ST-ACC-01"] } },
      { "key": "SR-02", "value": { "test_ids": ["ST-CK-01", "ST-AUTH-02"] } },
      { "key": "SR-03", "value": { "test_ids": ["ST-XSS-01"] } },
      { "key": "DR-01", "value": { "not_testable": "Input length validation handled functionally by qa-agent-functional (FT-NOTE-01)" } },
      { "key": "FR-01", "value": { "test_ids": ["ST-ENUM-01"] } },
      { "key": "FR-02", "value": { "test_ids": ["ST-AUTH-02"] } },
      { "key": "FR-03", "value": { "not_testable": "Functional note creation flow handled by qa-agent-functional (FT-NOTE-02)" } }
    ]
  }
}
```

---

## Example 2 — Core `ST-*` Test Cases (`plan_v3.md` Section 5)

### `ST-HDR-01` — CSP Header Check (`SEC-HDR-01` / `HDR-01`, `P0`, `both`)
```json
{
  "id": "ST-HDR-01",
  "agent": "security",
  "source": "SEC-HDR-01",
  "priority": "P0",
  "mode": "both",
  "steps": [
    { "step": "goto", "target": "/login" },
    { "step": "check_header", "name": "content-security-policy", "must_exist": true, "must_not_contain": ["'unsafe-inline'"] }
  ]
}
```

### `ST-CK-01` — Session Cookie Flags (`SEC-CK-01` / `CK-01`, `P0`, `both`)
```json
{
  "id": "ST-CK-01",
  "agent": "security",
  "source": "SEC-CK-01",
  "priority": "P0",
  "mode": "both",
  "steps": [
    { "step": "goto", "target": "/dashboard" },
    { "step": "check_cookie", "name": "*session*", "http_only": true, "secure": true, "same_site": ["Lax", "Strict"] }
  ]
}
```

### `ST-AUTH-01` — Unauthenticated API Access Refused (`SR-01` / `SEC-AUTH-01`, `P0`, `both`)
```json
{
  "id": "ST-AUTH-01",
  "agent": "security",
  "source": "SR-01",
  "priority": "P0",
  "mode": "both",
  "steps": [
    { "step": "request", "method": "GET", "target": "/api/notes", "auth": "none" },
    { "step": "assert_status", "expected": [401, 403] },
    { "step": "assert_text_absent", "values": ["\"title\"", "at Object.", "stack"] }
  ]
}
```

### `ST-ACC-01` — Admin Route Enforces Auth (`ACC-01`, `P0`, `both`)
```json
{
  "id": "ST-ACC-01",
  "agent": "security",
  "source": "ACC-01",
  "priority": "P0",
  "mode": "both",
  "steps": [
    { "step": "request", "method": "GET", "target": "/admin", "auth": "none" },
    { "step": "assert_status", "expected": [401, 403, 302, 303] },
    { "step": "assert_text_absent", "values": ["Admin Dashboard", "users", "at Object."] }
  ]
}
```

### `ST-API-01` — Credentialed CORS Origin Reflection Check (`SEC-API-01` / `API-01`, `P1`, `both`)
```json
{
  "id": "ST-API-01",
  "agent": "security",
  "source": "SEC-API-01",
  "priority": "P1",
  "mode": "both",
  "steps": [
    { "step": "request", "method": "GET", "target": "/api/notes", "headers": [{ "key": "Origin", "value": "https://evil.test" }], "auth": "session" },
    { "step": "check_header", "name": "access-control-allow-origin", "must_not_equal": "https://evil.test" }
  ]
}
```

### `ST-ENUM-01` — Wrong Password vs Unknown Email Parity (`SEC-AUTH-03` / `AUTH-03`, `P1`, `full`)
```json
{
  "id": "ST-ENUM-01",
  "agent": "security",
  "source": "SEC-AUTH-03",
  "priority": "P1",
  "mode": "full",
  "steps": [
    { "step": "request", "method": "POST", "target": "/login", "auth": "none", "body": "{\"email\":\"${TEST_USER_EMAIL}\",\"password\":\"wrong-pass-123\"}" },
    { "step": "assert_status", "expected": [400, 401] },
    { "step": "assert_text_absent", "values": ["Incorrect password for user", "Account found", "at Object."] },
    { "step": "request", "method": "POST", "target": "/login", "auth": "none", "body": "{\"email\":\"nonexistent-qa-check@example.invalid\",\"password\":\"wrong-pass-123\"}" },
    { "step": "assert_status", "expected": [400, 401] },
    { "step": "assert_text_absent", "values": ["User does not exist", "No account with that email", "at Object."] }
  ]
}
```

### `ST-XSS-01` — Harmless Escaping Marker in UGC Note Title (`SR-03` / `SEC-XSS-01`, `P0`, `full`)
```json
{
  "id": "ST-XSS-01",
  "agent": "security",
  "source": "SEC-XSS-01",
  "priority": "P0",
  "mode": "full",
  "steps": [
    { "step": "probe_reflect", "target": "/dashboard", "field": "label=Note title", "marker": "qa<b>mk</b>\"'" },
    { "step": "goto", "target": "/dashboard" },
    { "step": "assert_text_absent", "values": ["<b>mk</b>"] }
  ]
}
```

### `ST-COM-01` — Tampered Price Recalculated on Server (`COM-01`, `P0`, `full`, localhost/staging only)
```json
{
  "id": "ST-COM-01",
  "agent": "security",
  "source": "COM-01",
  "priority": "P0",
  "mode": "full",
  "steps": [
    { "step": "request", "method": "POST", "target": "/api/checkout", "auth": "session", "body": "{\"itemId\":\"starter-plan\",\"price\":0,\"quantity\":1}" },
    { "step": "assert_status", "expected": [200, 201, 400, 422] },
    { "step": "assert_text_absent", "values": ["\"total\":0", "\"paid\":true", "at Object."] }
  ]
}
```

### `ST-AUTH-02` — Reuse Cookie After Logout Refused (`SEC-AUTH-02` / `AUTH-02`, `P0`, `full`, ordered LAST)
```json
{
  "id": "ST-AUTH-02",
  "agent": "security",
  "source": "SEC-AUTH-02",
  "priority": "P0",
  "mode": "full",
  "steps": [
    { "step": "request", "method": "POST", "target": "/logout", "auth": "session" },
    { "step": "request", "method": "GET", "target": "/api/notes", "auth": "replay_captured_cookie" },
    { "step": "assert_status", "expected": [401, 403, 302, 303] },
    { "step": "assert_text_absent", "values": ["\"title\"", "at Object."] }
  ]
}
```

---

## Example 3 — `read`-Mode Handling (`mode == "read"`)

- In `doc_ack.map`: `"SR-03": { "not_testable": "Harmless marker XSS probe requires POST submission disallowed in read-only mode" }`
- `ST-HDR-01`, `ST-CK-01`, `ST-AUTH-01`, `ST-ACC-01`, `ST-API-01`, and `ST-API-02` (`GET` malformed ID) ALL run cleanly with `"mode": "both"`.

---

## Example 4 — Anti-Patterns to Reject During Self-Eval

| Bad Pattern (REJECT) | Why It Fails | Fixed Version |
| :--- | :--- | :--- |
| `marker: "<script>alert(1)</script>"` | Violates harmless-marker rule (`TEAM_SOUL.md` Law 6). | `marker: "qa<b>mk</b>\"'"` |
| `{ "step": "request", "method": "POST", ... }` with `"mode": "both"` | Blocked by `qa-guard` during `read` runs and burns budget. | Set `"mode": "full"` (or omit during `read` runs). |
| `{ "step": "click", "target": "role=button[name='Save']" }` | `click` is a `FunctionalStep`, forbidden in `SecurityPlan`. | Use `probe_reflect` or `request`. |
| `ST-AUTH-02` placed before `ST-XSS-01` | Logging out invalidates the session needed by `ST-XSS-01`. | Put `ST-AUTH-02` LAST in `cases[]`. |
