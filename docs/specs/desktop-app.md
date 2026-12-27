# Spec: the desktop app (`qa app`)
Date: 2026-12-26   Status: agreed (Showmik: "build it with the local windows application in .exe", issue #13)

## My rough points (written before the interview)
From Showmik on 2026-12-26:
1. Build the UI from the mockup (docs/design/ui-mockup.html) as a local Windows application, shipped as the `.exe` from issue #13
2. No Visual Studio on the dev PC, so every Rust check runs in GitHub CI

## What and why
`qa app` turns `qa.exe` into a window. It starts the web API on this PC only, opens the page in a plain app window (no address bar, no tabs), and quits when the window closes. No new runtime and no installer: it is the same `qa.exe` in the ZIP.

The window uses Microsoft Edge (already on Windows 11) in app mode with its own profile folder. If Edge is missing it tries Chrome, then the default browser. A packaged WebView window (Tauri) stays an option for later; it would add a second toolchain and a second signed file.

The page shows only what the tool can really do today: start a check on a website, watch it run, read the report, see past runs, see what is installed. It does not show the mockup's research step, plan approval, model picker, per-test choice or .md/.docx downloads, because the engine behind them does not exist yet. Those stay in the mockup.

## Acceptance criteria (numbered; tests are written from these)
### 1. The command
1.1 `qa app` listens on `127.0.0.1` on a free port, never `0.0.0.0`
1.2 It makes a new random token of 32 hex characters on every start, and never writes it to disk or the console. Only with `--no-window` may `QA_API_TOKEN` (16 characters or more) set the token instead, for tests and for people using their own browser
1.3 `GET /` returns the page with no token. Every `/v1/*` call still needs the token, so a page loaded without one can do nothing
1.4 The window opens `http://127.0.0.1:<port>/#<token>`. The token travels in the URL fragment, which the browser never sends to a server or logs
1.5 It opens Edge with `--app=<url> --user-data-dir=%LOCALAPPDATA%\qa\app-profile --disable-sync` (so Edge does not sign the Windows account into the profile); with no Edge it tries Chrome; with neither it opens the default browser
1.6 With Edge or Chrome, `qa app` exits when the window is closed. It also exits on Ctrl+C. Runs still going are cancelled first, like `qa run` does
1.7 `--no-window` only prints the address (without the token) and serves, for tests and for people who want their own browser
1.8 The page is served with a content security policy that allows only its own origin, inline styles and scripts, Google Fonts, and no framing

### 2. API additions (token needed)
2.1 `GET /v1/runs` lists runs newest first: `id`, `state`, `note`, `report_ready`, `url`, `started_at`. Folders in the output folder that are not runs are skipped
2.2 `GET /v1/app` returns the tool version, whether Chromium and gitleaks are installed, and the research browser's version or `null`
2.3 Neither call can show the token, a document's text, a key or an ownership code
2.4 A `RunService` that does not provide these (the test fake) answers `[]` and `{}`

### 3. The page
3.1 "New check" is the first page. It has one prompt bar: a website link or a `localhost` address, and a note on what the app is. Send is disabled until the link is valid
3.2 For a live (not localhost) site, the bar asks for the ownership code and Send stays disabled until it is filled
3.3 Send builds a test document from the form (app name, base URL, allowed host, mode read-only unless the user picks full) and posts it to `/v1/runs`
3.4 While the run goes, the page polls `/v1/runs/<id>` every 2 seconds and shows the real state and elapsed time. It shows no invented steps or percentages. Stop calls the cancel endpoint
3.5 When the state is `completed`, `incomplete`, `rejected` or `failed`, the page shows the note and the report. The report is fetched with the token and shown in a sandboxed frame with no scripts
3.6 The report can be saved as `.html` and printed to PDF from the window. No `.md` or `.docx` button appears
3.7 History lists `/v1/runs`, opens a report, and shows the four counts (runs, completed, incomplete, rejected) worked out from the list
3.8 Settings shows what `GET /v1/app` says (tool version, Chromium, gitleaks, research browser) and the command to fix each missing thing. It changes nothing
3.9 The look is the mockup's Christmas Material 3 theme, light and dark, and the page works at 400 px wide with no sideways scroll

## Edge cases
- The port is taken or the server can't start: print a clear error and exit 2
- Edge is already running: its own `--user-data-dir` makes a separate process, so closing our window ends it
- Offline: the page works; the fonts fall back (icons show as text) until the fonts are bundled
- The user opens `/` in a normal browser without the fragment: the page says "open this from qa app" and does nothing
- A run is still going when the window is closed: it is cancelled and a partial report is written

## Out of scope
- The research step, plan approval, model picker, Security-only or Functionality-only runs, and report download as `.md`, `.pdf` and `.docx` files. They need engine work first (the Proposed rows in docs/DECISIONS.md)
- Bundling the fonts, a Tauri window, auto-update, and a tray icon
- Saving settings (API keys are never saved by the tool)

## Open questions
- Answered: double-clicking is `qa-app.exe`, a launcher with no console window (docs/specs/windows-installer.md). `qa.exe` with no arguments still prints help
