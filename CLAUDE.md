# Start of every session
1. Read docs/PROGRESS.md, docs/APP.md and the spec for the task
2. git pull, then git log -10
3. Run the app and the tests before changing anything; note anything already broken in docs/PROGRESS.md

# Project
- Website QA & Safety Checker: a command-line tool that checks a web app its owner controls and writes one HTML report
- Design lives in docs/design/: spec_v2.md (base spec) and plan_v3.md (rules, agents, test docs, Windows release). Read both before writing a spec
- Product code in src/ (guard, checks, report, cli), tests in tests/. Runs .ts directly on Node 24+; no build step. A Rust rewrite is under way in crates/, one GitHub issue at a time
- "Agents" means two things here: the product's Functional and Security agents (agents/<name>/soul.md, skill.md) and Claude Code's helpers (.claude/agents/tester.md, reviewer.md). Don't mix them up

# Commands
- Install: npm install (needs a Chromium in %LOCALAPPDATA%ms-playwright, or pass --browser)
- Run locally: npm run qa -- run --url http://localhost:4000 (try it on the fixture: npm run fixture)
- Test all / one file: npm test / node --test tests/qa.test.ts
- Lint / typecheck: npm run typecheck
- Rust (crates/): cargo test -p qa-core; cargo clippy --workspace --all-targets --locked -- -D warnings; cargo fmt --all --check. Needs a linker (on Windows, the Visual Studio C++ build tools)

# Workflow
- No code without a spec in docs/specs/; tests come from its numbered criteria
- Never edit acceptance tests to make them pass; if one looks wrong, stop and ask
- Work on a branch and open a draft PR by default; push to main only when I explicitly say so
- Not done until docs/APP.md, the spec, docs/FEATURES.json, docs/CHANGELOG.md and docs/PROGRESS.md match the code
- Any choice between tools or approaches: show me the options and log my decision in docs/DECISIONS.md
- A row marked Proposed in docs/DECISIONS.md is not agreed yet. Ask before building on it
- Read the Taste rules in docs/PLAYBOOK.md before building anything people will see

# Product rules that must never break
- Code decides every pass or fail. The AI only plans steps and explains results
- Every network request goes through the guard (filter + proxy). Nothing gets a private route out
- Never send source code or unmasked secrets to the AI. API keys come from env vars and are never saved

# Gotchas
- Before committing after a merge, run `grep -rn "^<<<<<<<" .`; a failed script step inside a `&&` chain once let marker lines get committed
- Test the AI path with a real model (Ollama on Colab, or a free Groq key), not only canned answers; canned answers hid three bugs
- [add a line here each time Claude repeats a mistake]
