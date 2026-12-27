# Progress
Updated at the end of every session.

## In progress
- Build steps 1 to 3 (guard, checks without AI, report) are on main and wait for Showmik to try them on a real app of theirs. Spec: docs/specs/mvp-steps-1-3.md (status draft)

## Done
- UI design mockup: docs/design/ui-mockup.html (Home composer with test choice, model search and offline preview, research then plan then approve, live progress with estimate, per-test reports with download, collapsible sidebar with history, 7-tab Settings; light and dark, Christmas Material 3 theme with scenery and sounds; sample data only), built from Showmik's windows-ui-blueprint.md, which is not in the repo. Next: Showmik reviews the new flow; building it needs the three new Proposed rows in DECISIONS.md OK'd and a spec
- Slow-model fix (branch `fix-planner-timeout`, spec criteria 2.10 and 2.11 in docs/specs/qa-server.md): found by running the tool with real small models on Colab. Planners and the report agent now have their own time limits
- Issue #12 (`eval/`, `tests/cases/`, `qa-server/tests/eval_done_criteria.rs`): golden evaluation suite (`RUBRIC.md`, `requests.yaml`, `juice_shop_expected.yaml`, `run_eval.py`), 13 `plan_v3` Section 5 reference YAML cases, full Section 9 Done Criteria integration tests (`rig_cassette` replay, payment `L3` escalation, CRLF+BOM `doc_hash`, custom `soul.md` flags, read-mode `POST` gate, Juice Shop criterion 10 scoring), and `InProcessAgentClient::shares_planner_model` telemetry fix. Spec: docs/specs/qa-eval.md
- Issue #11 (`qa-server`): merged in PR #28 (`qa` CLI, Ctrl+C cleanup, `qa serve`, `setup`, `doctor`, `lint-doc`). Spec: docs/specs/qa-server.md
- Issue #10 (`crates/qa-agents`): compile-time + `--roles-dir` role-pack verification (`TEAM_SOUL.md` + 11 files per agent), two-stage Read-Before-Work gates (`RoleAck`, `DocAck`, `ReportAck` + `verify_report`), 1-retry + safe degradation (`DOC COVERAGE INCOMPLETE` / `REPORT FALLBACK USED`), three Rig `=0.47.1` agent microservices (`functional`, `security`, `report`), Axum endpoints, and unified `AgentClient`/`AgentOrchestrator`. Spec: docs/specs/qa-agents.md
- Issue #9 (`qa-runner`): merged in PR #25 (Playwright stdio sidecar, test steps, saved login, crawler, fixed checks, OSV + gitleaks, fallback HTML report). Specs: docs/specs/qa-runner.md, docs/specs/qa-runner-local-checks.md, docs/specs/qa-runner-fallback-report.md
- Issue #7 (`qa-rules`): merged in PR #23 (rule packs in `rules/`, profiler, tiers L1-L3, verdict engine). Spec: docs/specs/qa-rules.md (four choices to confirm)
- Issue #5 (`qa-guard`): merged in PR #20. Spec: docs/specs/qa-guard.md
- Issue #8 (`crates/qa-llm`): Rig `=0.47.1` Model Hub supporting shared and per-agent routing, CLI overrides, isolated `--env-file` loading, `--no-ai` bypass, `BudgetHook`, `FallbackHook`, `FallbackModelHandler`, `Redactor` (wrapping `rig::redact::text` + `gsk_` + exact secrets), and `rig::cassette::effect_log` offline replay. Spec: docs/specs/qa-llm.md
- Issue #4 (Security & Report 11-file role packs under `crates/qa-agents/roles/security/` and `report/`): aligned 1:1 with `qa-core` schemas, `verify_report`, and `SecurityStep` constraints
- Issue #3 (Rust workspace and `qa-core`): merged to main in PR #17 and closed. Spec: docs/specs/qa-core.md (three choices still to confirm)
- Issue #2 (Shared role docs `TEAM_SOUL.md`, `README.md` & Functional 11-file role pack): merged to main in PR #14 and closed
- `main` is now the default branch on GitHub (it was mvp-steps-1-3)
- CI/CD fixes (merged in PR #19, spec docs/specs/ci-cd.md): Rust checks on Windows in CI, a real run from the read-only ZIP in CD, `crates/` and `docs/` left out of the ZIP, actions moved to Node 24. `main` now needs "CI Gate" to pass, with an admin bypass

## Next up
- Issue #13 (release packaging and attestation), branch `issue-13-release`, draft PR #33. Agreed order from 2026-12-27:
  0. FIXED 2026-12-27 (spec docs/specs/qa-agents.md section 5, test crates/qa-agents/tests/strict_schema.rs, CI green). The CI-built installer now gets past Groq's schema check, then Groq's free tier refuses the request as too large (7-8k tokens a minute; ours is ~22k, mostly the role pack). So a full AI run is still unproven: needs a paid Groq tier, Ollama, or a smaller role-pack prompt (a separate decision). FOUND 2026-12-27 (AI run with a real Groq key, installed app, local fixture site): every Groq model on the account (gpt-oss-120b, gpt-oss-20b, qwen3.8-27b) rejects the plan JSON schemas with HTTP 400: `additionalProperties:false` missing on `DocAck.map` (a free-form map), and `anyOf` in `SecurityStep.auth` has no discriminator. Both planners give no plan, so the run falls back to built-in checks only (report still written, outcome FailedTierThreshold). Needs a spec change in qa-agents/qa-llm (strict-compatible schemas, e.g. `map` as a list of pairs), then a rebuild. llama-3.3-70b-versatile is not on this key
  1. Run the two untested paths from the app window: an AI-agent run with the ownership code on a live site, and research through the guard's real proxy. Blocked: no AI key or Ollama on the dev PC, and no research step uses the browser yet; needs a provider choice from Showmik
  2. Review PR #33, mark it ready, merge into `mvp-steps-1-3`
  3. DONE 2026-12-28: tag `v0.1.0-rc1` (on branch `release-0.1.0-rc1`, draft PR, version bumped to 0.1.0-rc1 because the job needs tag = Cargo.toml version) ran the publish job: a draft release with the installer, both ZIPs and checksums.txt; the installer's SHA-256 matches. The installer's build attestation verifies (`gh attestation verify` exits 0). The draft was not opened or installed from; delete it and the tag when done
  4. Decide on code signing (the installer is unsigned, so SmartScreen warns)
  5. Spec, then build, the research step that uses the browser; settle the ~10 s first-launch GeoIP delay
1. Showmik runs it on one of their own apps and judges the report (plan_v3 step 3). If not useful, stop
2. Untested in the guard: HTTPS, WebRTC, downloads, listed outside services. Then step 2 of plan_v3 (doc loader and linter)

## Known broken
- Nothing known. 8 of 8 TypeScript tests pass (npm test); HTTPS and ownership success path are not tested
- Gap: the .claude/ folder (settings, skills, agents) that CLAUDE.md and the playbook mention isn't in the repo

## Open questions for me
- Issue #3 cites types and sections of plan_v3 that the copy in docs/design/ does not have. Is there a newer plan to commit?
- Rust does not build on the dev laptop: the Visual Studio C++ build tools are missing. CI now builds it on Windows; install the tools too, for faster local checks?
- OK the Proposed rows in docs/DECISIONS.md? One comes from issue #3 (model settings falling back to [model.default]), one from the MVP (no build step) and one from the CI work (Rust CI on Windows with unpinned stable)
- OSV in read-only runs: OSV's batch API only takes POST, and the guard refuses POST in read mode for every host, so dependency checks are always blocked in read-only runs. Exempt outside-service hosts such as api.osv.dev?
- The agreed decision is one Groq model, but issue #8 asks for several AI providers and `qa-core` already accepts them in qa.toml. Which one holds?
- Is this for sale? Spec v2 says to find one interested customer before going past build step 3
- Which connected tools should Claude use?
- Taste: one report or tool whose look and feel the report should copy
- Check the two signing claims (Azure excluding India, SignPath's probing-tools rule) before the signing decision

## Last session
2026-12-27 (Camofox hand test, branch issue-13-release): installed the research ZIP on the dev PC and tried it for real. The CI check only called /health, so it hid three faults: (1) camofox-browser bound every interface (`HOST` does nothing; it needs `CAMOFOX_BIND_HOST`); (2) the Windows Camoufox zip lacks `version.json` and `fontconfig/`, and camofox-browser's external-executable mode needs symlinks a normal user cannot make, so no page could open; (3) with a proxy it downloads a GeoIP database from GitHub directly and writes it beside the program, outside the guard. Also found Camoufox 159.0-beta.43 is not the version camofox-browser pins (152.0.4-beta.30; its source says newer builds break), and the 152 zip is 493 MB, not 1.33 GB. Fixed in research.rs (loopback bind, no addons, private profile folder with a junction, Node proxy variables), release/build-research.ps1 and camoufox.lock.json, and `qa research-check` now opens a page. By hand on the PC: a real page loaded through a proxy that refused unknown hosts, with no direct connections. CI passed (run 52006359121). Then installed the rebuilt 528 MB research ZIP on the PC through `qa setup --research-zip`: `qa doctor` OK, `qa research-check` opens a page, listens on 127.0.0.1 only, no outbound connections, no leftover processes; and the guard-like proxy scenario passed against the installed folder. Not tested: the guard's real proxy (the research step that uses it is not built). Also done: the Close button works with a real mouse click on the X (qa and qa-app exit).
2026-12-26 (Windows installer, branch issue-13-release): Showmik asked for a Windows-compatible application and chose installer + double-click. Spec docs/specs/windows-installer.md; added `qa-app.exe` (crates/qa-server/src/bin/qa-app.rs, GUI subsystem, runs `qa.exe app` with CREATE_NO_WINDOW, message box on failure), `release/qa.iss` (Inno Setup), the icon (`release/qa.svg`, `qa.ico`) and cd.yml steps that build the installer, install it silently, launch it, uninstall it. CI passed (run 51979767037: installer built, silent install, launcher served the page and refused /v1/app without a token, uninstall removed the folder and shortcut). Then installed the CI-built installer on the dev PC and tried it by hand: Start menu shortcut opens the Edge app window, closing it ends qa and qa-app, and a real no-AI check from the page passed (2 pages, 13 cases). That found a bug (an older Chromium folder made `qa setup` skip the download, so every run failed); fixed in setup.rs (criterion 2.8) and the reinstall over the old version downloaded chromium_headless_shell-1260. Also added --disable-sync after Edge showed a sync notice. Not tried: AI agents and a live-site ownership code from the window; the research browser. No linker or Inno Setup on this PC. Not done: code signing, PATH change, bundling the research ZIP.
2026-12-26 (issue #13, branch issue-13-release): built `qa app` (crates/qa-server/src/app.rs, ui/index.html), the research browser module (research.rs), `qa setup --research-zip`, doctor and version lines, `qa research-check`, the new cd.yml, release/*.ps1, deploy/, install.ps1/install.sh. No linker on the dev PC, so Rust is checked by CI only. Verified on GitHub's Windows runner (cd.yml run via workflow_dispatch, no release made): the ZIP runs from a read-only folder with only System32 on PATH, `qa app --no-window` serves the page and refuses the API without a token, the 1364 MB research ZIP unpacks, `qa doctor` shows it OK, camofox-browser answers its health check and no process is left. Not done or not verified: the publish step (needs a v* tag); camofox-browser's host binding and proxy behaviour (spec open questions); the page was also driven against the CI-built qa.exe on the dev PC (a real check on a local test site came back Passed, and a missing Chromium revision showed as a clear error in the report); the ownership-code path for a live site and the AI agents are untested in the window; fonts still come from Google Fonts; no research step uses the browser yet.
2026-12-26 (Camoufox release): Showmik asked to ship the Camoufox browser with the Windows release. Agreed: a separate `qa-research` ZIP in the same release (camofox-browser plus Camoufox 159.0-beta.43, 1.33 GB), telemetry off, playbook ban lifted for Camofox alone (see DECISIONS.md, plan_v3 section 10). Spec written (docs/specs/camoufox-release.md, draft, awaiting your OK). Nothing built: the release job, `qa setup` unpack step and a spec in docs/specs/ still need writing. Open: check Defender and SmartScreen on the unsigned Camoufox binaries; confirm camofox-browser runs under the pinned Node 26.
2026-12-26 (UI mockup, branch ui-mockup, draft PR #30): Showmik liked the look but found the flow hard to use, so "New check" became a clean prompt page with a prompt bar above the footer (Security, Functionality or Both first; one text box that reads the link, repo or path out of what you type; + menu; searchable model list, same or separate models; offline preview; stats moved to History), followed by research, an editable plan to approve, live progress with an estimate, per-test reports with download, and a collapsible sidebar with History and Settings. Checked with a Playwright script in Chromium (no script errors, full flow, both themes, narrow screen). Three new Proposed rows in DECISIONS.md.

## Earlier session
2026-12-26 (issue #12): built `eval/` golden evaluation suite (`RUBRIC.md`, `requests.yaml`, `juice_shop_expected.yaml`, stdlib-only `run_eval.py`), all 13 `tests/cases/*.yaml` reference cases, and `crates/qa-server/tests/eval_done_criteria.rs` (verifying Section 9 Done Criteria, shared/split `rig_cassette` replay, payment `L3` escalation, `CUSTOM ROLES` flags, read-mode `POST` gate, and OWASP Juice Shop parity scoring); fixed `InProcessAgentClient::shares_planner_model` forwarding in `qa-server`; also evaluated live Ollama `CyberCrew/notmythos-8b:latest` and conducted functional & security testing on `prithivi-007-AI/Mini-project`.

## Earlier session
2026-12-25 (issue #11): checked that Prithivi had finished #10 (merged in PR #27), then built `qa-server`: run files, the whole pipeline, the clap command line, Ctrl+C handling, and the run service behind the web API. Helper agents built `qa setup`, `qa doctor`, `qa lint-doc` and the Axum API in parallel. The end-to-end tests run real Chromium in CI, including Ctrl+C with a check that no browser process is left.

## Earlier session
2026-12-25 (issue #10): implemented `crates/qa-agents` with compile-time and `--roles-dir` BOM/CRLF-normalized SHA-256 verification, Read-Before-Work gates (`RoleAck` -> `DocAck`/`ReportAck`), `qa-core::verify::verify_report` enforcement, deterministic fallback HTML, three Rig `=0.47.1` microservices (`functional`, `security`, `report`), Axum routers, and `AgentClient`/`AgentOrchestrator` with shared/split `rig_cassette` offline replay tests.

## Earlier session
2026-12-25 (issue #9): Showmik chose JSON lines over stdio for the sidecar and a 3-PR split with parallel helpers. Built the sidecar and the Rust side (process, protocol, cases, crawler, fixed checks); end-to-end tests drive real Chromium in CI, which now installs Node and Chromium for the Rust job. Helpers built OSV + gitleaks (#26) and the fallback report (#24).

## Earlier session
2026-12-25 (issue #7): Showmik agreed the qa-core libraries row, so `qa-rules` reuses serde_yaml_ng. Merged #19 and #20 (Prithivi merged #20 at the same commit). Built the six rule packs, profiler, tiers and verdict engine; severities are set by tier, so `qa_core::verify::overall_status` decides warnings vs failures.

## Earlier session
2026-12-25 (issue #5): Showmik chose tokio + hyper and reqwest + rustls. Built `qa-guard` from the issue, spec v2 and the TypeScript guard, and tightened two things: other hosts are checked for private addresses on localhost runs too, and the proxy always sends the checked Host header. Built and tested in CI on Windows.

## Earlier session
2026-12-25 (issue #8): implemented `crates/qa-llm` on branch `issue-8-qa-llm` against `rig = "=0.47.1"` (`agent`, `cassette`, `reqwest`, `rustls`), drafted `docs/specs/qa-llm.md`, updated docs, and verified `cargo fmt`, `cargo clippy`, and `cargo test` offline.

## Earlier session
2026-12-25 (CI/CD): checked both pipelines (CD had never run; its first manual run passed), then fixed the gaps in PR #19 and turned on branch protection for main.

## Earlier session
2026-12-25 (issue #4): audited and aligned all 22 Security & Report role-pack files against `qa-core` (`types.rs`, `verify.rs`, `doc.rs`), verified all 35 role-pack files (LF/BOM/secrets/JSON), and ran `cargo fmt`, `cargo clippy`, and `cargo test --workspace` on Windows.

## Earlier session
2026-12-25 (after the merge): merged PR #17, made main the default branch, closed issue #3 and brought the playbook and docs up to date.

## Earlier session
2026-12-25 (issue #3): decided on Rust as the GitHub issues say. Built the workspace and `qa-core` from the issue and the role packs. Compiled and tested in a Google Colab notebook (Linux) because the laptop has no linker, so nothing has been run on Windows yet.

## Earlier session
2026-12-25 (build): wrote the spec, built the guard, crawler, checks and report, 8 tests. Showmik asked for a desktop app but chose CLI only. Prototype scope-guard-test.mjs was found in Downloads/website-qa-checker/prototypes and its approach reused. Review of the spec and the new DECISIONS row (Proposed) is needed.

## Earlier session
2026-12-25: Wrote plan v3 (rules, agents, soul.md and skill.md, test doc guide, sample cases, design). Added the Windows packaging review as v3.1. Adopted the project-starter playbook and recorded all context and decisions. Plan v3 approved; all decisions marked Agreed.
