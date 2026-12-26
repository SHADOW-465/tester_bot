# Spec: Windows installer and double-click launcher
Date: 2026-12-26   Status: agreed (Showmik chose "Installer + double-click" on 2026-12-26; issue #13)

## My rough points (written before the interview)
From Showmik on 2026-12-26: "make this as the windows compatible application, make the changes accordingly". Showmik picked: an installer with Start menu and desktop shortcuts, an icon and an uninstaller; double-click opens the app with no console window; the same Edge/Chrome app window as now.

## What and why
Today the release is a ZIP with a console program. A person who double-clicks `qa.exe` sees a console and help text. This adds the pieces of a normal Windows app:
- `qa-app.exe`: a tiny launcher with no console window. It runs `qa.exe app` (beside it) hidden, and shows a message box if that fails, so an error is never lost.
- `qa-setup-vX.Y.Z-win-x64.exe`: an Inno Setup installer. Per-user (no admin), Start menu shortcut, optional desktop shortcut, icon, uninstaller, and it runs `qa setup` to fetch the checking browser.

Nothing about the checks, the guard or the page changes. The research ZIP stays a separate download (about 0.5 GB); `qa setup --research-zip` still installs it.

## Acceptance criteria (numbered; tests are written from these)
### 1. The launcher (`qa-app.exe`)
1.1 It is built with the Windows GUI subsystem, so double-clicking it opens no console window
1.2 It starts `qa.exe app` from its own folder, with no console window, passing on any arguments it was given. Closing the app window ends both
1.3 If `qa.exe app` exits with an error, or `qa.exe` is missing, it shows a message box with the reason (the last line of `qa.exe`'s error output) and exits 2. `QA_APP_NO_DIALOG=1` shows no box (for tests)
1.4 It never reads, prints or logs the token (it does not see it)

### 2. The installer
2.1 `qa-setup-vX.Y.Z-win-x64.exe` installs the whole main ZIP package (everything in 1.1 of docs/specs/release-pipeline.md) plus `qa-app.exe` and `qa.ico`, to `%LOCALAPPDATA%\Programs\Website QA` by default. It needs no admin rights and never asks for them
2.2 A Start menu shortcut "Website QA" runs `qa-app.exe` with the app icon. A desktop shortcut is offered, ticked by default
2.3 After copying, it runs `qa.exe setup` hidden (browser and gitleaks download). If that fails the install still finishes, and Settings in the app shows what is missing
2.4 A silent install (`/VERYSILENT /SUPPRESSMSGBOXES /DIR=...`) works and starts no window
2.5 The uninstaller is in Settings > Apps, removes the program folder and both shortcuts, and leaves the user's run history and downloaded browsers in `%LOCALAPPDATA%\qa` (it says so on its last page)
2.6 Installing over an older version replaces the program files and keeps the same install folder and shortcuts
2.7 It does not change `PATH` (use `install.ps1` or the ZIP for command-line use)
2.8 `qa setup` counts Chromium as installed only if the exact revision the bundled Playwright runs is there (`chromium_headless_shell-<revision>`, from `browsers.json` beside its CLI). A Chromium left by another Playwright version does not count, so setup downloads the right one; `qa doctor` fails with "run `qa setup`", and Settings shows Chromium as missing. Found when the installed app could not start the browser on a PC that already had other Chromium folders

### 3. Release and checks
3.1 `cd.yml` builds the installer from the staged package with `release/qa.iss`, and attaches it to the draft release next to the two ZIPs. It is listed in `checksums.txt` and attested
3.2 CI smoke test, on a Windows runner, every run: install silently to a temp folder; the files in 2.1 exist; the Start menu shortcut exists; `qa-app.exe` is a GUI-subsystem program (PE header); `qa-app.exe --no-window --port <p>` with `QA_API_TOKEN` serves the page (200) and refuses `/v1/app` without a token (401); then stop it and uninstall silently; the program folder and the shortcut are gone
3.3 `qa-app.exe` has a test (`cargo test`) for 1.3: with no `qa.exe` beside it, it exits 2

## Edge cases
- Windows SmartScreen warns about an unsigned installer: signing is out of scope; the README says so
- The user has neither Edge nor Chrome: `qa app` opens the default browser (docs/specs/desktop-app.md 1.5). The launcher then waits until `qa.exe` stops (Ctrl+C is not possible with no console, so the Task Manager or the uninstaller ends it). Edge ships with Windows 10/11, so this is rare
- A second double-click starts a second app window with its own port and token
- Offline during install: `qa setup` fails, the install finishes (2.3)
- The old ZIP install (`install.ps1`) and this installer can both exist; they use different folders

## Out of scope
- Code signing, auto-update, `PATH` changes, a WebView2/Tauri window, winget and MSI
- Bundling the research ZIP in the installer (it would make the installer over 0.5 GB)
- Showing a progress bar for the `qa setup` download (the installer shows a status line only)

## Open questions
- None
