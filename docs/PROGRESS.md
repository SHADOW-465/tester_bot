# Progress
Updated at the end of every session.

## In progress
- Build steps 1 to 3 (guard, checks without AI, report) are built on branch mvp-steps-1-3 and wait for Showmik to try them on a real app of theirs. Spec: docs/specs/mvp-steps-1-3.md (status draft)

## Next up
1. Showmik runs it on one of their own apps and judges the report (plan_v3 step 3). If not useful, stop
2. Commit the branch and open a draft PR (nothing is committed yet)
3. Untested in the guard: HTTPS, WebRTC, downloads, listed outside services. Then step 2 of plan_v3 (doc loader and linter)

## Known broken
- Nothing known. 8 of 8 tests pass (npm test); HTTPS and ownership success path are not tested

## Open questions for me
- Where is scope-guard-test.mjs?
- Is this for sale? Spec v2 says to find one interested customer before going past build step 3
- Who else changes the code, and which connected tools should Claude use?
- Taste: one report or tool whose look and feel the report should copy
- Check the two signing claims (Azure excluding India, SignPath's probing-tools rule) before the signing decision

## Last session
2026-12-25 (build): wrote the spec, built the guard, crawler, checks and report, 8 tests. Showmik asked for a desktop app but chose CLI only. Prototype scope-guard-test.mjs was found in Downloads/website-qa-checker/prototypes and its approach reused. Review of the spec and the new DECISIONS row (Proposed) is needed.

## Earlier session
2026-12-25: Wrote plan v3 (rules, agents, soul.md and skill.md, test doc guide, sample cases, design). Added the Windows packaging review as v3.1. Adopted the project-starter playbook and recorded all context and decisions. Plan v3 approved; all decisions marked Agreed.
