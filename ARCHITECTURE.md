# ARCHITECTURE — Website QA & Safety Checker

This document describes the target **Rig `0.47.1` Option B** multi-agent architecture, the 7-crate Rust workspace DAG, the Playwright browser sidecar, and the 4-layer safety architecture (`docs/design/plan_v3.md` Sections 6–8).

> **Repository Status Note:** The working deterministic MVP CLI lives in `src/` (TypeScript on Node 24+, steps 1–3). The Rust migration is underway issue-by-issue: `Cargo.toml`, `crates/qa-core` (#3), and the 35-file role packs under `crates/qa-agents/roles/` (#2, #4) are implemented; the remaining Rust crates (`qa-guard`, `qa-rules`, `qa-llm`, `qa-runner`, `qa-agents` runtime, `qa-server`) and `services/playwright-runner/` are scaffolded for upcoming issues (`#5`–`#13`).

---

## 1. High-Level Pipeline Flow

Reference diagrams: [docs/design/diagrams/architecture.svg](docs/design/diagrams/architecture.svg) and [docs/design/diagrams/runtime-workflow.svg](docs/design/diagrams/runtime-workflow.svg).

```text
[qa.toml + qa-doc.md + CLI flags]
        │
        ▼
  1. Scope & Ownership (qa-guard) ──► refuses unowned non-localhost URLs before any request
        │
        ▼
  2. Doc Lint & Hash (qa-core::doc) ─► BOM/CRLF normalize, ~8k token check, secret-literal refusal
        │
        ▼
  3. Crawl via Playwright Sidecar ───► routes/forms/headers/cookies/third-party hosts via 127.0.0.1:0 proxy
        │
        ▼
  4. Profile & Rule Engine (qa-rules)► detects app_types + factors -> Tier (L1/L2/L3) + rule packs
        │
        ├──► (A) qa-agent-functional ──► RoleAck + DocAck + FT-* steps ──► qa-runner (saves login state)
        ├──► (B) qa-agent-security   ──► RoleAck + DocAck + ST-* steps ──► qa-runner (reuses login state) + fixed checks
        │
        ▼
  5. Verdict Engine (qa-rules) ──────► compares findings against Tier threshold -> finalized run.json
        │
        ▼
  6. qa-agent-report ────────────────► RoleAck + ReportAck + ReportOutput -> verify_report -> report.html
```

---

## 2. 7-Crate Rust Workspace Dependency DAG

Defined in [Cargo.toml](Cargo.toml) (Rust Edition `2024`, MSRV `1.97.1`, `rig = "=0.47.1"` with `default-features = false`):

```text
                       ┌──────────────┐
                       │   qa-core    │  Domain types, qa.toml, qa-doc.md parser/linter,
                       └──────┬───────┘  secret scrubber, RoleAck/DocAck/verify_report
          ┌────────────┬──────┴───────┬────────────┐
          ▼            ▼              ▼            ▼
     ┌─────────┐  ┌──────────┐  ┌──────────┐  ┌─────────┐
     │qa-guard │  │ qa-rules │  │  qa-llm  │  │qa-runner│
     └────┬────┘  └────┬─────┘  └────┬─────┘  └────┬────┘
          │            │             │             │
          │            │             ▼             │
          │            │        ┌──────────┐       │
          │            └───────►│qa-agents │◄──────┘
          │                     └────┬─────┘
          ▼                          ▼
     ┌────────────────────────────────────────┐
     │               qa-server                │  CLI (`qa`) + Axum HTTP Gateway (`qa serve`)
     └────────────────────────────────────────┘
```

| Crate | Issue | Responsibility |
| :--- | :--- | :--- |
| `qa-core` | `#3` (built) | Shared types (`Tier`, `DocModel`, `TestCase`, `Verdict`, `ReportOutput`), strict `qa.toml` parser, `qa-doc.md` linter/SHA-256 hasher, `secrets`, `verify_role_ack`, `verify_doc_ack`, `verify_report`. |
| `qa-guard` | `#5` | Ownership proof (`/.well-known/qa-check.txt`), host allowlist, `read`/`full` method gate, DNS resolution & private-IP blocking, IP-pinned HTTP/CONNECT proxy on `127.0.0.1:0`. |
| `qa-rules` | `#7` | Multi-label app profiler (`static`, `content`, `saas`, `shop`, `api`, `admin`), risk scorer, tier escalator (`L1`–`L3`), YAML rule-pack loader/hasher (`rules/*.yaml`), deterministic verdict engine. |
| `qa-llm` | `#8` | Rig `0.47.1` Model Hub (`DynModel<Completion>`) for Ollama, Groq, OpenAI, Anthropic, Bedrock; `BudgetHook` & `FallbackHook`; `rig::redact`; offline `rig_cassette` replay. |
| `qa-runner` | `#9` | Adapter to isolated Node/Playwright + `@axe-core/playwright` sidecar (`services/playwright-runner/`), crawler, fixed checks (`HDR-01..06`, `CK-01`, `EXP-01`, `TLS-01`, `MIX-01`), OSV/`gitleaks`, fallback static `report.html`. |
| `qa-agents` | `#2`, `#4`, `#10` | **Rig Option B** ("rig inside every agent role"): role-pack SHA-256 loader (`crates/qa-agents/roles/{functional,security,report}/`), Read-Before-Work gates, and 3 separate Rig agent microservices + in-process trait dispatch. |
| `qa-server` | `#11` | Unified `qa` CLI (`version`, `setup`, `doctor`, `lint-doc`, `run`) and Axum HTTP API Gateway (`qa serve`), bounded Tokio orchestration, atomic `run.json` persistence, Windows `SIGINT` cleanup. |

---

## 3. Rig `0.47.1` Option B — Three-Agent Microservice Topology

Each agent owns an isolated **11-file role pack + `TEAM_SOUL.md`** (`crates/qa-agents/roles/`) and can run either inside one CLI process OR as independent HTTP microservices (`deploy/docker-compose.microservices.yml`):

| Service | Endpoint | Model Slot (`qa.toml`) | Input | Output |
| :--- | :--- | :--- | :--- | :--- |
| `qa-agent-functional` | `POST /v1/agents/functional/plan` | `[model.functional]` -> `[model.default]` | `qa-doc.md`, crawl map, `Profile`, functional rules | `RoleAck` + `DocAck` + `FT-*` `FunctionalCase[]` |
| `qa-agent-security` | `POST /v1/agents/security/plan` | `[model.security]` -> `[model.default]` | `qa-doc.md`, crawl map, header/cookie facts, `Profile`, security rules | `RoleAck` + `DocAck` + `ST-*` `SecurityCase[]` |
| `qa-agent-report` | `POST /v1/agents/report/generate` | `[model.report]` -> `[model.default]` | `qa-doc.md`, finalized `run.json` (`RunRecord`) | `RoleAck` + `ReportAck` + `ReportOutput` (`report.html`) |

Both **single shared LLM** (`[model.default]` only) and **split multi-LLM** (`functional != security != report`) configurations record per-agent `{ provider, model_id, fallback_used, input_tokens, output_tokens }` into `run.json`.

---

## 4. Four-Layer Defense Architecture

1. **Layer 1 — Pre-Flight Scope & Ownership Gate (`qa-guard` / `qa-core::doc`):** Rejects invalid URLs, missing ownership proofs on non-local sites, secret literals in `qa-doc.md`, or unknown fields in `qa.toml` before any browser opens.
2. **Layer 2 — Read-Before-Work & Browser Request Filter:**
   - Agents cannot operate unless `RoleAck` + `DocAck`/`ReportAck` + `TestCase::validate` + `verify_report` pass.
   - Playwright browser context disables service workers and filters every request by `allowed_hosts` and `mode` (`GET`/`HEAD`/`OPTIONS` in `read` mode).
3. **Layer 3 — SSRF-Safe `127.0.0.1:0` Proxy & IP Pinning:**
   - Binds strictly to `127.0.0.1:0` (never `0.0.0.0`, preventing Windows Firewall prompts).
   - Resolves DNS once, rejects private/loopback/link-local/multicast/metadata IPs (`127.0.0.0/8`, `10.0.0.0/8`, `169.254.169.254`, `::1`, `fc00::/7`) on live targets, and connects directly to the vetted IP.
4. **Layer 4 — Secret Scrubbing & Static HTML Enforcement:**
   - `qa-core::secrets` blocks secret literals in `qa-doc.md` and `verify_report::no_secrets` rejects leaked keys/passwords in reports.
   - `verify_report::html_is_static` bans `<script>`, `<iframe>`, `<form>`, `<link>`, `on*=` handlers, `javascript:` links, external CSS/image loads, and unescaped `<`.
