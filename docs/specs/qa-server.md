# Spec: qa-server, the `qa` command and the web API (issue #11)
Date: 2026-12-25   Status: draft

## My rough points (written before the interview)
Taken from issue #11, plan_v3 sections 7 to 10, the specs of #5, #7, #8, #9 and #10, and the TypeScript CLI in `src/cli.ts` and `src/run.ts` that this replaces. Showmik chose clap for the command line (docs/DECISIONS.md).

## What and why
This is where everything built so far gets joined into one working tool. `qa run` takes a test document and a URL, checks the site through the guard, asks the AI agents for test plans and a report (or skips them with `--no-ai`), and writes `report.html` and `run.json`. `qa serve` offers the same run over a small web API. The other commands (`version`, `setup`, `doctor`, `lint-doc`) help the owner get ready. Code decides every result; the AI only plans and explains.

## The pipeline (`qa run`)
In order: read the config and doc, check ownership, load rules and role packs, start the guard, browser and crawler, work out the profile and tier, plan with the AI (or use the built-in plan), run functional cases, save the login, run security cases, run the fixed checks and the folder checks, decide every verdict with `qa-rules`, then write the report. `run.json` is written after every step.

## Acceptance criteria
### 1. Run files (`store.rs`)
1.1 Each run gets a folder `<out>/<id>/`, where the ID is 14 digits (`YYYYMMDDHHMMSS`), plus `-2`, `-3` and so on if that folder already exists. The default `<out>` is `./qa-runs`. Folder paths use forward slashes in everything written to disk
1.2 `run.json` is written atomically (temp file in the same folder, then rename). A crash never leaves half a file
1.3 `run.json` holds: run ID, state, note, start and end time, mode, base URL (without any login or query), doc hash, profile, every verdict, the blocked requests, the crawl map, requests used, `doc_coverage_incomplete`, `report_fallback_used`, `custom_roles`, `custom_rules`, rule pack hashes, role pack hashes, and per-agent model records (provider, model ID, fallback used, input and output tokens). It never holds a key, password, cookie value or the ownership code
1.4 `RunRecord` from `qa-core` can be read back out of `run.json`, so `verify_report` can check a report against it

### 2. The pipeline (`pipeline.rs`)
2.1 `run_pipeline(options, cancel)` returns the final state: `completed`, `incomplete`, `rejected` or `failed`, and always leaves `run.json` and `report.html` behind
2.2 A live site without a code, or with the wrong code, ends `rejected` before any request to it, and the report says why
2.3 `--no-ai` runs end to end: built-in plans, no model calls, no API key needed, and the fallback report. The report states that no AI was used
2.4 One shared model for all three agents, and separate `--functional-model`, `--security-model`, `--report-model` choices, both work. Offline, the model hub is built for both setups (`qa-llm`'s tests) and the pipeline runs with canned agent answers, so there are zero network calls. A run against a real model is not part of the tests
2.5 If the report agent fails its checks twice, the fallback report is used and `REPORT FALLBACK USED` shows. If planning fails twice, the built-in plan is used and `DOC COVERAGE INCOMPLETE` shows
2.6 `--rules-dir` and `--roles-dir` set `CUSTOM RULES` and `CUSTOM ROLES` when they change anything
2.7 Budgets: pages, requests and total seconds. Hitting one ends the run `incomplete` with the reason, and the report still gets written
2.8 The verdict for every case and check comes from `qa_rules::decide`, and the overall outcome from `qa_core::verify::overall_status`. Nothing the AI writes can change either
2.9 The exit code is 0 for a passed run, 1 if the run failed at the tier threshold, 2 for `rejected`, `failed`, or a usage error, and 3 for `incomplete`
2.10 The two planners together get a third of `--max-seconds`. If they run out, the run carries on without AI cases: the built-in checks still run, the report shows DOC COVERAGE INCOMPLETE, and the run is not cut short
2.11 The report agent gets a third of `--max-seconds`. If it runs out, the report that code writes is used and the report says REPORT FALLBACK USED

### 3. Stopping (Ctrl+C)
3.1 Ctrl+C stops the sidecar and browser, marks the run `incomplete` with the note "Stopped by the user (Ctrl+C)", writes `run.json` and `report.html`, and exits. A second Ctrl+C exits at once
3.2 No `chrome-headless-shell.exe` (or other Chromium) process is left running afterwards (tested with a real browser)

### 4. Commands (`cli.rs`, `setup.rs`, `doctor.rs`, `lint.rs`)
4.1 `qa version` prints the tool, Node and Playwright versions
4.2 `qa lint-doc <file>` prints every problem with its line number (from `qa_core::doc::parse`), the document hash on success, and exits 0 or 2
4.3 `qa setup` downloads Playwright's Chromium and gitleaks into `%LOCALAPPDATA%\ms-playwright` and `%LOCALAPPDATA%\qa\`, checks gitleaks against its pinned SHA-256 (`qa_runner::local::GITLEAKS_SHA256`) before using it, skips what is already there, and never leaves a half-downloaded file
4.4 `qa doctor` checks the operating system, that the output and cache folders are writable, that Chromium is present, that each agent's model can be reached and its key is set (without ever printing the key), and that the guard's proxy can listen on `127.0.0.1`. Each line says OK, WARN or FAIL, and it exits 2 if anything FAILs
4.5 `qa run` accepts `--url`, `--doc`, `--out`, `--config`, `--env-file`, `--no-ai`, `--rules-dir`, `--roles-dir`, `--functional-model`, `--security-model`, `--report-model`, `--browser-path`, `--browser-channel`, `--code`, `--mode`, `--allow`, `--max-pages`, `--max-requests` and `--max-seconds`
4.6 A missing or wrong option gives a clear message and exit code 2, never a crash

### 5. The web API (`serve.rs`, `qa serve`)
5.1 `POST /v1/runs` starts a run from `{ "doc": "<qa-doc.md text>", "url"?, "no_ai"?, "code"? }` and answers `202` with `{ "id": "..." }`. The API never reads a file path from a request
5.2 `GET /v1/runs/{id}` gives the state and progress, `GET /v1/runs/{id}/report` gives `report.html` once it exists (`404` before), and `POST /v1/runs/{id}/cancel` stops a run the same way Ctrl+C does
5.3 `GET /health`, `/health/live` and `/health/ready` answer without a token. Everything else needs `Authorization: Bearer <token>`, and a missing or wrong token gets `401`. The token comes from `QA_API_TOKEN` or `--token-file`, never from the command line, and the server refuses to start without one
5.4 At most N runs at once (default 2); the next gets `429`. A caller that sends more than 30 requests a minute gets `429`. A request that takes more than 30 seconds to be answered gets `504`
5.5 `qa serve` listens on `127.0.0.1` unless told otherwise. It writes the same run files as `qa run`
5.6 `--mode microservices` calls the three agent services over HTTP (`qa_agents::HttpAgentClient`); the default runs them in the same process

### 6. Checks
6.1 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked` and `npm run typecheck` pass (CI runs them on Windows)

## Notes
- `--max-seconds` bounds the whole run; the crawl gets a quarter of it, the planners a third and the report agent a third (never less than 2 seconds)
- A run is `running` as soon as its folder exists, so `GET /v1/runs/{id}` works right after `POST /v1/runs`
- The old TypeScript CLI also had `qa code` (print a new ownership code). It is not in this issue's command list, so it is not built: any random text can be the code
- The dependency check in `qa serve` is off: requests carry no project folder

## Out of scope
- Docker, systemd and the release ZIP (#13)
- Running the TypeScript CLI in `src/`: it stays until this one has replaced it, and removing it is a separate step
- Letting read-only runs send POST to outside services such as OSV (saved in docs/FUTURE_DECISIONS.md)

## Choices to confirm
- Exit codes in 2.9
- The API takes the document text, not a path (5.1), so a caller can't make the server read files
- 30 requests a minute and 2 runs at once as the defaults (5.4)
