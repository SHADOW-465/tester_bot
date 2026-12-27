# Changelog
Newest first. One line per merged change, written for users.

- 2026-12-28: First test release `v0.1.0-rc1` (draft only): installer, app ZIP, research ZIP and checksums were built, attested and attached by the release job.
- 2026-12-27: Fixed the AI agents on Groq (and other strict providers): they refused the plan format, so neither planner wrote a plan and runs fell back to the built-in checks. The plan format now asks for lists instead of free-form maps and allows `null` as one listed value; older answers still parse. Groq's free tier is still too small for a run (about 22,000 tokens a request against a 7,000 to 8,000 a minute limit).
- 2026-12-27: The research browser now really opens pages. Fixed: it listened on every network interface, could not start Camoufox on Windows, and downloaded a GeoIP database outside the guard. It now uses Camoufox 152.0.4-beta.30 (the version camofox-browser is tested with), so the research ZIP is 528 MB instead of 1.4 GB.
- 2026-12-27: Fixed `qa setup`, `qa doctor` and Settings accepting an older Chromium than the one the bundled Playwright runs (runs then failed with a missing browser). The app window no longer shows Edge's account sync notice.
- 2026-12-26: Windows installer `qa-setup-vX.Y.Z-win-x64.exe` (per user, Start menu and desktop shortcuts, icon, uninstaller) and `qa-app.exe`, a double-click launcher with no console window. Both are in the release; the installer is checked on a Windows runner (install, launch, uninstall).
- 2026-12-26: `qa app` opens a desktop window (new check, live state, report, history, setup status). The release now ships the Rust `qa.exe` plus a separate research ZIP with the Camoufox browser; `qa setup` unpacks it and `qa doctor` checks it. Added `deploy/` (Docker, systemd), `install.ps1` and `install.sh` (issue #13). The release job has not been run yet
- 2026-12-26: Decided the Windows release carries the Camoufox research browser as a second asset (`qa-research-vX.Y.Z-win-x64.zip`) and lifted the Camofox ban in the playbook for it. Docs only; nothing is built yet
- 2026-12-26: Reworked the design mockup's flow (`docs/design/ui-mockup.html`): "New check" opens a clean page with a prompt bar above the footer: choose Security, Functionality or Both, then type or paste a website link, GitHub repo or folder path and what the app is, pick a model (searchable list, one model or one per test, online or Ollama) and press Enter; then a research plan to approve, live progress with a time estimate, and a report you can download (.md works, .pdf and .docx are mocked). A collapsible sidebar holds History and Settings. Sample data only; the tool itself is unchanged
- 2026-12-26: Added a clickable, Christmas-themed, Material 3 design mockup of a future Windows app (snow, string lights, a tree of run ornaments, Santa's sleigh, reindeer, elves, bells and gifts to unwrap) (`docs/design/ui-mockup.html`, open it in a browser). It runs on sample data; the tool itself is unchanged
- 2026-12-26: A slow or stuck AI model can no longer cost you the whole run: the planners and the report agent each get a third of `--max-seconds`, then the built-in checks and the code-written report take over. A planner that gives no plan now says why on screen
- 2026-12-26: Added `eval/` golden evaluation suite (`RUBRIC.md`, `requests.yaml`, `juice_shop_expected.yaml`, `run_eval.py`), 13 reference cases (`tests/cases/*.yaml`), and Section 9 Done Criteria / Juice Shop integration tests (`crates/qa-server/tests/eval_done_criteria.rs`, issue #12).
- 2026-12-25: Added `crates/qa-agents` (compile-time and `--roles-dir` role-pack loader, two-stage Read-Before-Work gates, three Rig `=0.47.1` agent microservices, Axum HTTP routers and `AgentOrchestrator`, issue #10). Not yet wired into the CLI
- 2026-12-25: Added the Rust `qa` command and web API (`crates/qa-server`, issue #11): `qa run` with Ctrl+C handling, `qa serve`, `qa lint-doc`, `qa setup`, `qa doctor`, `qa version`. The TypeScript tool still works
- 2026-12-25: Added the Rust runner and its Playwright sidecar (`crates/qa-runner`, `services/playwright-runner/`, issue #9). Nothing changes for users yet
- 2026-12-25: Added the rule packs (`rules/`) and the Rust rule engine (`crates/qa-rules`, issue #7). Nothing changes for users yet
- 2026-12-25: Added the Rust guard (`crates/qa-guard`, issue #5). Nothing changes for users yet; the tool still uses the TypeScript guard
- 2026-12-25: The Windows ZIP no longer includes the `crates/` and `docs/` folders, which the tool never used
- 2026-12-25: Added `crates/qa-llm` (Rig `=0.47.1` model hub, per-agent routing, budget/fallback hooks, secret redaction and offline cassette replay, issue #8). Not yet wired into the CLI
- 2026-12-25: Added the Rust foundation (`crates/qa-core`, issue #3). Nothing changes for users yet
- 2026-12-25: First working version. `qa run --url <site>` crawls a site through the guard and writes report.html and run.json (no AI yet)

| Date | What changed for users | Spec |
| - | - | - |
