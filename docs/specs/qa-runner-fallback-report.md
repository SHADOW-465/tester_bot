# Spec: qa-runner, part 3: the fallback HTML report (issue #9)
Date: 2026-12-25   Status: draft

Part of issue #9 (see docs/specs/qa-runner.md for the split). Taken from issue #9, the report role pack (`crates/qa-agents/roles/report/spec.md` section 2.7) and `qa_core::verify`.

## What and why
When there's no AI (`--no-ai`), or the report agent fails `verify_report` twice, the owner still gets a clear `report.html`. Code writes it from the run's data alone, so every word is accurate. It must meet the same static-HTML rules as an AI-written report.

## Acceptance criteria
### 1. Content (`report.rs`)
1.1 `fallback_report(run: &RunRecord, reqs: &[Requirement]) -> String` returns one HTML file, starting with `<!doctype html>`
1.2 It always shows a `REPORT FALLBACK USED` banner, plus every banner from `qa_core::verify::active_banners`
1.3 Sections, in this order: header and banners; summary (the outcome from `overall_status`, counts by status and by severity); profile (app types, factors, score, tier); requirement coverage (each requirement, with the verdicts whose `rule_id` is its ID); findings to fix (`fail`, most severe first); findings that need a human look (`needs_review`); known issues (`known`); hosts the guard blocked (counted per host, layer and reason); the disclaimer, word for word; run metadata (run ID, doc hash)
1.4 Every failed finding shows its case ID, rule ID, severity, evidence, and whether it fails the run at this tier or is only a warning (`qa_rules::impact`)

### 2. Safety
2.1 Every value from the run is HTML-escaped
2.2 It passes `qa-core`'s static-HTML check: no scripts, event handlers, forms, frames or meta refresh, and no outside URLs in CSS or attributes. All CSS is inline. Make that check public as `qa_core::verify::static_html_problems(html) -> Vec<String>` and reuse it, rather than copying it
2.3 It never contains a secret: tests pass a run whose evidence includes `has_known_secret`-style text and check it is masked or left out

### 3. Look
3.1 Plain and readable: system fonts, one column, a clear outcome line at the top, color only to support text (never the only signal), and it works in light and dark mode
3.2 It prints well (no fixed heights or hidden overflow)

### 4. Checks
4.1 `cargo test -p qa-runner` covers 1.1 to 1.4 and 2.1 to 2.3: banners for each state, ordering by severity, escaping of `<script>` in evidence and host names, and the disclaimer
4.2 `cargo fmt` and `cargo clippy -D warnings` pass
