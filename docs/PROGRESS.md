# Progress
Updated at the end of every session.

## In progress
- Issue #3 (Rust workspace and `qa-core`) is built on branch issue-3-qa-core. Spec: docs/specs/qa-core.md (status draft, with three choices to confirm)
- Build steps 1 to 3 (guard, checks without AI, report) are built on branch mvp-steps-1-3 and wait for Showmik to try them on a real app of theirs. Spec: docs/specs/mvp-steps-1-3.md (status draft)

## Next up
- Issue #5 (`qa-guard`) is next in the solve order for SHADOW-465
1. Showmik runs it on one of their own apps and judges the report (plan_v3 step 3). If not useful, stop
2. Done: the MVP is on main
3. Untested in the guard: HTTPS, WebRTC, downloads, listed outside services. Then step 2 of plan_v3 (doc loader and linter)

## Known broken
- Nothing known. 8 of 8 tests pass (npm test); HTTPS and ownership success path are not tested

## Open questions for me
- Issue #3 cites types and sections of plan_v3 that the copy in docs/design/ does not have. Is there a newer plan to commit?
- Rust does not build on the dev laptop: the Visual Studio C++ build tools are missing. Install them, or keep using Colab?
- Is this for sale? Spec v2 says to find one interested customer before going past build step 3
- Who else changes the code, and which connected tools should Claude use?
- Taste: one report or tool whose look and feel the report should copy
- Check the two signing claims (Azure excluding India, SignPath's probing-tools rule) before the signing decision

## Last session
2026-12-25 (issue #3): decided on Rust as the GitHub issues say. Built the workspace and `qa-core` from the issue and the role packs. Compiled and tested in a Google Colab notebook (Linux) because the laptop has no linker, so nothing has been run on Windows yet.

## Earlier session
2026-12-25 (build): wrote the spec, built the guard, crawler, checks and report, 8 tests. Showmik asked for a desktop app but chose CLI only. Prototype scope-guard-test.mjs was found in Downloads/website-qa-checker/prototypes and its approach reused. Review of the spec and the new DECISIONS row (Proposed) is needed.

## Earlier session
2026-12-25: Wrote plan v3 (rules, agents, soul.md and skill.md, test doc guide, sample cases, design). Added the Windows packaging review as v3.1. Adopted the project-starter playbook and recorded all context and decisions. Plan v3 approved; all decisions marked Agreed.
