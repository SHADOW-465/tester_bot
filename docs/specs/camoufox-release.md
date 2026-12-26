# Spec: Camoufox research browser in the Windows release
Date: 2026-12-26   Status: agreed (Showmik, 2026-12-26); built except the research step itself

## My rough points (written before the interview)
From Showmik on 2026-12-26:
1. The Camoufox browser (github.com/jo-inc/camofox-browser) is the browser the tool uses to search the web for the best way to test
2. Provide it along with the Windows release
3. Agreed in docs/DECISIONS.md: a second release asset, `qa-research-vX.Y.Z-win-x64.zip`; the main ZIP stays small; Chromium still downloads on `qa setup`; crash telemetry off; the playbook ban is lifted for Camofox alone
4. Part of issue #13 (Windows ZIP release pipeline)

## What and why
The tool plans better tests when it can look up how to test an app of a given type and tech stack. Showmik wants that done by Camoufox, and wants it to arrive with the release so a user doesn't have to find and download it.

Two things are being shipped, and they are not the same:
- **camofox-browser**: a small Node server (MIT) that opens pages in Camoufox and answers over local HTTP. It is a script, not a program, so it runs on the `node.exe` that is already in the main ZIP (it needs Node 22 or newer).
- **Camoufox**: a patched Firefox (MPL-2.0). The Windows x64 build, 159.0-beta.43, is a 1.33 GB zip. This is why it is a separate release asset and not inside the main ZIP.

The tool only starts it when a run asks for research, and only while the computer is online.

## Acceptance criteria (numbered; tests are written from these)
### 1. The research ZIP
1.1 The release workflow builds `qa-research-vX.Y.Z-win-x64.zip` next to `qa-vX.Y.Z-win-x64.zip`, and both are attached to the same release
1.2 The research ZIP holds `camofox/` (camofox-browser's `server.js`, `lib/` and its production `node_modules`, installed with `npm ci --omit=dev --ignore-scripts` so nothing is downloaded at install time), `camoufox/` (the unpacked Camoufox Windows x64 build), `research.json` and `LICENSES/` (camofox-browser's MIT and Camoufox's MPL-2.0 text). It holds no `node.exe`
1.3 `release/camoufox.lock` pins the Camoufox version, its download URL and its SHA-256, and pins the camofox-browser version by git tag and commit. The build fails if the downloaded Camoufox zip does not match the pinned SHA-256
1.4 `research.json` lists the camofox-browser version, the Camoufox version and the SHA-256 of every file in the ZIP, and its own hash goes into `checksums.txt`
1.5 The research ZIP is under 2 GiB (GitHub's limit for one release file); the build fails if it is not
1.6 `checksums.txt` lists both ZIPs, and `actions/attest-build-provenance` covers both. `gh attestation verify` passes on each
1.7 `THIRD_PARTY_NOTICES` names camofox-browser (MIT) and Camoufox (MPL-2.0), with a link to Camoufox's source for the MPL-2.0 requirement

### 2. Installing it (`qa setup`)
2.1 `qa setup` looks for `qa-research-*-win-x64.zip` in the folder that holds the install folder, in the current folder, or at `--research-zip <path>`. It checks the ZIP's SHA-256 against `checksums.txt` when that file is beside it
2.2 It unpacks into `%LOCALAPPDATA%\qa\camoufox\<version>\`, checks every file against `research.json`, and moves the folder into place only after every file matches. A failure leaves no half-unpacked folder
2.3 Unpacking uses no network
2.4 A path inside the ZIP that would land outside the target folder (`..`, an absolute path or a drive letter) stops setup with an error, and nothing is installed
2.5 If the disk fills up while unpacking, setup stops, removes the temporary folder, and says the disk is full. (A free-space check before unpacking needs a Windows call or a new crate; `research.json` records the unpacked size so it can be added later)
2.6 If the ZIP is not found, setup prints a WARN line that research is off and tells the user where to get the file. The rest of setup still succeeds, and the exit code is 0
2.7 Running `qa setup` again with the same version already installed and intact does nothing, and says so. A different version is installed beside the old one, and the old one is removed only after the new one is in place

### 3. Running it
3.1 The tool starts camofox-browser with the main ZIP's `node.exe`, only when a run needs research and the guard says the network is reachable. It does not start it for `--no-ai`, for offline runs, or when research is switched off in Settings
3.2 It listens on `127.0.0.1` with a port the tool picks (never `0.0.0.0`, so Windows shows no firewall prompt), and the tool waits for its health check before sending anything
3.3 Its environment has `CAMOFOX_CRASH_REPORT_ENABLED=false`, no `CAMOFOX_API_KEY` (cookie import stays off), and the profile, traces and cookies folders under `%LOCALAPPDATA%\qa\camoufox-data\`, never beside the program
3.4 All of Camoufox's web traffic goes through the guard's proxy (camofox-browser's proxy settings point at it). A request the guard blocks is blocked for Camoufox too, and the run's log shows it
3.5 The research session is closed and the server stopped when the research step ends, when the run ends, and on Ctrl+C, with `taskkill /T /F` on its process as the fallback. No `node.exe`, `camoufox.exe` or `firefox.exe` from the research folder is left running
3.6 If Camoufox fails to start, hangs, or returns nothing within the research time limit, the run goes on with the agent documents and the AI's own knowledge, the report says "web research: unavailable" and why, and the exit state is not changed by it

### 4. Checks
4.1 `qa doctor` shows one line for the research browser: OK (version and folder), WARN (not installed, research is off) or FAIL (installed but a file does not match `research.json`)
4.2 `qa version` prints the camofox-browser and Camoufox versions when they are installed

### 5. Release test (CI)
5.1 The CD job unpacks the research ZIP into a read-only folder on `windows-latest`, runs the install from 2.2, and starts the server under the rules in 3.2 and 3.3
5.2 The test opens a page from the local fixture through the guard, and gets back text that includes a known string from it. It makes no request to the internet
5.3 After the test no process from the research folder is still running (3.5)
5.4 The test checks that the install folder really is read-only before it trusts the result (as in `docs/specs/ci-cd.md` 3.4)

## Edge cases
- Windows Defender or SmartScreen flags Camoufox (a patched, unsigned browser). The README tells users what to expect; the release page shows the SHA-256 and the attestation. We never sign Camoufox with our own certificate
- A very long path inside the Camoufox folder runs into the 260-character limit: the install path is kept short (`...\qa\camoufox\<version>\`)
- The user has Firefox or another Camoufox installed: ours is used only by absolute path and never changes their files or registry
- A Camoufox version we have not pinned is on disk: it is ignored
- The computer goes offline in the middle of research: 3.6 applies
- The user deletes the folder by hand: `qa doctor` reports WARN, `qa setup` installs it again

## Out of scope
- What the research searches for and what it may send out. Only the app type and tech stack, no URL, code or secrets, as the Proposed row in docs/DECISIONS.md says. That row is not agreed yet, so nothing here builds it
- The research step itself (planner changes, search result handling, the plan and approval screen)
- Running tests in Camoufox. Tests stay on Playwright Chromium
- macOS and Linux builds, and the 32-bit Windows build
- Signing Camoufox or camofox-browser
- Automatic updates. A new Camoufox arrives with a new release

## Open questions
- Does camofox-browser bind to `127.0.0.1` only, with a way to choose the port? If it binds to every interface, we need a small patch or a wrapper before 3.2 can hold. Check its `server.js` first
- Does camofox-browser's `PROXY_HOST` and `PROXY_PORT` cover every request, including DNS and the browser's own updates and telemetry? Camoufox needs a check with the guard's proxy log
- The Camoufox zip is 1.33 GB, but camofox-browser's README says about 300 MB. Which is right for the unpacked size, and what does `research.json` hold for the free-space check in 2.5?
- Which source do we pin: the `daijro/camoufox` release or jo-inc's mirror release (`camoufox-backup-454829964`)? The mirror survives if upstream removes a file, but is a second thing to trust
- Is research ever allowed to start on a machine whose guard rules block the search sites' hosts? (belongs to the research spec)
