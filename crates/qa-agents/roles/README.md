# Role Packs Directory (`crates/qa-agents/roles/`)

This directory defines the **11-file role-pack architecture** (10 mandatory role files + `skill.md`) plus the shared system constitution (`TEAM_SOUL.md`) used by `qa-agents` (`build.rs` and `prompts.rs`) to configure, verify, and constrain the three Website QA & Safety Checker agents:

- `functional/` — **Functional Testing Agent** (`qa-agent-functional`, emits `FT-*` cases)
- `security/` — **Security Testing Agent** (`qa-agent-security`, emits `ST-*` cases)
- `report/` — **Report Generation Agent** (`qa-agent-report`, emits `ReportOutput` and `report.html`)

---

## 1. Directory Layout & Mandatory Files

```text
crates/qa-agents/roles/
├── TEAM_SOUL.md              # Shared constitution read by all 3 agents
├── README.md                 # This contract & manifest guide
├── functional/               # 11 mandatory files for qa-agent-functional
│   ├── identity.md
│   ├── soul.md
│   ├── principles.md
│   ├── workflow.md
│   ├── methods.md
│   ├── playbooks.md
│   ├── tools.md
│   ├── examples.md
│   ├── evaluation_rules.md
│   ├── spec.md
│   └── skill.md
├── security/                 # 11 mandatory files for qa-agent-security
│   ├── identity.md
│   ├── soul.md
│   ├── principles.md
│   ├── workflow.md
│   ├── methods.md
│   ├── playbooks.md
│   ├── tools.md
│   ├── examples.md
│   ├── evaluation_rules.md
│   ├── spec.md
│   └── skill.md
└── report/                   # 11 mandatory files for qa-agent-report
    ├── identity.md
    ├── soul.md
    ├── principles.md
    ├── workflow.md
    ├── methods.md
    ├── playbooks.md
    ├── tools.md
    ├── examples.md
    ├── evaluation_rules.md
    ├── spec.md
    └── skill.md
```

---

## 2. The 10 + 1 Contract

Every agent directory MUST contain all **11 non-empty, LF-normalized (`\n`), BOM-free UTF-8 Markdown files**:

| # | File | Purpose & Performance Role |
| :- | :--- | :--- |
| 1 | `identity.md` | Microservice boundary, inputs/outputs, what this agent owns, and what it is strictly forbidden from doing. |
| 2 | `soul.md` | Agent-specific values, epistemic discipline (no invented selectors/findings), safety limits, and prompt-injection posture. |
| 3 | `principles.md` | Prioritization heuristics (`P0 -> P1 -> P2`), depth rules, and honesty requirements (`not_testable` / evidence citation). |
| 4 | `workflow.md` | Exact deterministic step sequence from `RoleAck` -> `DocAck`/`ReportAck` -> planning/synthesis -> self-eval -> JSON output. |
| 5 | `methods.md` | Deep domain testing or reporting methodology (boundary cases, idempotency, enum parity, XSS escaping, verdict mapping). |
| 6 | `playbooks.md` | Conditional rules by tier (`L1`–`L3`), mode (`full` vs `read`), app type, retry/fallback behavior, and edge conditions. |
| 7 | `tools.md` | Strict allowlist and denylist of step primitives / inputs / output slots and `${ENV}` secret placeholder rules. |
| 8 | `examples.md` | End-to-end concrete worked JSON/YAML examples matching `plan_v3.md` Section 5 plus valid gate acknowledgements. |
| 9 | `evaluation_rules.md` | Blocking self-evaluation checklist the agent MUST run and pass before emitting final output. |
| 10 | `spec.md` | Authoritative I/O JSON schemas, field constraints, ID regex rules, Windows path safety, and rejection criteria. |
| 11 | `skill.md` | Operational end-to-end execution recipe telling the Rig agent exactly how to synthesize inputs into schema-valid output. |

---

## 3. Compile-Time Validation, Normalization & SHA-256 Manifests

1. **Compile-Time Guard (`build.rs`):**
   - Verifies at compile time that `TEAM_SOUL.md` and all 11 mandatory files exist and are non-empty (`bytes > 0`) for `functional`, `security`, and `report` (`1 + 33` bundled role artifacts).
   - Computes and embeds the canonical bundled SHA-256 digests (`BUNDLED_ROLE_MANIFEST`).
2. **Canonical Normalization (Windows/Linux Parity):**
   - Before hashing any file (and before hashing `qa-doc.md`), `prompts.rs` strips any leading UTF-8 BOM (`0xEF 0xBB 0xBF`) and converts all `\r\n` line endings to `\n`.
   - Therefore, identical files saved on Windows or Linux produce the exact same SHA-256 digest.
   - All bundled files in this directory MUST remain LF-normalized without BOM.
3. **Startup Gate (`prompts.rs`):**
   - Computes `RolePackManifest { agent, files, combined_sha256 }` at service startup / run start.
   - If any of `TEAM_SOUL.md` or the 11 files is missing or empty, initialization halts immediately with `AgentInitError::MissingRoleFile` **before any LLM call is made**.
4. **Runtime Read-Before-Work Gate (`RoleAck`):**
   - Every prompt delivers `TEAM_SOUL.md` + all 11 files + the computed `role_pack_hash`.
   - The agent MUST return `RoleAck` echoing the exact `role_pack_hash` and listing all 12 files before any work is accepted.

---

## 4. `--roles-dir` Override & `CUSTOM ROLES` Banner Rules

- Bundled roles compiled into the release binary / install folder are **read-only**.
- Operators may supply `--roles-dir <path>` to customize role instructions for specialized environments without recompiling.
- When `--roles-dir` is used:
  1. The loader still enforces the **full 10 + 1 file + `TEAM_SOUL.md` completeness check**; partial overrides missing any file fail startup with `AgentInitError::MissingRoleFile`.
  2. Every file actually loaded (both bundled and overridden) has its normalized SHA-256 hash recorded in `run.json` (`role_pack_hashes`).
  3. The loader compares `combined_sha256` against the bundled release hash. If **any** file differs from the bundled version, `run.json` sets `custom_roles: true`, and `report.html` MUST display a prominent **`CUSTOM ROLES`** banner warning the reader that non-standard agent instructions were active during the run.
  4. Overriding role files NEVER grants additional network scope, never bypasses `qa-guard`, and never enables `Report` to override `Verdict`.
