# Website QA & Safety Checker (`tester_bot`)

An owner-authorized CLI and multi-agent QA & safety verification tool that crawls a web application you control through an SSRF-safe guard, runs functional and non-destructive security checks, and writes one self-contained static HTML report (`report.html`).

**Core invariant:** Deterministic code runs every step and decides every pass or fail (`pass`, `fail`, `blocked`, `skipped`, `needs_review`, `known`). AI agents only plan test flows (`FT-*`, `ST-*`) and explain finalized results—never grade themselves.

> **Current Implementation Status:**
> - **Working CLI MVP (`src/`):** TypeScript on Node 24+ implementing the guard (`qa-guard` layer 1 + `127.0.0.1` proxy), crawler, security headers, cookies, exposed files, TLS redirect checks, and `report.html` / `run.json` output (`docs/specs/mvp-steps-1-3.md`).
> - **Rust + Rig `0.47.1` Migration (`crates/`):** `qa-core` (`#3`) and all 35 agent role-pack documents under `crates/qa-agents/roles/` (`#2`, `#4`) are implemented; remaining crates (`qa-guard`, `qa-rules`, `qa-llm`, `qa-runner`, `qa-agents` services, `qa-server`) are being built issue-by-issue per [docs/design/plan_v3.md](docs/design/plan_v3.md).

---

## Quick Start (Current TypeScript CLI MVP)

Requires Node.js `>= 24` and Playwright Chromium:

```powershell
npm install
npx playwright-core install chromium

# Terminal 1: start the local fixture site
npm run fixture

# Terminal 2: run the QA check against it
npm run qa -- run --url http://localhost:4000
```

Run tests and typecheck:

```powershell
npm run typecheck
npm test
```

---

## Windows app

Download `qa-setup-vX.Y.Z-win-x64.exe` from the release and run it. It installs for your user (no admin), adds a Start menu shortcut and fetches the checking browser. Start **Website QA** from the Start menu. The installer is not code-signed yet, so Windows SmartScreen may warn: choose *More info*, then *Run anyway*. Command-line use stays in the ZIP (`install.ps1`).

## Rust Workspace & Target CLI (`qa`)

Run Rust checks (`qa-core` + workspace compilation):

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### Target CLI Commands (`crates/qa-server` — Issue `#11`)

| Command | Purpose |
| :--- | :--- |
| `qa version` | Print tool, runtime, and Playwright versions (`npm run qa -- version` works today). |
| `qa setup` | Download pinned Playwright Chromium headless shell into `%LOCALAPPDATA%\ms-playwright` and pinned-SHA256 `gitleaks` into `%LOCALAPPDATA%\qa\`. |
| `qa doctor` | Check OS, writable paths, Chromium availability, per-agent LLM connectivity/keys, and `127.0.0.1:0` proxy binding. |
| `qa lint-doc --doc qa-doc.md` | Validate front matter, 7 ordered sections, `FR-`/`SR-`/`DR-` syntax, token limit (~8,000), and zero secret literals (`qa_core::doc::parse`). |
| `qa run --doc qa-doc.md` | Run full pipeline with `--out`, `--env-file .env`, `--no-ai`, `--rules-dir`, `--roles-dir`, `--functional-model`, `--security-model`, `--report-model`, `--browser-channel msedge`, `--browser-path`. |

### HTTP API Gateway (`qa serve` — Issue `#11`)

| Endpoint | Purpose |
| :--- | :--- |
| `POST /v1/runs` | Start a new QA & safety check run. |
| `GET /v1/runs/{id}` | Poll run state, verdicts, and telemetry (`run.json`). |
| `GET /v1/runs/{id}/report` | Retrieve generated `report.html`. |
| `POST /v1/runs/{id}/cancel` | Gracefully abort an active run and write an `INCOMPLETE` report. |
| `GET /health/*` | Gateway and worker health checks (`--mode microservices`). |

---

## Per-Agent LLM Setup (`qa.toml` + `.env`)

All three agents (`functional`, `security`, `report`) can share **one model** (`[model.default]`) or use **separate per-agent models/providers** (`ollama`, `groq`, `openai`, `anthropic`, `bedrock`):

1. Copy [qa.toml.example](qa.toml.example) to `qa.toml` and configure `[model.default]` (plus optional `[model.functional]`, `[model.security]`, `[model.report]`).
2. Copy [.env.example](.env.example) to `.env` (gitignored) and populate only the provider key(s) and test account credentials you use (`GROQ_API_KEY`, `TEST_USER_EMAIL`, `TEST_USER_PASS`, etc.). Pass `--env-file .env` on Windows.
3. Copy [templates/qa-doc.md](templates/qa-doc.md) to `qa-doc.md` following [docs/WRITING_TEST_DOCS.md](docs/WRITING_TEST_DOCS.md).

---

## Documentation Map

| Document | Purpose |
| :--- | :--- |
| [SOUL.md](SOUL.md) | System-wide identity, core rules, and safety boundaries |
| [ARCHITECTURE.md](ARCHITECTURE.md) | 7-crate Rust DAG, Rig `0.47.1` Option B topology, Playwright sidecar, 4-layer defense |
| [SPEC.md](SPEC.md) | Authoritative summary of `qa-doc.md`, `qa.toml`, tiers `L1`–`L3`, `RoleAck`/`DocAck`/`ReportAck` |
| [SKILLS.md](SKILLS.md) | Index of the 3 agent skills (`functional`, `security`, `report`) and invocation contracts |
| [AGENTS.md](AGENTS.md) | Conventions for AI coding and review assistants working in this repository |
| [docs/WRITING_TEST_DOCS.md](docs/WRITING_TEST_DOCS.md) | Owner guide for authoring valid `qa-doc.md` files |
| [templates/qa-doc.md](templates/qa-doc.md) | Ready-to-copy `qa-doc.md` template |
| [crates/qa-agents/roles/README.md](crates/qa-agents/roles/README.md) | `TEAM_SOUL.md` + 11-file role-pack architecture (`#2`, `#4`) |
| [docs/APP.md](docs/APP.md) & [docs/PROGRESS.md](docs/PROGRESS.md) | Current implementation state and milestone progress |
