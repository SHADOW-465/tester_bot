# SKILLS — Three-Agent Skill Index & Invocation Contracts

This index maps the three Rig `0.47.1` agents (`functional`, `security`, `report`), their 11-file role packs, execution sequence, and I/O contracts. See [crates/qa-agents/roles/README.md](crates/qa-agents/roles/README.md) for manifest hashing and `--roles-dir` override rules.

---

## 1. Agent Role Pack Directory Contract (`TEAM_SOUL.md` + `10 + 1`)

Every agent reads [crates/qa-agents/roles/TEAM_SOUL.md](crates/qa-agents/roles/TEAM_SOUL.md) plus **all 11 mandatory files** in its directory (`ROLE_FILES` in `qa-core`):
`identity.md`, `soul.md`, `principles.md`, `workflow.md`, `methods.md`, `playbooks.md`, `tools.md`, `examples.md`, `evaluation_rules.md`, `spec.md`, `skill.md`.

---

## 2. Skill Index

| Agent (`AgentKind`) | Order | Role Pack & Skill File | Microservice Endpoint | Output Type & Prefix |
| :--- | :--- | :--- | :--- | :--- |
| **`functional`** | **1st** | [crates/qa-agents/roles/functional/skill.md](crates/qa-agents/roles/functional/skill.md) ([spec](crates/qa-agents/roles/functional/spec.md), [eval](crates/qa-agents/roles/functional/evaluation_rules.md)) | `POST /v1/agents/functional/plan` | `RoleAck` + `DocAck` + `FunctionalCase[]` (`FT-*`) |
| **`security`** | **2nd** | [crates/qa-agents/roles/security/skill.md](crates/qa-agents/roles/security/skill.md) ([spec](crates/qa-agents/roles/security/spec.md), [eval](crates/qa-agents/roles/security/evaluation_rules.md)) | `POST /v1/agents/security/plan` | `RoleAck` + `DocAck` + `SecurityCase[]` (`ST-*`) |
| **`report`** | **3rd** | [crates/qa-agents/roles/report/skill.md](crates/qa-agents/roles/report/skill.md) ([spec](crates/qa-agents/roles/report/spec.md), [eval](crates/qa-agents/roles/report/evaluation_rules.md)) | `POST /v1/agents/report/generate` | `RoleAck` + `ReportAck` + `ReportOutput` (`report.html`) |

---

## 3. Operational Contracts Summary

### 3.1 `functional` (`qa-agent-functional`)
- **Consumes:** Full `qa-doc.md`, `crawl_map`, `Profile` (`app_types`, `factors`, `tier`), `mode`, and functional rule packs (`base`, `auth`, `ugc`, `commerce`, `api`, `access`).
- **Allowed Steps (`FunctionalStep`):** `goto`, `click`, `fill`, `select`, `assert_visible`, `assert_text`, `assert_url`, `assert_no_console_errors`. (`@axe-core/playwright` runs via `FUN-A11Y-01` / `A11Y-01` cases without inventing extra step primitives.)
- **Pipeline Side Effect:** Executes **first**; `qa-runner` saves the resulting logged-in browser state (`storageState`) for `qa-agent-security`.

### 3.2 `security` (`qa-agent-security`)
- **Consumes:** Full `qa-doc.md`, `crawl_map`, observed response headers & `Set-Cookie` attributes, `Profile`, `mode`, and security rule packs (`base`, `auth`, `ugc`, `commerce`, `api`, `access`).
- **Allowed Steps (`SecurityStep`):** `goto`, `request`, `check_header`, `check_cookie`, `probe_reflect` (marker `qa<b>mk</b>"'` only), `assert_status`, `assert_text_absent`.
- **Mode & Safety Rules:** `read` mode allows `GET`/`HEAD`/`OPTIONS` only (mutating steps require `mode: "full"` and are rejected & charged to budget in `read` mode); `COM-01` price tampering is `localhost`/staging `full` mode only; max 5 wrong logins; `AUTH-02` logout cookie replay runs last.

### 3.3 `report` (`qa-agent-report`)
- **Consumes:** Full `qa-doc.md` and finalized `run.json` (`RunRecord`) after `qa-rules` computes every `Verdict`.
- **Produces:** `ReportOutput` (`role_ack`, `ack`, `summary`, `coverage_matrix`, `findings`, `blocked_hosts`, `not_checked`, `html_body`) following the 10-section `report.html` layout in [crates/qa-agents/roles/report/skill.md](crates/qa-agents/roles/report/skill.md).
- **Hard Invariants (`verify_report`):** 1:1 `Verdict` fidelity (never edits `status`, `severity`, or `rule_id`), single `fix` + `evidence` per finding, exact `blocked_hosts` & banners, zero secrets, static CSS-inline HTML (no `<script>`, `<form>`, `<link>`, `on*=`, external loads), and verbatim non-pentest disclaimer.
