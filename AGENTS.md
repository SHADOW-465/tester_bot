# AGENTS — Repository Conventions for AI Coding & Review Agents

This file guides AI coding, testing, and review assistants working in `tester_bot`. Read [CLAUDE.md](CLAUDE.md), [docs/APP.md](docs/APP.md), [docs/PROGRESS.md](docs/PROGRESS.md), and [docs/PLAYBOOK.md](docs/PLAYBOOK.md) at the start of every session.

---

## 1. Do Not Confuse Product Agents with Coding Agents

| Term | Where It Lives | Purpose |
| :--- | :--- | :--- |
| **Product QA Agents** (`functional`, `security`, `report`) | [crates/qa-agents/roles/](crates/qa-agents/roles/README.md) | Runtime LLM roles inside the Website QA & Safety Checker product (`qa-agent-functional`, `qa-agent-security`, `qa-agent-report`). |
| **Coding / Review Assistants** | Developer tooling (this repo's workflow) | Agents editing source code, specs, role packs, and tests inside `tester_bot`. |

---

## 2. Core Engineering Rules (`CLAUDE.md` & `docs/PLAYBOOK.md`)

1. **Spec Before Code:** Write or confirm a numbered acceptance spec in `docs/specs/` before implementing new code (`docs/specs/_TEMPLATE.md`). Never weaken or edit acceptance tests just to make failing code pass.
2. **Preserve Existing Documentation:** Keep unrelated comments and docstrings intact. Update [docs/APP.md](docs/APP.md), [docs/FEATURES.json](docs/FEATURES.json), [docs/CHANGELOG.md](docs/CHANGELOG.md), [docs/PROGRESS.md](docs/PROGRESS.md), and the relevant spec alongside code changes.
3. **Log Decisions & Mistakes:** Record tool/architecture choices in [docs/DECISIONS.md](docs/DECISIONS.md) (do not build on `Proposed` rows without owner confirmation). Log mistakes in [docs/ISSUES.md](docs/ISSUES.md).
4. **Never Touch Secrets:** Never read `.env` files, never commit secrets, and use `${ENV}` placeholders in all docs, templates, and tests.
5. **Product Invariants That Must Never Break:**
   - Deterministic code decides every pass/fail; AI only plans steps and explains results.
   - Every network request goes through `qa-guard` (filter + proxy + DNS private-IP check).
   - Source code and unmasked secrets are never sent to AI providers.

---

## 3. Role Pack & Cross-Platform File Rules

- All files under [crates/qa-agents/roles/](crates/qa-agents/roles/README.md) (`TEAM_SOUL.md` and all 11 files per agent) MUST remain **non-empty, UTF-8 without BOM, LF (`\n`) normalized**, and free of secret literals.
- Worked JSON examples in `crates/qa-agents/roles/*/examples.md` are directly parsed and round-trip tested by `crates/qa-core/src/types.rs` (`c4_1`) and `crates/qa-core/src/verify.rs` (`c5_5`). Always run `cargo test --workspace` after editing any role file or `qa-core` schema.

---

## 4. Verification Commands

Run all relevant checks after your final edit:

```powershell
# Rust workspace checks
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# TypeScript MVP checks (requires npm install + Playwright Chromium)
npm run typecheck
npm test
```

---

## 5. Git & PR Workflow

- Work on a branch (or the currently assigned task branch without pushing directly to `main` unless explicitly instructed) and keep PR descriptions aligned with [.github/pull_request_template.md](.github/pull_request_template.md).
- Verify CI checks pass (`Hygiene`, `Typecheck`, `Test (Windows)`, `CI Gate`) before merging, and verify the linked GitHub issue is closed after merge.
