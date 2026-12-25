# Prompts

## 1. Set up the playbook (new project, after /init)
Interview me about this project one question at a time. Look at the code first and skip anything you can answer from it.
Ask: what it does and who uses it; what "working" means to a user; what's out of scope; where it runs and how changes
reach users; who else changes the code; decisions already made and why; secrets (names only); commands to install,
run, test, lint and build; files to copy and patterns not to copy; allowed and banned libraries; what must never happen;
what has gone wrong before; how I check a change by eye; and what great looks like (one product or page whose feel I'd copy).
Then fill in docs/PLAYBOOK.md, docs/APP.md and the [fill in] lines of CLAUDE.md, keeping CLAUDE.md under 60 lines
with only what you can't find in the code.

## 2. Spec a feature (plan mode: Shift+Tab)
Here are my rough points: <3 to 5 points>.
Interview me about <feature> until you could write the spec, then write it to docs/specs/<feature>.md
using docs/specs/_TEMPLATE.md, with numbered acceptance criteria.

## 3. Build (after /clear)
Have the tester subagent write failing tests from the criteria in docs/specs/<feature>.md and add them to
docs/FEATURES.json. Then build until the tests pass. Show me the test command and its output.
Then update docs/APP.md, docs/CHANGELOG.md and docs/PROGRESS.md.

## 4. Review
Have the reviewer subagent check the changed files against docs/specs/<feature>.md, the Taste rules and the docs.
Report correctness, taste and docs gaps only, skip style.

## 5. Show me my options
I need to decide <the choice>. Today I use <current option, if any>.
Search the web, since tools change fast. Give me the 3 or 4 real options today. For each: what it's best at,
what it costs at my size, how hard it is to set up and to leave later, and what would make me pick it.
Say which you'd pick for this project and why, using docs/APP.md and docs/DECISIONS.md. Don't change any code.
When I choose, add one line to docs/DECISIONS.md with today's date, the options, my reason, and when to reconsider.

## 6. Explain the app to me
Read docs/APP.md, docs/PROGRESS.md, docs/DECISIONS.md, the last 20 commits and the code.
Explain this app to me as if I just joined: what it does for users, the main user flows step by step, the parts and
how they connect (draw a simple text diagram), where data is stored, what changed recently, and what is fragile or untested.
Then list every place where docs/APP.md disagrees with the code, and fix the doc. Don't change any code.
Finish by asking me 5 short questions to check I understand it, and tell me what I got wrong.

## 7. Monthly strong-example check
Here is a strong example: <file or link>. Here is my latest work: <file or link>.
Don't rewrite mine. List the exact differences between the two, then turn them into 5 short rules I can check myself, one line each.

## 8. After a mistake
That went wrong because <what happened>. Add a row to docs/ISSUES.md. If this is the second time,
suggest one plain line for CLAUDE.md, or a hook if it must never happen.

## 9. Stop hook (add once your test command works)
Add this inside .claude/settings.json, next to "permissions", with your real test command.
Claude then can't finish a turn while the tests fail.

    "hooks": {
      "Stop": [
        { "hooks": [ { "type": "command", "command": "npm test 1>&2 || exit 2" } ] }
      ]
    }
