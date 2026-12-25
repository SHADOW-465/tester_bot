# Spec: Cargo workspace and qa-core (issue #3)
Date: 2026-12-25   Status: built (merged in PR #17; the choices below still need Showmik's OK)

## My rough points (written before the interview)
Taken from issue #3. No interview was held; the choices made without one are listed under "Choices to confirm".

## What and why
The shared Rust foundation: a 7-crate workspace, and `qa-core` with the types, strict `qa.toml` parsing, the `qa-doc.md` parser/linter/hasher and the checks that decide whether an AI answer is accepted. Every later crate compiles against it.

JSON shapes follow `crates/qa-agents/roles/*/spec.md`. If the two disagree, that is a bug.

## Acceptance criteria
### 1. Workspace
1.1 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test -p qa-core` pass
1.2 The workspace has `qa-core`, `qa-llm`, `qa-guard`, `qa-rules`, `qa-runner`, `qa-agents` and `qa-server`, on edition 2024, with `rig` pinned to `=0.47.1`

### 2. Test document (`doc.rs`)
2.1 The same doc saved with CRLF and a UTF-8 BOM gives the same SHA-256 as the LF copy
2.2 A doc with a missing, extra or out-of-order section is rejected
2.3 A doc with a secret literal is rejected, and the error never repeats the secret. `${ENV}` names are accepted
2.4 A doc over about 8,000 tokens is rejected, never cut short
2.5 A requirement line that is malformed, duplicated or in the wrong section is an error, never silently skipped
2.6 All problems are reported together, each with its line number
2.7 `test_accounts` accepts only environment variable names

### 3. Config (`config.rs`)
3.1 Unknown fields in `qa.toml` fail, at every level
3.2 `functional` and `security` can resolve to the same model or to two different ones
3.3 An override that changes the provider without naming a model fails
3.4 A config error never repeats the file's contents (someone may have pasted a key)

### 4. Test cases (`types.rs`)
4.1 The step examples in the functional and security `examples.md` files parse and validate
4.2 A functional step in a security case, an unknown step or an unknown field is rejected
4.3 Case IDs allow only `[A-Z0-9-]`, up to 64 characters, and never a Windows reserved name
4.4 A case without an assert is rejected
4.5 A security case that writes (`POST`, `PUT`, `PATCH`, `DELETE`, `probe_reflect`) must be `full` mode, and `probe_reflect` accepts only the harmless marker

### 5. Gates (`verify.rs`)
5.1 `RoleAck` fails on a wrong agent, wrong hash, `ready: false` or any of the 12 files missing
5.2 `DocAck` fails on a wrong hash, a missing section, or a summary over 20 words
5.3 At L1 every P0 must be mapped, at L2 P0 and P1, at L3 everything. One unmapped requirement at L3 is enough to reject
5.4 `DocAck` fails if it cites a test ID or a requirement that does not exist
5.5 `verify_report` accepts the worked example in the report agent's `examples.md` (with a full HTML body)
5.6 `verify_report` rejects a changed status, severity or rule ID, an invented or left-out case, wrong counts, a missing blocked host, a missing banner or a missing disclaimer
5.7 `verify_report` rejects scripts, event handlers, outside assets and secrets in the HTML

## Edge cases
- `## ` inside a fenced code block is not a section heading
- Requirement IDs mentioned in "Out of scope and known bugs" are references, not new requirements
- A failed verdict with no severity counts as over the threshold

## Out of scope
- The `qa lint-doc` command itself (#11). `qa_core::doc::parse` does the work
- Loading and hashing role packs (#10), scoring and verdicts (#7), writing `run.json` (#11)
- Host allowlisting of step targets (#5, #10)

## Choices to confirm
- Per-agent `[model.*]` blocks inherit missing fields from `[model.default]`
- The token count is an estimate (bytes / 4), because the real count depends on the provider's tokenizer
- Given/When/Then is required for `FR-` lines only. The plan's own `SR-` and `DR-` examples do not use it

## Open questions
- Issue #3 cites plan_v3 sections 3.5 and 6.3 types (`RoleAck`, `ReportOutput`) that are not in the plan_v3.md in this repo. The issue text and the role packs were used instead. Is there a newer plan to commit?
