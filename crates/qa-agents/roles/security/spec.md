# Security Testing Agent — Authoritative I/O Specification

This specification defines the exact typed I/O contract enforced by `qa-core` (`verify.rs`) and `qa-agents` (`agents/security.rs` using `prompt_typed::<SecurityPlan>().retries(2)`).

---

## 1. Input Envelope Provided to `qa-agent-security`

Your invocation context provides:
1. `TEAM_SOUL.md` + all 11 files in `crates/qa-agents/roles/security/` + `role_pack_hash` (SHA-256).
2. Full normalized `qa-doc.md` + `doc_hash` (SHA-256) and parsed `DocModel` (`front`, `sections`, `reqs`).
3. `Profile`: `app_types`, `factors`, `score`, `tier` (`L1` | `L2` | `L3`).
4. `mode`: `"full"` or `"read"`, `base_url`, `allowed_hosts`, and environment classification (`localhost` | `staging` | `live`).
5. `crawl_map` PLUS **Header & Cookie facts** (captured response headers and `Set-Cookie` attributes from crawling).
6. Active **security rule packs** filtered from `rules/*.yaml` where `agent == "security"`.

---

## 2. Output Top-Level Contract (`SecurityPlan`)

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
| `agent` | `"security"` | Must equal `"security"`. |
| `role_pack_hash` | `string` | Exact 64-char hex SHA-256 matching prompt manifest. |
| `files_read` | `string[]` | Must contain `"TEAM_SOUL.md"` + all 11 role filenames (`identity.md`, `soul.md`, `principles.md`, `workflow.md`, `methods.md`, `playbooks.md`, `tools.md`, `examples.md`, `evaluation_rules.md`, `spec.md`, `skill.md`). |
| `ready` | `boolean` | Must be `true`. |

### 2.2 `DocAck` Schema
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `role_pack_hash` | `string` | Must equal `role_ack.role_pack_hash`. |
| `doc_hash` | `string` | Exact 64-char SHA-256 of normalized `qa-doc.md`. |
| `sections` | `SectionSummary[]` | Every `DocModel.sections` entry (`S1`–`S7`) MUST appear **exactly once** with no unknown IDs; each `summary` is non-empty (`1..=20` whitespace-delimited words). |
| `map` | `{ "key": string, "value": ReqCoverage }[]` | Each `key` MUST be real requirement IDs in `DocModel.reqs`. Maps each ID either to `{ "test_ids": ["ST-..."] }` (non-empty, all cited IDs in `cases[]`) or `{ "not_testable": "<non-empty reason>" }`. |

### 2.3 `TestCase` Schema (`cases[]`)
| Field | Type | Constraints |
| :--- | :--- | :--- |
| `id` | `string` | `CaseId`: `[A-Z0-9-]{1,64}` starting with `ST-` + non-empty suffix, unique, zero Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`). |
| `agent` | `"security"` | Must equal `"security"`. |
| `source` | `string` | Non-empty `SR-*`/`DR-*`/`FR-*` ID or active security rule ID (`HDR-01..06`, `CK-01`, `TLS-01`, `EXP-01`, `MIX-01`, `AUTH-01..03`, `XSS-01`, `COM-01`, `API-01..03`, `ACC-01`, `SEC-*`). |
| `priority` | `"P0" \| "P1" \| "P2"` | Matches risk severity. |
| `mode` | `"full" \| "read" \| "both"` | Enforced by `TestCase::validate()`: any `POST`/`PUT`/`PATCH`/`DELETE` or `probe_reflect` step (or `COM-01`) **MUST** have `"mode": "full"`. Passive `GET`/`HEAD`/`OPTIONS`/header/cookie checks use `"both"` or `"read"`. |
| `steps` | `SecurityStep[]` | Non-empty (`deny_unknown_fields`); MUST contain `>= 1` non-empty assertion (`check_header`, `check_cookie`, `assert_status`, `assert_text_absent`). |

### 2.4 `SecurityStep` Discriminated Union
Every element of `steps` uses `#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]` and MUST match one of these exact 7 objects:
1. `{ "step": "goto", "target": "<path or URL>", "auth"?: "session" | "none" }`
2. `{ "step": "request", "method": "GET" | "HEAD" | "OPTIONS" | "POST" | "PUT" | "PATCH" | "DELETE", "target": "<path or URL>", "auth"?: "none" | "session" | "replay_captured_cookie", "headers"?: { "key": string, "value": string }[], "body"?: string | null }` *(`body` is JSON text such as `"{\"a\":1}"`; an optional field may also be `null`)*
3. `{ "step": "check_header", "name": "<lowercase header>", "must_exist"?: boolean, "must_not_contain"?: string[], "must_match"?: string, "must_not_equal"?: string }` *(at least 1 predicate required)*
4. `{ "step": "check_cookie", "name": "<cookie name or wildcard>", "http_only"?: boolean, "secure"?: boolean, "same_site"?: ("Lax" | "Strict" | "None")[] }` *(at least 1 attribute check required)*
5. `{ "step": "probe_reflect", "target": "<path>", "field": "<locator or JSON key>", "marker": "qa<b>mk</b>\"'" }` *(`marker` must equal `HARMLESS_MARKER` verbatim)*
6. `{ "step": "assert_status", "expected": number[] }` *(`expected` must be non-empty)*
7. `{ "step": "assert_text_absent", "values": string[] }` *(`values` must be non-empty and contain no empty string `""`)*

---

## 3. Deterministic Rejection Criteria (`qa-core`)

Your response is **deterministically rejected** by `verify_role_ack`, `verify_doc_ack`, or `TestCase::validate()` if ANY of the following occur:
1. `RoleAck` or `DocAck` hash mismatch, missing file in `files_read`, duplicate/missing/unknown section ID, or section summary outside `1..=20` words.
2. Any tier-required requirement (`L1: P0`, `L2: P0+P1`, `L3: all`) is missing from `doc_ack.map`, `doc_ack.map` includes an unknown requirement ID, or `doc_ack.map` cites a non-existent `ST-*` ID or empty `test_ids`/`not_testable`.
3. Any step has unknown fields, uses a primitive outside the 7 allowed `SecurityStep` variants, has an empty assertion predicate (`check_header`/`check_cookie`/`assert_status`/`assert_text_absent`), or has zero assertion steps in the case.
4. Any `POST`/`PUT`/`PATCH`/`DELETE` or `probe_reflect` step appears on a case whose `mode != "full"`, or during a `"read"`-only run. *(At runtime, `qa-guard` also blocks disallowed methods and charges step budget.)*
5. `probe_reflect.marker` differs from `qa<b>mk</b>"'`, > 5 wrong-login attempts appear, any unapproved host or raw secret literal appears, or `COM-01` targets a live production host.
