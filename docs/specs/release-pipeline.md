# Spec: Windows release and deployment (issue #13)
Date: 2026-12-26   Status: agreed (Showmik approved the plan on 2026-12-26)

## My rough points (written before the interview)
1. Issue #13: microservice deployment files, installers and the Windows ZIP release
2. Showmik approved: one `qa-server` service (not five), the ZIP without `docs/`, the research ZIP from docs/specs/camoufox-release.md
3. Rust is checked by GitHub CI only (no linker on the dev PC)

## What and why
Today `cd.yml` ships the old TypeScript tool. The product is now the Rust `qa.exe` with a Playwright sidecar, so the release has to ship that, prove it runs from a read-only folder, and carry the research browser. Linux users get a container and a systemd unit.

The issue asks for five services (server, three agents, runner). The agents are libraries inside `qa`, and the sidecar is started by `qa` over stdin and stdout, so only one service exists. `deploy/` runs that one, with a separate model variable per agent. Splitting the agents out is a later change (`qa serve --mode microservices` already exists on the client side).

## Acceptance criteria
### 1. Windows ZIP (`qa-vX.Y.Z-win-x64.zip`)
1.1 The ZIP holds `qa.exe` and `qa-app.exe` (built with `cargo build --release --locked -p qa-server`), `qa.ico`, `node.exe` (unchanged, official), `qa.cmd`, `app/` (the sidecar `services/playwright-runner/` with production `node_modules`), `roles/`, `rules/`, `templates/`, `LICENSE`, `THIRD_PARTY_NOTICES` and no `crates/` or `docs/`
1.2 `checksums.txt` lists the ZIP, the research ZIP and the installer (docs/specs/windows-installer.md), and all three are attested with `actions/attest-build-provenance`
1.3 With only `System32` on `PATH` and the unpacked folder read-only, `qa.exe version` and `qa.exe lint-doc` work, and `qa.exe run --no-ai --url <fixture>` finishes `completed` and writes `run.json` and `report.html` under `--out`
1.4 `qa.exe app --no-window` starts, answers `GET /` with 200 and `GET /v1/app` with 401 (and 200 with the token), and is stopped by the test
1.5 After the run in 1.3 no `chrome` or `chrome-headless-shell` process is left running
1.6 The research ZIP is built and tested as in docs/specs/camoufox-release.md

### 2. Deployment files (`deploy/`)
2.1 `deploy/Dockerfile` builds `qa` and an image with Node, the sidecar, Chromium and `qa serve` as its command, running as a non-root user
2.2 `deploy/docker-compose.yml` runs one service, `qa-server`, on `127.0.0.1:8080`, with `QA_API_TOKEN` and `GROQ_API_KEY` read from an env file, never written into the file, and the three agents' models set in a mounted `qa.toml`
2.3 `deploy/qa-server.service` is a systemd unit with `NoNewPrivileges`, `ProtectSystem=strict`, `PrivateTmp`, a state folder for runs, and its environment read from `/etc/qa/qa.env`
2.4 `deploy/qa.env.example` lists the variable names with no values. Per-agent models are in `qa.toml` (`[model.functional]`, `[model.security]`, `[model.report]`), because the tool has no per-agent environment variables

### 3. Installers
3.1 `install.ps1` unpacks the ZIP to `%LOCALAPPDATA%\Programs\qa`, adds it to the user's `PATH`, checks the ZIP's SHA-256 against `checksums.txt` first, and runs `qa setup`. It needs no admin rights
3.2 `install.sh` installs the Linux service files and the `qa` binary from a release folder and enables the unit; it never starts it without `/etc/qa/qa.env`
3.3 Both scripts print what they will do and stop on the first error

## Edge cases
- The tag version differs from `Cargo.toml`: the release job fails
- The research ZIP is over 2 GiB: the job fails (docs/specs/camoufox-release.md 1.5)
- Smart App Control blocks `qa.exe`: unsigned for now; the README says so (plan_v3 section 10)

## Out of scope
- Five separate services, signing, winget and Scoop manifests, macOS builds
- Running the release job (it needs a `v*` tag; nobody has asked for a release yet)

## Open questions
- Does `chrome-headless-shell` download work on the Linux image without extra libraries? CI builds the image, but only Windows runs the smoke test
