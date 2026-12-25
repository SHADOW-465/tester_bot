# Spec: qa-runner, part 2: local checks, OSV and gitleaks (issue #9)
Date: 2026-12-25   Status: draft

Part of issue #9 (see docs/specs/qa-runner.md for the split). Taken from issue #9 and plan_v3 section 8 ("Local checks").

## What and why
When the owner gives a project folder, the tool checks two things there, without running any of the owner's code: dependencies with known vulnerabilities, and secrets committed to the folder. Source code never leaves the machine. Only package names and versions go to OSV, and only file names and line numbers go into results.

## Acceptance criteria
### 1. Dependencies (`local.rs`)
1.1 `package-lock.json` versions 1, 2 and 3 are read into unique `(name, version)` pairs. The root package and linked workspace packages are skipped. Other lockfiles are reported as skipped
1.2 The pairs go to OSV's batch API (`POST /v1/querybatch`, ecosystem `npm`), in batches of at most 1,000. Each advisory found is fetched once (`GET /v1/vulns/{id}`), to get its severity and summary
1.3 Every OSV request goes through the guard's proxy, never straight out. The base URL can be changed, so tests can point it at a local fake OSV server through a real `qa_guard::Proxy`
1.4 A package with a critical or high advisory fails `DEP-01`. One with only moderate, low or unrated advisories fails `DEP-02`. An unrated advisory is `needs_review`
1.5 If OSV can't be reached, the result is `blocked` with a reason, never a pass

### 2. Secrets (`local.rs`)
2.1 gitleaks runs as `gitleaks dir <folder> --report-format json --report-path <temp file> --redact --no-banner`
2.2 The binary is `%LOCALAPPDATA%\qa\gitleaks.exe`, or a given path. It runs only if its SHA-256 matches the pinned value; otherwise the check is `blocked` with a reason. A missing binary means `skipped`, with "run `qa setup`"
2.3 Each leak fails `SEC-01`. Results keep only the file, the line and the gitleaks rule ID, never the matched text
2.4 The temp report is deleted afterwards

### 3. Results
3.1 Everything comes back as `qa_rules::Finding` values: case IDs `DEP-01-001`, `DEP-02-001`, `SEC-01-001` and so on, plus one passed finding per rule when nothing was found
3.2 `rules/base.yaml` gains `DEP-01` (security, high), `DEP-02` (security, low) and `SEC-01` (security, critical), all `modes: [full, read]`. The `qa-rules` tests that count base rules are updated to match

### 4. Checks
4.1 `cargo test -p qa-runner` covers 1.1 to 1.5, 2.2 and 2.3 (with a recorded gitleaks report), and 3.1. Nothing in the tests reaches the internet
4.2 `cargo fmt` and `cargo clippy -D warnings` pass

## Choices to confirm
- The three new rule IDs and severities (3.2): the plan names these checks but gives them no rule IDs
