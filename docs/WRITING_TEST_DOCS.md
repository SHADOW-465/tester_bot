# Writing Test Documents (`qa-doc.md`)

A **test document** (`qa-doc.md`) tells the Website QA & Safety Checker what your application does, which routes and requirements matter most, and what outside hosts or test accounts exist. Both the **Functional** and **Security** AI agents MUST read the entire document and return a verified `DocAck` before planning any test cases.

Copy [templates/qa-doc.md](../templates/qa-doc.md) to your project folder and validate it with `qa lint-doc` before running `qa run --doc qa-doc.md`.

---

## 1. Front Matter Reference (`--- ... ---`)

Every `qa-doc.md` MUST begin on line 1 with a YAML block enclosed by `---` lines. Unknown fields are rejected (`#[serde(deny_unknown_fields)]`).

| Field | Required | Valid Values / Format | Notes |
| :--- | :--- | :--- | :--- |
| `app` | Yes | Non-empty string (e.g. `My Notes`) | Human-readable application name. |
| `version` | Yes | Non-empty string (quote versions like `"1.10"`) | Quoted strings avoid YAML parsing `"1.10"` as float `1.1`. |
| `base_url` | Yes | Must start with `http://` or `https://` | Entry URL where crawling and tests start. |
| `mode` | Yes | `full` or `read` | `full` permits forms/writes on `localhost`/staging; `read` restricts traffic to `GET`/`HEAD`/`OPTIONS`. |
| `app_type` | Yes | Non-empty list (YAML list or comma-separated) from: `static`, `content`, `saas`, `shop`, `api`, `admin` | Multi-type supported; selects matching rule packs (`base`, `ugc`, `auth`, `commerce`, `api`, `access`). |
| `factors` | Optional | List from: `login`, `pii`, `payments`, `file_upload`, `user_content`, `admin_area`, `public_api`, `third_party_scripts`, `multi_tenant` | Combines with crawler-detected factors (declared factors can raise the risk score, never lower detected ones). `payments` or `multi_tenant` forces Tier `L3`. |
| `allowed_hosts` | Optional | List of `host[:port]` or `*.domain` strings | Documents hosts the app needs; `qa-guard` still enforces ownership and scope configuration. |
| `test_accounts` | Optional | Map of `<role>: [ENV_VAR_NAME, ...]` | **Environment variable names only** matching `^[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+$` (e.g., `TEST_USER_EMAIL`, `TEST_USER_PASS`). Never put real values here. |

---

## 2. The 7 Required Ordered Sections (`S1`–`S7`)

`qa lint-doc` enforces **all 7 headings in exact order** (numbered `## 1. Overview` or unnumbered `## Overview`, case-insensitive). Missing, swapped, or extra `## ` headings outside fenced code blocks are rejected:

1. `## 1. Overview` (`S1`) — Purpose, target users, and primary flows.
2. `## 2. Routes` (`S2`) — Markdown table of paths, whether authentication is required, and allowed roles.
3. `## 3. Functional requirements` (`S3`) — Home for all `FR-*` lines.
4. `## 4. Security requirements` (`S4`) — Home for all `SR-*` lines.
5. `## 5. Data rules` (`S5`) — Home for all `DR-*` lines.
6. `## 6. Outside services` (`S6`) — Third-party APIs, auth providers, CDNs, or payment hosts and why they are needed.
7. `## 7. Out of scope and known bugs` (`S7`) — Explicitly excluded flows and known bugs (referencing IDs here like `FR-03` marks findings `known` instead of defining duplicate requirements).

---

## 3. Requirement Line Syntax & Priorities

Write **one requirement per line** inside its matching section (`FR-*` in Section 3, `SR-*` in Section 4, `DR-*` in Section 5):

```markdown
- FR-01 [P0] Given a registered user, when they log in on /login, then /dashboard shows "My notes".
- SR-01 [P0] /dashboard and /api/notes require authentication; unauthenticated requests return 401 or redirect to /login.
- DR-01 [P1] Note title is 1 to 120 characters; empty or 121-character titles show a validation error.
```

### Mandatory Formatting Rules Checked by `qa lint-doc`
- **Prefix & Section Match:**
  - `FR-<number>` (`[P0|P1|P2]`) must be in `## 3. Functional requirements` and **MUST** follow **`Given ... when ... then ...`** phrasing.
  - `SR-<number>` (`[P0|P1|P2]`) must be in `## 4. Security requirements`.
  - `DR-<number>` (`[P0|P1|P2]`) must be in `## 5. Data rules`.
- **Unique IDs:** Every requirement ID must be unique across Sections 3–5.
- **No Markdown Table Rows for Requirements:** Use bullet lines (`- FR-01 [P0] ...`), not `| FR-01 | P0 | ... |`, or `qa lint-doc` rejects the line so nothing is silently skipped.
- **Priority Levels & Strictness Tiers (`L1`–`L3`):**
  - `P0` — Core flows & critical security boundaries (required at **L1, L2, L3**)
  - `P1` — Important validation, negative paths, and session hygiene (required at **L2, L3**)
  - `P2` — Secondary flows and polish (required at **L3**; missing even one requirement in `DocAck` at `L3` rejects the agent plan)
- **Grounded Expectations:** Describe outcomes visible on the page or in HTTP status/headers, and name exact Playwright locators (`label=Email`, `role=button[name='Log in']`, `"Invalid email or password"`) when known.

---

## 4. Zero Secrets Rule (`${ENV}` Only)

- **NEVER** write actual passwords, API keys, bearer/JWT tokens, or PEM private key blocks in `qa-doc.md`.
- Reference test credentials ONLY via `${ENV_VAR}` placeholders matching `test_accounts`:
  - Good: `...log in with ${TEST_USER_EMAIL} and ${TEST_USER_PASS}...`
  - Good for negative examples: `wrong-pass-123` or `invalid-password` (explicitly synthetic)
  - Bad: embedding a literal secret like `password=<raw_secret>` (`qa lint-doc` rejects the document without repeating the secret!)

---

## 5. Size Limit & Canonical Hashing

- **Token Limit (~8,000 tokens / ~32,000 characters):** The entire `qa-doc.md` is passed to the agents and is **never truncated**. Documents exceeding the limit are rejected by `qa lint-doc` so you can trim verbose prose.
- **Cross-Platform Hashing:** Before computing the SHA-256 `doc_hash`, `qa-core` strips any UTF-8 BOM and normalizes `\r\n` -> `\n`. Editing `qa-doc.md` on Windows or Linux produces the exact same hash.

---

## 6. Quick Troubleshooting (`qa lint-doc`)

| Error Message | Cause | Fix |
| :--- | :--- | :--- |
| `section N must be ## <Title>` | Missing, misspelled, or out-of-order heading. | Ensure `## 1. Overview` through `## 7. Out of scope and known bugs` appear in exact order. |
| `FR-XX must say Given ..., when ..., then ...` | Missing `Given`, `when`, or `then` keywords on an `FR-` line. | Rewrite as `Given <precondition>, when <action>, then <visible result>.` |
| `DR-XX belongs under "Data rules"` | Requirement prefix placed in the wrong section. | Move `FR-` to Section 3, `SR-` to Section 4, `DR-` to Section 5. |
| `looks like a secret. Write ${ENV_NAME} instead` | Line contains a key pattern or `password: <value>`. | Replace the secret with `${TEST_USER_PASS}` (or fake `wrong-pass-123`). |
| `too long: about N tokens` | File exceeds 8,000 estimated tokens (`bytes / 4`). | Summarize long route tables or prose to stay under 32 KB. |
