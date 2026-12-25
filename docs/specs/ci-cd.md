# Spec: CI and CD checks
Date: 2026-12-25   Status: built (draft PR)

## My rough points (written before the interview)
From the CI/CD check on 2026-12-25, which Showmik asked to have fixed in one PR, with an admin bypass:
1. CI never checks the Rust code
2. `main` lets a PR merge with failing checks
3. The ZIP test only runs `qa version`
4. The ZIP ships `crates/` and `docs/`, which users don't need
5. The workflows use old actions that GitHub warns about (Node 20)

## What and why
CI has to catch broken Rust code and a ZIP that can't do a real run, and a red check has to block a merge. Until now none of these was true.

## Acceptance criteria
### 1. Rust in CI
1.1 CI has a "Rust (Windows)" job on `windows-latest` that runs `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo test --workspace --locked`
1.2 "CI Gate" fails when the Rust job fails

### 2. Merge gate
2.1 `main` requires the "CI Gate" check before a PR can merge
2.2 Admins can still push to `main` directly (the bypass Showmik asked for). Everyone else goes through a PR

### 3. Windows ZIP (CD)
3.1 The ZIP holds `node.exe`, `qa.cmd`, `app/` and the notice files, and no `crates/` or `docs/` folder
3.2 With only `System32` on `PATH`, and the unpacked ZIP folder made read-only, `qa.cmd run --url <fixture>` finishes with state `completed`, at least one page and at least one blocked request, and writes `run.json` and `report.html`
3.3 No `chrome` process is left running after that run
3.4 The smoke test checks that the folder is really read-only before it trusts 3.2

### 4. Actions
4.1 Every action runs on Node 24: checkout v7, setup-node v7, cache v6, upload-artifact v7, download-artifact v8, attest-build-provenance v4, Swatinem/rust-cache v2
4.2 The release job has the `artifact-metadata: write` permission that attest v4 asks for

## Out of scope
- Running the release job itself. It needs a `v*` tag, and no release has been asked for
- The Ctrl+C check from plan_v3 section 9 (no Chromium left after Ctrl+C). 3.3 covers a normal exit only
- Pinning the Rust toolchain. CI uses current stable, so a new Clippy lint can turn CI red without any code change
