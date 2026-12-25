//! The `report.html` that code writes when there is no AI, or the report agent fails
//! `verify_report` twice.
//!
//! Every word comes from the run, so it is accurate. It meets the same static-HTML rules as a
//! report an agent writes (`qa_core::verify::static_html_problems`).

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt::{self, Write};

use qa_core::doc::Requirement;
use qa_core::secrets::has_known_secret;
use qa_core::types::{Banner, OverallStatus, RunRecord, Severity, Verdict, VerdictStatus};
use qa_core::verify::{DISCLAIMER, active_banners, overall_status};
use qa_rules::{Impact, impact};

/// The banner every fallback report shows.
pub const FALLBACK_BANNER: &str = "REPORT FALLBACK USED";

/// Plain, one column, light and dark, and nothing loaded from outside.
const STYLE: &str = concat!(
    ":root{color-scheme:light dark;--fg:#1f2328;--muted:#59636e;--bg:#fff;--line:#d1d9e0;",
    "--pass:#1a7f37;--fail:#cf222e;--warn:#9a6700}",
    "@media (prefers-color-scheme:dark){:root{--fg:#e6edf3;--muted:#9198a1;--bg:#0d1117;",
    "--line:#3d444d;--pass:#3fb950;--fail:#f85149;--warn:#d29922}}",
    "body{margin:0;background:var(--bg);color:var(--fg);",
    "font:16px/1.55 system-ui,-apple-system,\"Segoe UI\",Roboto,sans-serif}",
    "main{max-width:72ch;margin:0 auto;padding:2rem 1rem}",
    "h1{font-size:1.6rem;margin:0}",
    "h2{font-size:1.2rem;margin:2.2rem 0 .6rem;padding-bottom:.3rem;",
    "border-bottom:1px solid var(--line)}",
    "h3{font-size:1rem;margin:0 0 .4rem}",
    ".muted,dt{color:var(--muted)}",
    ".outcome{font-size:1.15rem;margin:1rem 0;padding:.5rem .8rem;",
    "border-left:.35rem solid var(--muted)}",
    ".outcome.pass{border-color:var(--pass)}.outcome.fail{border-color:var(--fail)}",
    ".outcome.warn{border-color:var(--warn)}",
    ".banners{list-style:none;padding:0;margin:1rem 0}",
    ".banners li{margin:.4rem 0;padding:.4rem .7rem;border:1px solid var(--warn);",
    "border-radius:4px}",
    "table{border-collapse:collapse;width:100%;margin:.5rem 0}",
    "th,td{text-align:left;vertical-align:top;padding:.3rem .5rem;",
    "border-bottom:1px solid var(--line)}",
    "dl{display:grid;grid-template-columns:max-content 1fr;gap:.2rem 1rem;margin:.5rem 0}",
    "dd{margin:0}",
    ".finding{margin:.8rem 0;padding:.8rem 1rem;border:1px solid var(--line);",
    "border-radius:6px;break-inside:avoid}",
    "code,.evidence{font-family:ui-monospace,Consolas,monospace;overflow-wrap:anywhere}",
    ".evidence{white-space:pre-wrap;font-size:.9rem;margin:.5rem 0 0}",
    "@media print{:root{--fg:#000;--muted:#444;--bg:#fff;--line:#999}",
    "main{max-width:none;padding:0}h2,h3{break-after:avoid}}",
);

/// Writes `report.html` from `run` alone. `reqs` are the test document's requirements, for the
/// coverage table.
///
/// Every value is HTML-escaped, and text that looks like a secret is masked.
#[must_use]
pub fn fallback_report(run: &RunRecord, reqs: &[Requirement]) -> String {
    let mut html = String::new();
    // Writing to a `String` cannot fail.
    let _ = render(&mut html, run, reqs);
    html
}

fn render(out: &mut String, run: &RunRecord, reqs: &[Requirement]) -> fmt::Result {
    writeln!(out, "<!doctype html>\n<html lang=\"en\">\n<head>")?;
    writeln!(out, "<meta charset=\"utf-8\">")?;
    writeln!(
        out,
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">"
    )?;
    writeln!(out, "<title>QA report {}</title>", text(&run.run_id))?;
    writeln!(out, "<style>{STYLE}</style>\n</head>\n<body>\n<main>")?;
    header(out, run)?;
    summary(out, run)?;
    profile(out, run)?;
    coverage(out, run, reqs)?;
    findings(
        out,
        run,
        VerdictStatus::Fail,
        ("fix", "Findings to fix", "Most severe first."),
    )?;
    findings(
        out,
        run,
        VerdictStatus::NeedsReview,
        (
            "review",
            "Needs a human look",
            "Code could not decide these. Someone should read the evidence.",
        ),
    )?;
    findings(
        out,
        run,
        VerdictStatus::Known,
        (
            "known",
            "Known issues",
            "The owner already listed these as known bugs. They do not fail the run.",
        ),
    )?;
    blocked(out, run)?;
    writeln!(
        out,
        "<section id=\"scope\">\n<h2>Scope</h2>\n<p>{}</p>\n</section>",
        text(DISCLAIMER)
    )?;
    metadata(out, run)?;
    writeln!(out, "</main>\n</body>\n</html>")
}

fn header(out: &mut String, run: &RunRecord) -> fmt::Result {
    let tier = run.profile.tier;
    let threshold = words(&tier.fail_threshold());
    let failing = run
        .verdicts
        .iter()
        .filter(|v| impact(v, tier) == Impact::Fail)
        .count();
    let (class, outcome, detail) = match overall_status(run) {
        OverallStatus::Passed => (
            "pass",
            "Passed",
            format!(
                "Nothing failed at {threshold} severity or above, the limit for tier {tier:?}."
            ),
        ),
        OverallStatus::FailedTierThreshold => (
            "fail",
            "Failed",
            format!(
                "{} at {threshold} severity or above, so the run fails at tier {tier:?}.",
                count(failing, "finding")
            ),
        ),
        OverallStatus::Incomplete => (
            "warn",
            "Incomplete",
            "The run did not finish, so these results are partial.".to_owned(),
        ),
        OverallStatus::Rejected => (
            "warn",
            "Rejected",
            "The run was rejected, so these results are partial.".to_owned(),
        ),
        OverallStatus::Failed => (
            "fail",
            "Run stopped",
            "The run stopped with an error, so these results are partial.".to_owned(),
        ),
    };
    writeln!(out, "<header>\n<h1>QA report</h1>")?;
    writeln!(out, "<p class=\"muted\">Run {}</p>", text(&run.run_id))?;
    writeln!(
        out,
        "<p class=\"outcome {class}\"><strong>Outcome: {outcome}.</strong> {detail}</p>"
    )?;
    writeln!(out, "<ul class=\"banners\">")?;
    writeln!(
        out,
        "<li><strong>{FALLBACK_BANNER}</strong>: code wrote this report from the run's data, \
         without the AI.</li>"
    )?;
    for banner in active_banners(run) {
        let why = match banner {
            Banner::Incomplete => "the run did not finish.",
            Banner::DocCoverageIncomplete => "some requirements in the test document have no case.",
            Banner::CustomRoles => "the agents' role files differ from the bundled ones.",
            Banner::CustomRules => "the rule packs differ from the bundled ones.",
            Banner::Rejected => "the run was rejected.",
            Banner::Failed => "the run stopped with an error.",
        };
        writeln!(out, "<li><strong>{}</strong>: {why}</li>", banner.text())?;
    }
    writeln!(out, "</ul>\n</header>")
}

fn summary(out: &mut String, run: &RunRecord) -> fmt::Result {
    use Severity::{Critical, High, Info, Low, Medium};
    use VerdictStatus::{Blocked, Fail, Known, NeedsReview, Pass, Skipped};
    writeln!(out, "<section id=\"summary\">\n<h2>Summary</h2>")?;
    writeln!(
        out,
        "<p>{} crawled, {} checked, {} blocked by the guard.</p>",
        count(run.pages_crawled, "page"),
        count(run.verdicts.len(), "case"),
        count(run.blocked_hosts.len(), "request")
    )?;
    let statuses = [Pass, Fail, Known, NeedsReview, Blocked, Skipped];
    let by_status = statuses.map(|s| run.verdicts.iter().filter(|v| v.status == s).count());
    table_row(
        out,
        "Cases by result",
        &statuses.map(|s| words(&s)),
        &by_status,
    )?;
    // Like `verify_report`: passed and skipped cases have nothing to rate.
    let rated = || {
        run.verdicts
            .iter()
            .filter(|v| !matches!(v.status, Pass | Skipped))
    };
    let severities = [Critical, High, Medium, Low, Info];
    let by_severity = severities.map(|s| rated().filter(|v| v.severity == Some(s)).count());
    table_row(
        out,
        "Findings by severity",
        &severities.map(|s| words(&s)),
        &by_severity,
    )?;
    writeln!(out, "</section>")
}

/// A table with one row of headings and one row of counts.
fn table_row(out: &mut String, caption: &str, heads: &[String], counts: &[usize]) -> fmt::Result {
    write!(
        out,
        "<table>\n<caption class=\"muted\">{caption}</caption>\n<tr>"
    )?;
    for head in heads {
        write!(out, "<th>{head}</th>")?;
    }
    write!(out, "</tr>\n<tr>")?;
    for n in counts {
        write!(out, "<td>{n}</td>")?;
    }
    writeln!(out, "</tr>\n</table>")
}

fn profile(out: &mut String, run: &RunRecord) -> fmt::Result {
    let profile = &run.profile;
    let list = |names: Vec<String>| {
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        }
    };
    writeln!(out, "<section id=\"profile\">\n<h2>Profile</h2>\n<dl>")?;
    writeln!(
        out,
        "<dt>App types</dt><dd>{}</dd>",
        list(profile.app_types.iter().map(words).collect())
    )?;
    writeln!(
        out,
        "<dt>Risk factors</dt><dd>{}</dd>",
        list(profile.factors.iter().map(words).collect())
    )?;
    writeln!(out, "<dt>Risk score</dt><dd>{}</dd>", profile.score)?;
    writeln!(
        out,
        "<dt>Tier</dt><dd>{:?}: a failure at {} severity or above fails the run</dd>",
        profile.tier,
        words(&profile.tier.fail_threshold())
    )?;
    writeln!(out, "</dl>\n</section>")
}

fn coverage(out: &mut String, run: &RunRecord, reqs: &[Requirement]) -> fmt::Result {
    writeln!(
        out,
        "<section id=\"coverage\">\n<h2>Requirement coverage</h2>"
    )?;
    if reqs.is_empty() {
        return writeln!(
            out,
            "<p>The test document lists no requirements.</p>\n</section>"
        );
    }
    writeln!(
        out,
        "<table>\n<tr><th>Requirement</th><th>Priority</th><th>Cases</th></tr>"
    )?;
    for req in reqs {
        write!(
            out,
            "<tr><td><strong>{}</strong> {}</td><td>{:?}</td><td>",
            text(&req.id),
            text(&req.text),
            req.priority
        )?;
        let cases: Vec<&Verdict> = run
            .verdicts
            .iter()
            .filter(|v| v.rule_id.as_deref() == Some(req.id.as_str()))
            .collect();
        if cases.is_empty() {
            write!(out, "not tested")?;
        }
        for (i, v) in cases.iter().enumerate() {
            let gap = if i == 0 { "" } else { "<br>" };
            write!(
                out,
                "{gap}{}: {}",
                text(v.case_id.as_str()),
                words(&v.status)
            )?;
        }
        writeln!(out, "</td></tr>")?;
    }
    writeln!(out, "</table>\n</section>")
}

/// One section of findings with `status`. `(id, heading, intro)` describe the section.
fn findings(
    out: &mut String,
    run: &RunRecord,
    status: VerdictStatus,
    (id, heading, intro): (&str, &str, &str),
) -> fmt::Result {
    let tier = run.profile.tier;
    let mut found: Vec<&Verdict> = run.verdicts.iter().filter(|v| v.status == status).collect();
    // An unrated failure fails at every tier, so it sorts with the critical ones.
    found.sort_by_key(|v| Reverse(v.severity.unwrap_or(Severity::Critical)));
    writeln!(out, "<section id=\"{id}\">\n<h2>{heading}</h2>")?;
    if found.is_empty() {
        return writeln!(out, "<p>None.</p>\n</section>");
    }
    writeln!(out, "<p class=\"muted\">{intro}</p>")?;
    for v in found {
        writeln!(out, "<article class=\"finding\">")?;
        writeln!(out, "<h3>{}</h3>\n<dl>", text(v.case_id.as_str()))?;
        writeln!(
            out,
            "<dt>Rule</dt><dd>{}</dd>",
            v.rule_id.as_deref().map_or_else(|| "none".to_owned(), text)
        )?;
        let severity = v
            .severity
            .map_or_else(|| "unrated".to_owned(), |s| words(&s));
        writeln!(out, "<dt>Severity</dt><dd>{severity}</dd>")?;
        if status == VerdictStatus::Fail {
            let effect = if impact(v, tier) == Impact::Fail {
                format!("Fails the run at tier {tier:?}")
            } else {
                format!("Warning only: below the tier {tier:?} limit")
            };
            writeln!(out, "<dt>Effect</dt><dd>{effect}</dd>")?;
        }
        writeln!(out, "</dl>")?;
        let evidence = if v.evidence.trim().is_empty() {
            "No evidence was recorded.".to_owned()
        } else {
            text(&v.evidence)
        };
        writeln!(out, "<p class=\"evidence\">{evidence}</p>\n</article>")?;
    }
    writeln!(out, "</section>")
}

fn blocked(out: &mut String, run: &RunRecord) -> fmt::Result {
    writeln!(
        out,
        "<section id=\"blocked\">\n<h2>Hosts the guard blocked</h2>"
    )?;
    let mut groups: BTreeMap<(&str, &str, &str), usize> = BTreeMap::new();
    for request in &run.blocked_hosts {
        *groups
            .entry((&request.host, &request.layer, &request.reason))
            .or_default() += 1;
    }
    if groups.is_empty() {
        return writeln!(out, "<p>The guard blocked nothing.</p>\n</section>");
    }
    writeln!(
        out,
        "<table>\n<tr><th>Host</th><th>Layer</th><th>Reason</th><th>Requests</th></tr>"
    )?;
    for ((host, layer, reason), n) in groups {
        writeln!(
            out,
            "<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{n}</td></tr>",
            text(host),
            text(layer),
            text(reason)
        )?;
    }
    writeln!(out, "</table>\n</section>")
}

fn metadata(out: &mut String, run: &RunRecord) -> fmt::Result {
    writeln!(out, "<section id=\"run\">\n<h2>Run details</h2>\n<dl>")?;
    writeln!(
        out,
        "<dt>Run ID</dt><dd><code>{}</code></dd>",
        text(&run.run_id)
    )?;
    writeln!(
        out,
        "<dt>Document hash</dt><dd><code>{}</code></dd>",
        text(&run.doc_hash)
    )?;
    writeln!(out, "<dt>Written by</dt><dd>Code, without the AI</dd>")?;
    writeln!(out, "</dl>\n</section>")
}

/// `3 findings`, `1 finding`.
fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// A variant's name in plain words: `NeedsReview` becomes `needs review`.
fn words(name: &impl fmt::Debug) -> String {
    let mut out = String::new();
    for (i, c) in format!("{name:?}").chars().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            out.push(' ');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// A value from the run, ready for the page: secrets masked, then HTML-escaped.
fn text(value: &str) -> String {
    escape(&mask(value))
}

/// Hides each word that looks like a secret, or the whole text if that is not enough.
fn mask(value: &str) -> Cow<'_, str> {
    if !has_known_secret(value) {
        return Cow::Borrowed(value);
    }
    let masked = value
        .split(' ')
        .map(|word| {
            if has_known_secret(word) {
                "[hidden]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if has_known_secret(&masked) {
        Cow::Borrowed("[hidden because it looks like a secret]")
    } else {
        Cow::Owned(masked)
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
