# Issue log
Newest first. Log every mistake, even small ones. Repeats become playbook rules.

| Date | What went wrong | Why | Fix | Playbook change |
| - | - | - | - | - |
| 2026-12-25 | Issue #3 stayed open after its PR merged to main | GitHub only closes issues from PRs into the default branch, which was still mvp-steps-1-3 | Made main the default branch and closed #3 by hand | Default branch noted in section 2; "issue is closed" added to the Done checklist |
| 2026-12-25 | The playbook said its hard rules were enforced in .claude/settings.json, but that file isn't in the repo | The playbook was filled in from the starter without checking that the files existed | Wording corrected; the rules are still not enforced | Section 6 now says so |
| 2026-12-25 | Plan v3 was asked to fit within 3 pages; adding the Windows section (v3.1) took it past that | New content was added without trimming anything | Plan approved at its current length on 2026-12-25, so no trim | None yet (first time). If it happens again, add a Gotcha: check the length limit after every edit to a plan |
