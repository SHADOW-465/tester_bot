# Website QA & Safety Checker: how the app works
Last checked against the code: 2026-12-25 (steps 1 to 3 built, no AI; later rows are still the plan in docs/design/)

## What it does
A command-line tool that checks a web app its owner controls and writes one plain-language HTML report. Code decides pass or fail. Two AI agents only suggest tests and explain the results.

## Who uses it
The app's owner, testing their own localhost, staging or live site. The first user is Showmik.

## Features
| Feature | Spec | State |
| - | - | - |
| Guard: request filter + proxy + private-address block | specs/mvp-steps-1-3.md, specs/qa-guard.md | in use: TypeScript (src/guard.ts, src/browser.ts), tested on HTTP only. Rust version built in crates/qa-guard (filter, ownership check, proxy with address pinning); the tool switches to it in #9 |
| Test document loader and linter (qa-doc.md) | specs/qa-core.md | library built in Rust (crates/qa-core/src/doc.rs). The `qa lint-doc` command comes with issue #11 |
| Shared types, qa.toml config and the checks on agent answers | specs/qa-core.md | library built in Rust (crates/qa-core). Nothing uses it yet |
| Per-agent model hub, hooks, redaction and cassette replay | specs/qa-llm.md | library built in Rust (crates/qa-llm). Ready for agents (#10) and CLI (#11) |
| Profile and rule engine (app types, factors, tiers L1 to L3) | specs/qa-rules.md | library built in Rust (crates/qa-rules, rule packs in rules/). The tool uses it from #9 |
| Checks without AI: crawler, headers, cookies, exposed files, TLS redirect, HTML report | specs/mvp-steps-1-3.md | built (src/checks.ts, src/report.ts). OSV and gitleaks not built |
| Runner: steps and asserts, crawler, fixed checks, local checks, fallback report | specs/qa-runner.md, specs/qa-runner-local-checks.md, specs/qa-runner-fallback-report.md | built in Rust (crates/qa-runner) with a Node Playwright sidecar (services/playwright-runner/main.ts), in PR #25. The CLI uses it from #11 |
| Functional, Security and Report agents (`RoleAck`, `DocAck`, `ReportAck`) | specs/qa-agents.md | library built in Rust (crates/qa-agents): compile-time and `--roles-dir` pack checks, Rig `=0.47.1` microservices, Axum routers and offline cassette replay; CLI wiring waits on #11 |
| The `qa` command and web API: run, serve, lint-doc, setup, doctor, version | specs/qa-server.md | built in Rust (crates/qa-server): `cargo run -p qa-server --bin qa -- run --doc qa-doc.md --no-ai`. The TypeScript tool in `src/` still exists until it is retired |
| Golden evaluation suite, reference YAML cases (`tests/cases/`), and Done Criteria integration tests | specs/qa-eval.md | built (`eval/RUBRIC.md`, `eval/requests.yaml`, `eval/juice_shop_expected.yaml`, `eval/run_eval.py`, 13 `tests/cases/*.yaml` files, and `crates/qa-server/tests/eval_done_criteria.rs`) |
| Windows release ZIP with qa setup, doctor and version | specs/windows-release.md (not written) | partly built: `qa version` works, and .github/workflows/cd.yml builds the ZIP and runs it against the fixture site from a read-only folder. No release yet. setup and doctor are planned |

## Main user flows (built today: only the first line of flow 1)
0. Today: `npm run qa -- run --url http://localhost:3000` > ownership check (live sites only) > crawl through the guard > header, cookie, exposed-file and TLS checks > run.json + report.html. Try it: `npm run fixture` in one terminal, then `npm run qa -- run --url http://localhost:4000`
1. Run: `qa run --doc qa-doc.md` > config and ownership check > doc lint and hash > crawl through the guard > profile and tier > agents return DocAck and cases > code checks them (the gate) > run functional cases, then security cases > verdict > report.html
2. First setup: unzip > `qa setup` (browser, gitleaks) > `qa doctor`
3. Write the test document: copy templates/qa-doc.md > fill it in following docs/WRITING_TEST_DOCS.md > `qa lint-doc`

## Parts and how they connect
```
CLI -> scope (ownership, hosts, mode) -> doc loader -> crawler -> profile -> rules
rules + doc -> Functional agent, Security agent -> gate -> runner + fixed checks
runner / checks / crawler -> Playwright Chromium -> guard filter -> guard proxy -> your site
results -> run.json -> verdict (severity vs tier) -> AI explains -> report.html
```
Full diagrams: docs/design/plan_v3.md sections 6 and 7.

## The Rust workspace (in progress)
The product is moving to Rust, issue by issue. Today `crates/qa-core` (#3), `crates/qa-guard` (#5), `crates/qa-rules` (#7), `crates/qa-llm` (#8), `crates/qa-runner` (#9, with the Node sidecar in `services/playwright-runner/`) `crates/qa-agents` (#10) and `crates/qa-server` (#11, the `qa` command and web API) have code. The working tool is still the TypeScript one in `src/`.

## Where data lives
- Project folder: qa.config.yaml, qa-doc.md, tests/cases/*.yaml
- Output: ./qa-runs/<id>/ holds run.json (saved after every step), cases/, report.html and screenshots
- Cache: %LOCALAPPDATA%\qa\ and %LOCALAPPDATA%\ms-playwright (browser, gitleaks)
- Outside services: Groq (page structure and findings only, never source code), OSV (package names and versions)

## Where it runs
On the user's Windows 11 machine. Release (docs/specs/release-pipeline.md, built by `.github/workflows/cd.yml` on a `v*` tag, not yet run): `qa-vX.Y.Z-win-x64.zip` (qa.exe, node.exe, the browser sidecar) and `qa-research-vX.Y.Z-win-x64.zip` (camofox-browser plus Camoufox, docs/specs/camoufox-release.md), with `checksums.txt` and build attestation. On Linux, `deploy/` runs `qa serve` as one container or one systemd service.

`qa app` opens a desktop window (spec: docs/specs/desktop-app.md): the same `qa.exe` serves a page on 127.0.0.1 and opens it in an Edge or Chrome app window with its own profile folder. It can start a check on a website, show the run, show the report and the history, and show what is installed. It has no research step, plan approval, model picker or .md/.docx download yet. docs/design/ui-mockup.html is the design mockup with sample data and shows those later parts; its Home page, plan approval, per-test models, Camoufox research and .pdf/.docx download show how it could work; none of that is built.

Windows install (spec: docs/specs/windows-installer.md): `qa-setup-vX.Y.Z-win-x64.exe` installs for the current user (no admin) to `%LOCALAPPDATA%\Programs\Website QA`, adds a Start menu shortcut and an optional desktop shortcut, and runs `qa setup`. The shortcuts start `qa-app.exe`, a launcher with no console window that runs `qa.exe app` hidden and shows a message box if it fails. The uninstaller is in Settings > Apps and keeps run history and browsers in `%LOCALAPPDATA%\qa`. The installer is unsigned, so SmartScreen warns on first run. It does not change `PATH`.

## Fragile or untested areas
- The Rust toolchain in CI is the current stable one, not pinned, so a new Clippy lint can turn CI red without a code change
- Ownership match on a real live site is untested (tests only reach the refusal paths; the proxy refuses loopback addresses)
- Severity is fixed per rule (no tiers yet). Console and failed-request findings can duplicate each other
- Not tested yet in the guard: HTTPS sites, private address blocking, WebRTC, downloads, listed outside services
- Read-only mode trusts that GET is harmless
- Whether Smart App Control allows the qa.cmd launcher
