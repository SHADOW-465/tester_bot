# PLAYBOOK: Website QA & Safety Checker
Last reviewed: 2026-12-25

## 1. Purpose
- What it is: a command-line tool. You give it a URL and an optional project folder, and it writes one plain-language HTML report on QA and basic security
- Who uses it: first, Showmik testing their own apps (spec v2). If it is to be sold, find one interested customer before going past build step 3
- What "working" means for users: one report that is useful on a real app of theirs, where every finding has evidence and a rule or requirement ID, and no request leaves the allowed scope
- Out of scope: running cloned repos, nuclei, exploiting bugs, scanning sites you don't own. Not a penetration test, and not the full OWASP Top 10

## 2. Facts Claude can't see in the code
- Stack and where it runs: the working tool is TypeScript run directly by Node (24 on the dev laptop and in CI, 26 LTS planned for release) with Playwright Chromium. It is moving to Rust one GitHub issue at a time (7 crates in crates/, edition 2024), keeping a Node Playwright sidecar for the browser. No AI is wired in yet. It runs locally on Windows 11. See docs/DECISIONS.md
- Branches: `main` is the default branch, so "Closes #N" in a PR closes the issue when it merges. `main` is protected: a PR can merge only when the "CI Gate" check passes. Admins (SHADOW-465) can still push to it directly; others go through a PR. No force pushes or deleting `main`
- How changes reach users (deploy): planned as a GitHub Release ZIP for win-x64 (plan_v3 section 10). Nothing is released yet. Pushing a `v*` tag runs .github/workflows/cd.yml: it runs CI, builds the ZIP, does a real run from the unpacked ZIP and then makes a draft release. It can also be started by hand (Actions > CD > Run workflow) to build and test the ZIP without releasing. The release step has never run
- Who else changes the code: two GitHub accounts, going by issue assignment. SHADOW-465 has #3, 5, 7, 9, 11 and 13 (Rust core); prithivi-007-AI has #2, 4, 6, 8, 10 and 12 (role docs, AI, evaluation)
- Secrets and env vars (names only): GROQ_API_KEY, TEST_USER_EMAIL, TEST_USER_PASS, plus any test account names listed in qa-doc.md
- Knowledge base: docs/ (APP.md, specs/, FEATURES.json, DECISIONS.md, CHANGELOG.md, PROGRESS.md) and docs/design/ (spec_v2.md, plan_v3.md)

## 3. Decisions (full list in docs/DECISIONS.md)
Plan v3, which includes spec v2, was approved on 2026-12-25, so every row from the plan is Agreed. Rows added since then can still be Proposed: check the Status column before building on one. The key ones: a Rust core with a Node Playwright sidecar (replaces "TypeScript on Node"); Playwright Chromium, not Camofox; one Groq model; "AI plans, code decides"; full and read-only modes with an ownership code; two planner agents with a DocAck gate; strictness tiers L1 to L3; a ZIP with the signed node.exe for Windows.

## 4. Commands (Claude's check)
- Install: npm install
- Run locally: npm run qa -- run --url <url>
- Test all / one file: npm test / node --test tests/qa.test.ts
- Lint / typecheck: npm run typecheck
- Build: none for the TypeScript tool (Node runs the .ts files)
- Rust format: cargo fmt --all --check
- Rust lint: cargo clippy --workspace --all-targets --locked -- -D warnings
- Rust tests: cargo test -p qa-core --locked (or --workspace). The end-to-end tests need `npm ci` and `npx playwright-core install chromium` first
- Run the Rust tool: cargo run -p qa-server --bin qa -- run --doc qa-doc.md --no-ai (needs a linker, so on this laptop CI is the way to try it)
- Rust lint and tests need a linker. On Windows that is the Visual Studio C++ build tools, which the dev laptop doesn't have. CI runs all three on Windows (the "Rust (Windows)" job), so a PR is enough to check them

## 5. Toolbox
- Files and components to copy: scope-guard-test.mjs (the guard prototype; location to confirm)
- Patterns not to copy: an AI driving the browser live; the AI setting pass or fail; any network path that skips the guard
- Libraries allowed (TypeScript): playwright-core, @axe-core/playwright, zod, yaml, gray-matter, remark-parse, ipaddr.js. Everything else is Node's standard library
- Libraries in use (Rust): rig (pinned to 0.47.1), serde, serde_json, serde_yaml_ng, toml, sha2, regex, schemars, thiserror. The `qa-core` choices are still Proposed in docs/DECISIONS.md
- Libraries banned: Camofox and other bot-evasion browsers, UPX and other EXE packers, extra AI providers (for now)
- Skills: /start-session, /new-feature, /options, /explain-app (planned; no .claude/ folder is in the repo yet)
- Agents: tester (tests from the spec), reviewer (spec, taste and docs check) (planned, same reason)
- Connected tools (CLI or MCP): [ask]

## 6. Rules
### Guidelines (in CLAUDE.md, Claude may judge)
- For the Rust rewrite, follow the "Solve Order" at the top of each GitHub issue. For everything else, follow the build order in plan_v3 section 9. Don't start AI work before step 3 shows the report is useful
### Hard rules (meant for .claude/settings.json; that file isn't in the repo, so nothing enforces them yet)
- Never read .env files
- Ask before git push

## 7. Taste rules (what good looks like here, in my words)
Claude reads these before building; the reviewer checks every change against them.
### From fixes I kept making
- [none yet]
### From strong examples
- Example studied: [ask: one report or tool whose feel to copy]
- [rule I can check myself]
### Before I keep a draft
- Would I pay a stranger for this as it stands? If not, name what's missing and add a rule.

## 8. Done checklist
- [ ] My 3 to 5 rough points written before the spec interview
- [ ] Spec in docs/specs/ with numbered acceptance criteria
- [ ] Tests written from those criteria by the tester before the build, and passing (output pasted)
- [ ] Lint and typecheck clean, and CI green on the PR (it covers TypeScript and Rust)
- [ ] App clicked through against the spec, with a screenshot of each changed screen
- [ ] Reviewer found no gaps against the spec, the taste rules or the docs
- [ ] Docs match the code: APP.md, the spec, FEATURES.json, CHANGELOG.md and PROGRESS.md updated in the same PR
- [ ] Any choice between tools or approaches logged in DECISIONS.md
- [ ] Passes the "would I pay for this" check
- [ ] Draft PR with Before and After
- [ ] Preview deploy checked
- [ ] ISSUES.md updated if anything went wrong
- [ ] After the merge: CI on `main` passed and the GitHub issue is closed

## 9. Issue log
See docs/ISSUES.md

## 10. How to fix the playbook, not the chat
1. Log every mistake in docs/ISSUES.md, even small ones.
2. Same mistake twice: add one plain line to CLAUDE.md under Gotchas.
3. Claude ignored a CLAUDE.md line twice, or it must never happen: move it to a hook or deny rule in .claude/settings.json.
4. A task you explain the same way every time: save it as a skill in .claude/skills/<name>/SKILL.md.
5. Every Friday (20 minutes): read ISSUES.md, promote repeats, run /explain-app to catch docs that drifted.
6. Once a month: delete lines Claude no longer needs, and run the strong-example check in docs/PROMPTS.md.

## 11. Changes to this playbook
| Date | Change | Why |
| - | - | - |
| 2026-12-25 | Adopted the project-starter playbook. Filled it in from spec v2, plan v3 and the Windows review | To keep context and decisions in the repo instead of in chat |
| 2026-12-25 | Plan v3 approved; all decisions changed to Agreed | Approval given in chat |
| 2026-12-25 | Updated for the Rust rewrite: stack, commands, libraries, who works on what, `main` as default branch. Marked the .claude/ rules, skills and agents as not in the repo | Issue #3 merged, and the playbook still described a TypeScript-only project |
| 2026-12-26 | Added the live-model testing lesson to ISSUES.md and CLAUDE.md Gotchas | The first real-model runs found three bugs that canned-answer tests could not |
