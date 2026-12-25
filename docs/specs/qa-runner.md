# Spec: qa-runner, part 1: sidecar, steps, crawler and fixed checks (issue #9)
Date: 2026-12-25   Status: draft

Issue #9 is specified in three parts and delivered as one PR, #25 (docs/DECISIONS.md):
- **This spec**: the Playwright sidecar, the protocol, test steps, saved login, crawler, fixed checks
- docs/specs/qa-runner-local-checks.md: OSV and gitleaks
- docs/specs/qa-runner-fallback-report.md: the fallback HTML report

## My rough points (written before the interview)
Taken from issue #9, plan_v3 sections 3, 6 to 8, the role packs' `tools.md` files, and the TypeScript MVP in `src/` (browser.ts, checks.ts), which this replaces. Showmik chose JSON lines over stdio for the sidecar.

## What and why
Code runs every step and every fixed check, so verdicts never come from an AI. The browser is Playwright on Node, because Playwright can't be driven well from Rust, so a small Node sidecar does the browser work. Rust keeps every decision: the guard answers each browser request, and `qa-rules` judges the results.

## The protocol (JSON lines over stdio)
Rust starts `node services/playwright-runner/main.ts`. Each message is one JSON object on one line.
- Rust to sidecar, a command: `{"id": 1, "cmd": "visit", ...}`. The sidecar answers `{"id": 1, "ok": true, "result": {...}}` or `{"id": 1, "ok": false, "error": "..."}`
- Sidecar to Rust, a guard question for every browser request: `{"check": 7, "method": "GET", "url": "..."}`. Rust answers `{"check": 7, "allow": true}`. With no answer within 10 seconds, the sidecar blocks the request (it fails closed)
- Commands: `open` (proxy address, optional browser path), `visit` (one page: status, headers, links, forms, cookies, script hosts, console errors, failed requests, JSON responses, mixed content), `run_functional` and `run_security` (one case: its steps, and the first step that failed), `save_state`, `axe` (accessibility violations), `close`
- Anything the sidecar writes to stderr is diagnostic. It never carries cookie or password values

## Acceptance criteria
### 1. Sidecar (`services/playwright-runner/main.ts`)
1.1 It runs on Node 24 or newer with no build step, using `playwright-core` and `@axe-core/playwright`
1.2 Chromium runs headless and sends everything through the guard's proxy. Every request also goes through the filter layer (the `check` message above), and a refused request is aborted. Service workers and downloads are off, and WebRTC can't skip the proxy
1.3 If stdin closes, it closes the browser and exits
1.4 Locators follow the role packs: `label=`, `role=<role>[name='...']`, `testid=`, `text=` and `css=`. Anything else fails the step
1.5 `${NAME}` placeholders are filled from environment variables by Rust before a case is sent. Values never appear in results, logs or `run.json`

### 2. Running cases (`qa-runner`)
2.1 Functional (`FT-*`) cases run first. Then the logged-in state is saved, and security (`ST-*`) cases and fixed checks reuse it. That state stays in memory and is never written to disk
2.2 A case passes only if every step runs and every assert holds. The result names the first failing step and why
2.3 Security steps: `goto` and `request` (`auth: session`, `none` or `replay_captured_cookie`), `check_header`, `check_cookie` (`*session*` matches session-like names), `probe_reflect` (passes only if the marker shows as text and no `<b>` element is created), `assert_status`, `assert_text_absent`
2.4 A step the guard refuses makes its case `blocked`, not failed. The run carries on
2.5 Each result becomes a `qa_rules::Finding`, so `qa_rules::decide` makes the verdict

### 3. Crawler
3.1 Breadth-first from the start URL, on the target's origin only, within a page limit and a time limit. Links that look like logout, delete or unsubscribe are not followed
3.2 It reports a `qa_rules::Observed`: signals (forms, login form, post or comment form, session cookie, cart or checkout, JSON responses, `/admin` routes, role words, file upload, personal data fields, third-party scripts) and every host the pages asked for
3.3 It returns the crawl map: each page's URL, status and the page that linked to it

### 4. Fixed checks
4.1 `HDR-01..06` on the start page's response (`HDR-02` only on HTTPS), `CK-01` on session-like cookies, `EXP-01` on a fixed list of paths (status 200 with matching content, never storing the body), `TLS-01` (HTTPS targets only), `MIX-01`, `LNK-01`, `CON-01` and `A11Y-01` (axe)
4.2 Each produces a passed or failed `Finding`, with case ID `CHK-<rule>`

### 5. Stopping
5.1 `close` asks the sidecar to quit. After 5 seconds Rust kills it, and on Windows it also runs `taskkill /T /F` on its process tree. No Chromium process is left running
5.2 Dropping the runner does the same

### 6. Checks
6.1 `cargo test -p qa-runner` runs integration tests against a local fixture site with real Chromium: login and saved state (2.1), a refused outside host with zero hits on it (1.2), and fixed checks on known flaws (4.1). CI installs Node and Chromium for the Rust job
6.2 `cargo fmt`, `cargo clippy -D warnings` and `npm run typecheck` (which covers the sidecar) pass

## Notes
- On Linux and macOS, killing the process tree is left to Playwright and the sidecar's own exit; Windows, the shipped platform, uses `taskkill /T /F`
- `state_cookies` was added so `CK-01` also sees the logged-in cookies (names and flags only)

## Out of scope
- Writing `run.json` and the CLI (#11), and the AI agents (#10)
- `qa setup` downloading Chromium (#13). Tests use the Chromium that Playwright installs
