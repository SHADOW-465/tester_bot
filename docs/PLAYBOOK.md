# PLAYBOOK: Website QA & Safety Checker
Last reviewed: 2026-12-25

## 1. Purpose
- What it is: a command-line tool. You give it a URL and an optional project folder, and it writes one plain-language HTML report on QA and basic security
- Who uses it: first, Showmik testing their own apps (spec v2). If it is to be sold, find one interested customer before going past build step 3
- What "working" means for users: one report that is useful on a real app of theirs, where every finding has evidence and a rule or requirement ID, and no request leaves the allowed scope
- Out of scope: running cloned repos, nuclei, exploiting bugs, scanning sites you don't own. Not a penetration test, and not the full OWASP Top 10

## 2. Facts Claude can't see in the code
- Stack and where it runs: TypeScript on Node 26 LTS, Playwright Chromium and one Groq model. It runs locally on Windows 11. See docs/DECISIONS.md
- How changes reach users (deploy): planned as a GitHub Release ZIP for win-x64 (plan_v3 section 10). Nothing is released yet
- Who else changes the code: [ask]
- Secrets and env vars (names only): GROQ_API_KEY, TEST_USER_EMAIL, TEST_USER_PASS, plus any test account names listed in qa-doc.md
- Knowledge base: docs/ (APP.md, specs/, FEATURES.json, DECISIONS.md, CHANGELOG.md, PROGRESS.md) and docs/design/ (spec_v2.md, plan_v3.md)

## 3. Decisions (full list in docs/DECISIONS.md)
Plan v3, which includes spec v2, was approved on 2026-12-25, so all current rows are Agreed. The key ones: TypeScript and Node; Playwright Chromium, not Camofox; one Groq model; "AI plans, code decides"; full and read-only modes with an ownership code; two planner agents with a DocAck gate; strictness tiers L1 to L3; a ZIP with the signed node.exe for Windows.

## 4. Commands (Claude's check)
- Install: npm install
- Run locally: npm run qa -- run --url <url>
- Test all / one file: npm test / node --test tests/qa.test.ts
- Lint / typecheck: npm run typecheck
- Build: none yet (Node runs the .ts files)

## 5. Toolbox
- Files and components to copy: scope-guard-test.mjs (the guard prototype; location to confirm)
- Patterns not to copy: an AI driving the browser live; the AI setting pass or fail; any network path that skips the guard
- Libraries allowed: playwright-core, @axe-core/playwright, zod, yaml, gray-matter, remark-parse, ipaddr.js. Everything else is Node's standard library
- Libraries banned: Camofox and other bot-evasion browsers, UPX and other EXE packers, extra AI providers (for now)
- Skills: /start-session, /new-feature, /options, /explain-app
- Agents: tester (tests from the spec), reviewer (spec, taste and docs check)
- Connected tools (CLI or MCP): [ask]

## 6. Rules
### Guidelines (in CLAUDE.md, Claude may judge)
- Follow the build order in plan_v3 section 9. Don't start AI work before step 3 shows the report is useful
### Hard rules (enforced in .claude/settings.json)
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
- [ ] Lint and typecheck clean
- [ ] App clicked through against the spec, with a screenshot of each changed screen
- [ ] Reviewer found no gaps against the spec, the taste rules or the docs
- [ ] Docs match the code: APP.md, the spec, FEATURES.json, CHANGELOG.md and PROGRESS.md updated in the same PR
- [ ] Any choice between tools or approaches logged in DECISIONS.md
- [ ] Passes the "would I pay for this" check
- [ ] Draft PR with Before and After
- [ ] Preview deploy checked
- [ ] ISSUES.md updated if anything went wrong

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
