# Functional Testing Agent — Authoritative I/O Specification

This specification defines the exact typed input/output contract enforced by `qa-core` (`verify.rs`) and `qa-agents` (`agents/functional.rs` using `prompt_typed::<FunctionalPlan>().retries(2)`).

---

## 1. Input Envelope Provided to `qa-agent-functional`

Your invocation context provides:
1. `TEAM_SOUL.md` + all 11 files in `crates/qa-agents/roles/functional/` + `role_pack_hash` (SHA-256).
2. Full normalized `qa-doc.md` + `doc_hash` (SHA-256), parsed `DocModel` (`front`, `sections`, `reqs`).
3. `Profile`: `app_types` (`static` | `content` | `saas` | `shop` | `api` | `admin`), `factors`, `score`, `tier` (`L1` | `L2` | `L3`).
4. `mode`: `"full"` or `"read"`, plus `allowed_hosts` and step/request caps.
5. `crawl_map`: discovered routes, status codes, forms, inputs, buttons, links, observed console errors.
6. Active **functional rule packs** filtered from `rules/*.yaml` where `agent == "functional"`.

---

## 2. Output Top-Level Contract (`FunctionalPlan`)

```json
{
  "role_ack": { ... },
  "doc_ack": { ... },
  "cases": [ ... ]
}
```

### 2.1 `RoleAck` Schema
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `agent` | `"functional"` | Must equal `"functional"`. |
| `role_pack_hash` | `string` | Exact 64-char lowercase hex SHA-256 matching prompt manifest. |
| `files_read` | `string[]` | Must contain `"TEAM_SOUL.md"` and all 11 role filenames (`identity.md`, `soul.md`, `principles.md`, `workflow.md`, `methods.md`, `playbooks.md`, `tools.md`, `examples.md`, `evaluation_rules.md`, `spec.md`, `skill.md`). |
| `ready` | `boolean` | Must be `true`. |

### 2.2 `DocAck` Schema
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `role_pack_hash` | `string` | Must equal `role_ack.role_pack_hash`. |
| `doc_hash` | `string` | Exact 64-char SHA-256 of normalized `qa-doc.md`. |
| `sections` | `SectionSummary[]` | `{ "id": "S1", "summary": "..." }`. Every section in `DocModel` MUST appear; each `summary` MUST be non-empty and `<= 20` whitespace-delimited words. |
| `map` | `{ "key": string, "value": ReqCoverage }[]` | Each `key` is requirement IDs (`FR-*`, `DR-*`, `SR-*`). Value is EITHER `{ "test_ids": ["FT-..."] }` (non-empty array of emitted `cases[].id`) OR `{ "not_testable": "<non-empty reason>" }`. |

### 2.3 `TestCase` Schema (`cases[]`)
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `id` | `string` | Regex `^FT-[A-Z0-9-]+$`. Max length <= 64 chars (keeps Windows paths `< 260`). Must be unique and avoid Windows reserved stems (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`). |
| `agent` | `"functional"` | Must equal `"functional"`. |
| `source` | `string` | Non-empty requirement ID (`FR-*`, `DR-*`, `SR-*`) or active functional rule ID (`LNK-01`, `CON-01`, `A11Y-01`, `FUN-A11Y-01`, `FUN-auth`, etc.). |
| `priority` | `"P0" \| "P1" \| "P2"` | Matches requirement/rule criticality. |
| `mode` | `"full" \| "read" \| "both"` | Mutating/form-submit flows MUST be `"full"`. Pure read/A11Y/nav flows may be `"both"` or `"read"`. |
| `steps` | `FunctionalStep[]` | Non-empty array; MUST contain at least 1 assertion step (`assert_visible`, `assert_text`, `assert_url`, `assert_no_console_errors`). |

### 2.4 `FunctionalStep` Discriminated Union
Every element of `steps` MUST match one of these exact 8 objects:
1. `{ "step": "goto", "target": "<path or allowed URL>" }`
2. `{ "step": "click", "target": "<Playwright locator>" }`
3. `{ "step": "fill", "target": "<Playwright locator>", "value": "<string or ${ENV}>" }`
4. `{ "step": "select", "target": "<Playwright locator>", "value": "<option label/value>" }`
5. `{ "step": "assert_visible", "target": "<Playwright locator>" }`
6. `{ "step": "assert_text", "value": "<expected text>", "target"?: "<optional locator>" }`
7. `{ "step": "assert_url", "value": "<expected path/URL substring or pattern>" }`
8. `{ "step": "assert_no_console_errors" }`

---

## 3. Deterministic Rejection Criteria (`verify.rs` / `agents/functional.rs`)

Your response is **deterministically rejected** if ANY of the following occur:
1. `role_ack.role_pack_hash != expected_role_pack_hash`, `ready != true`, or any of the 12 files is absent from `files_read`.
2. `doc_ack.doc_hash != expected_doc_hash` or `doc_ack.role_pack_hash != expected_role_pack_hash`.
3. Any `DocModel.sections` entry is missing from `doc_ack.sections`, or any summary exceeds 20 words.
4. Any tier-required requirement (`L1: P0`, `L2: P0+P1`, `L3: all`) is missing from `doc_ack.map` or mapped to an empty `test_ids` array / empty `not_testable` string.
5. `doc_ack.map` cites an `FT-*` ID not present in `cases[]`.
6. Any `TestCase` has `agent != "functional"`, invalid `id`, duplicate `id`, missing `source`, empty `steps`, zero `assert_*` steps, an unlisted step primitive, or a secret literal matching API key/password patterns.
7. Any step targets a host outside `allowed_hosts`, or a mutating flow is marked `"read"`/`"both"` or emitted during a `"read"`-only run.
