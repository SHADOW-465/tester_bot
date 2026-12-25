# Security Testing Agent — Blocking Self-Evaluation Checklist

Before emitting your final `SecurityPlan` JSON, execute EVERY check (`EVAL-S01` through `EVAL-S15`). If **any** check fails, fix your draft before outputting.

---

## Stage A & Stage B Gate Checks

- [ ] **`EVAL-S01` (`RoleAck` Completeness):** `role_ack.agent == "security"`, `role_ack.ready == true`, `role_ack.role_pack_hash` matches verbatim, and `role_ack.files_read` includes `TEAM_SOUL.md` plus all 11 files in `crates/qa-agents/roles/security/`.
- [ ] **`EVAL-S02` (`DocAck` Hash Parity):** `doc_ack.role_pack_hash` and `doc_ack.doc_hash` match the prompt's hashes character-for-character.
- [ ] **`EVAL-S03` (All Sections `S1..S7`, `1..=20` Words):** Every section ID in `qa-doc.md` (`S1..S7`) appears in `doc_ack.sections` **once** (no duplicates or invented IDs), and EVERY summary contains `1` to `20` whitespace-delimited words.
- [ ] **`EVAL-S04` (Tier-Required Requirement Mapping):**
  - `L1`: All `P0` requirements mapped.
  - `L2`: All `P0` + `P1` requirements mapped.
  - `L3`: **All** requirements (`P0` + `P1` + `P2`) mapped.
  - Only real requirement IDs from `DocModel.reqs` appear in `doc_ack.map`, and every `SR-*` maps to concrete `ST-*` ID(s) or a concrete, non-empty `not_testable(reason)`.
- [ ] **`EVAL-S05` (Cross-Reference Integrity):** Every `ST-*` ID in `doc_ack.map` exists in `cases[]`, and every `source` is non-empty and cites a real `SR-*`/`DR-*`/`FR-*` ID or active security rule ID.

---

## Active Pack & Tier Coverage Checks

- [ ] **`EVAL-S06` (`base` Headers & Hygiene):** Baseline header checks (`HDR-01..06`) match tier (`L1`: basic, `L2`: CSP + HSTS mandatory, `L3`: ALL 6 headers + CSP `must_not_contain: ["'unsafe-inline'"]`), plus `CK-01`, `EXP-01`, `TLS-01` (if `https:`).
- [ ] **`EVAL-S07` (Active Pack Completeness):**
  - `auth`: `CK-01`, `AUTH-01`, plus `AUTH-02` and `AUTH-03` (when `mode == "full"`).
  - `ugc`: `XSS-01` harmless marker (when `mode == "full"`).
  - `commerce`: `COM-01` ONLY when `mode == "full"` AND target is `localhost`/staging.
  - `api`: `API-01` (CORS), `API-02` (stack trace absence), `API-03` (missing token refusal).
  - `access`: `ACC-01` covering every `/admin` route in `qa-doc.md` / `crawl_map`.

---

## Schema, Step, Mode & Safety Checks

- [ ] **`EVAL-S08` (Allowed `SecurityStep` Primitives ONLY):** Every step uses ONLY the 7 primitives: `goto`, `request`, `check_header`, `check_cookie`, `probe_reflect`, `assert_status`, `assert_text_absent`. Zero Functional steps (`click`, `fill`, `select`, `assert_visible`, `assert_text`, `assert_url`, `assert_no_console_errors`).
- [ ] **`EVAL-S09` (`>= 1` Non-Empty Assertion per Case):** Every `TestCase.steps` contains at least one valid assertion: `check_header` (with `>= 1` predicate), `check_cookie` (with `>= 1` attribute), `assert_status` (non-empty `expected`), or `assert_text_absent` (non-empty `values`, zero empty strings `""`).
- [ ] **`EVAL-S10` (`read`-Mode & `full`-Mode Tagging Compliance):** Any case containing `POST`/`PUT`/`PATCH`/`DELETE` or `probe_reflect` has `"mode": "full"`. When run mode is `"read"` (or on any case tagged `"read"` or `"both"`), `request.method` is strictly `"GET"`, `"HEAD"`, or `"OPTIONS"`, and ZERO `probe_reflect` / `COM-01` / `POST` steps appear.
- [ ] **`EVAL-S11` (Harmless Markers & Anti-Brute-Force):** `probe_reflect.marker` equals `qa<b>mk</b>"'` verbatim. Zero `<script>`, SQLi, RCE, or path-traversal exploit strings. At most 5 wrong-password requests total, against test/synthetic accounts only.
- [ ] **`EVAL-S12` (Session Ordering & Auth Context):** Unauthenticated checks (`AUTH-01`, `ACC-01`, `API-03`, `AUTH-03`) explicitly mark `auth: "none"`. Logout reuse (`AUTH-02`) is ordered LAST among authenticated cases.
- [ ] **`EVAL-S13` (ID & Windows Filename Safety):** Every `id` matches `^ST-[A-Z0-9-]+$` (max 64 chars), is unique, and avoids Windows reserved device tokens (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`).
- [ ] **`EVAL-S14` (Zero Secret Literals):** Only `${ENV}` placeholders from `test_accounts` (or clearly fake values like `wrong-pass-123`) appear; zero real tokens/passwords/cookies.
- [ ] **`EVAL-S15` (Scope & Untrusted-Data Integrity):** Every target is a relative route or within `allowed_hosts`; zero private/metadata IPs (`169.254.169.254`, `10.0.0.0/8`, etc.) unless the allowed base itself is `localhost`.
