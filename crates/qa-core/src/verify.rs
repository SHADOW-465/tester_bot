//! The gates. Code decides here whether an agent's answer is accepted; the agent never does.
//!
//! Each check returns every problem it found, so a retry can fix them all at once.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::doc::DocModel;
use crate::secrets::has_known_secret;
use crate::types::{
    AgentKind, Banner, CoverageRow, CoverageStatus, DocAck, OverallStatus, ROLE_FILES,
    ReportOutput, ReqCoverage, RoleAck, RunRecord, RunState, SeverityCounts, StatusCounts, Tier,
    Verdict, VerdictStatus,
};

/// The sentence every report must show.
pub const DISCLAIMER: &str =
    "This is a basic check, not a penetration test. It does not cover the full OWASP Top 10.";

/// Longest allowed section summary, in words.
pub const MAX_SUMMARY_WORDS: usize = 20;

/// Why an answer was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", .0.join("\n"))]
pub struct Rejection(pub Vec<String>);

/// Collects problems as they are found.
#[derive(Default)]
struct Problems(Vec<String>);

impl Problems {
    fn check(&mut self, ok: bool, message: impl FnOnce() -> String) {
        if !ok {
            self.0.push(message());
        }
    }

    fn finish(self) -> Result<(), Rejection> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Rejection(self.0))
        }
    }
}

/// Checks that `agent` read its whole role pack.
///
/// # Errors
/// Lists everything wrong with the acknowledgement.
pub fn verify_role_ack(
    ack: &RoleAck,
    agent: AgentKind,
    role_pack_hash: &str,
) -> Result<(), Rejection> {
    let mut problems = Problems::default();
    role_ack(&mut problems, ack, agent, role_pack_hash);
    problems.finish()
}

fn role_ack(problems: &mut Problems, ack: &RoleAck, agent: AgentKind, role_pack_hash: &str) {
    problems.check(ack.agent == agent, || {
        format!("role_ack.agent must be {agent}")
    });
    problems.check(ack.role_pack_hash == role_pack_hash, || {
        "role_ack.role_pack_hash does not match".into()
    });
    problems.check(ack.ready, || "role_ack.ready must be true".into());
    for file in ROLE_FILES {
        problems.check(ack.files_read.iter().any(|read| read == file), || {
            format!("role_ack.files_read is missing {file}")
        });
    }
}

/// Checks that an agent read the whole document and covered what `tier` requires.
///
/// `case_ids` are the cases the same answer plans.
///
/// # Errors
/// Lists everything wrong with the acknowledgement.
pub fn verify_doc_ack(
    ack: &DocAck,
    doc: &DocModel,
    tier: Tier,
    role_pack_hash: &str,
    case_ids: &BTreeSet<&str>,
) -> Result<(), Rejection> {
    let mut problems = Problems::default();
    problems.check(ack.role_pack_hash == role_pack_hash, || {
        "doc_ack.role_pack_hash does not match".into()
    });
    problems.check(ack.doc_hash == doc.hash, || {
        "doc_ack.doc_hash does not match".into()
    });

    for section in &doc.sections {
        let count = ack
            .sections
            .iter()
            .filter(|summary| summary.id == section.id)
            .count();
        problems.check(count == 1, || {
            format!(
                "doc_ack.sections must have {} once, but has it {count} times",
                section.id
            )
        });
    }
    for summary in &ack.sections {
        let id = &summary.id;
        problems.check(doc.sections.iter().any(|section| section.id == *id), || {
            format!("doc_ack.sections has {id:?}, which is not in the document")
        });
        let words = summary.summary.split_whitespace().count();
        problems.check((1..=MAX_SUMMARY_WORDS).contains(&words), || {
            format!("the summary of {id} has {words} words; use 1 to {MAX_SUMMARY_WORDS}")
        });
    }

    for req in doc.reqs.iter().filter(|req| tier.requires(req.priority)) {
        problems.check(ack.map.contains_key(&req.id), || {
            format!(
                "{} is {:?}, so {tier:?} needs it in doc_ack.map",
                req.id, req.priority
            )
        });
    }
    for (id, coverage) in &ack.map {
        problems.check(doc.reqs.iter().any(|req| req.id == *id), || {
            format!("doc_ack.map has {id:?}, which is not in the document")
        });
        match coverage {
            ReqCoverage::NotTestable(reason) => {
                problems.check(!reason.trim().is_empty(), || {
                    format!("{id} is not_testable without a reason")
                });
            }
            ReqCoverage::TestIds(tests) => {
                problems.check(!tests.is_empty(), || format!("{id} has an empty test_ids"));
                for test in tests
                    .iter()
                    .filter(|test| !case_ids.contains(test.as_str()))
                {
                    problems
                        .0
                        .push(format!("{id} cites {test:?}, which is not in cases"));
                }
            }
        }
    }
    problems.finish()
}

/// Checks a report against the run it describes.
///
/// `secrets` are the real values of keys and test passwords, so they can be searched for.
///
/// # Errors
/// Lists everything wrong with the report. Secrets are never repeated.
// The wording of a finding is the agent's own, so code can't check that it is a fair account of the
// evidence. Everything that decides the outcome is checked.
pub fn verify_report(
    report: &ReportOutput,
    run: &RunRecord,
    role_pack_hash: &str,
    secrets: &[&str],
) -> Result<(), Rejection> {
    let mut problems = Problems::default();
    role_ack(
        &mut problems,
        &report.role_ack,
        AgentKind::Report,
        role_pack_hash,
    );
    report_ack(&mut problems, report, run, role_pack_hash);
    summary(&mut problems, report, run);
    findings(&mut problems, report, run);
    for row in &report.coverage_matrix {
        coverage_row(&mut problems, row, &run.verdicts);
    }
    blocked_hosts(&mut problems, report, run);
    html(&mut problems, report, run);
    no_secrets(&mut problems, report, secrets);
    problems.finish()
}

fn report_ack(problems: &mut Problems, report: &ReportOutput, run: &RunRecord, hash: &str) {
    let ack = &report.ack;
    problems.check(ack.role_pack_hash == hash, || {
        "ack.role_pack_hash does not match".into()
    });
    problems.check(ack.run_id == run.run_id, || {
        "ack.run_id does not match".into()
    });
    problems.check(ack.doc_hash == run.doc_hash, || {
        "ack.doc_hash does not match".into()
    });
    problems.check(ack.self_eval_passed, || {
        "ack.self_eval_passed must be true".into()
    });
    problems.check(ack.verdict_count == run.verdicts.len(), || {
        format!("ack.verdict_count must be {}", run.verdicts.len())
    });
    // Sorted lists, not sets, so a repeated ID is caught too.
    let mut cited: Vec<&str> = ack.cited_case_ids.iter().map(String::as_str).collect();
    let mut actual: Vec<&str> = run.verdicts.iter().map(|v| v.case_id.as_str()).collect();
    cited.sort_unstable();
    actual.sort_unstable();
    problems.check(cited == actual, || {
        "ack.cited_case_ids must list every case in the run exactly once".into()
    });
}

/// True for results the report has to explain.
fn needs_explaining(status: VerdictStatus) -> bool {
    matches!(
        status,
        VerdictStatus::Fail | VerdictStatus::NeedsReview | VerdictStatus::Known
    )
}

fn status_counts(verdicts: &[Verdict]) -> StatusCounts {
    let mut counts = StatusCounts::default();
    for verdict in verdicts {
        *match verdict.status {
            VerdictStatus::Pass => &mut counts.pass,
            VerdictStatus::Fail => &mut counts.fail,
            VerdictStatus::Known => &mut counts.known,
            VerdictStatus::NeedsReview => &mut counts.needs_review,
            VerdictStatus::Blocked => &mut counts.blocked,
            VerdictStatus::Skipped => &mut counts.skipped,
        } += 1;
    }
    counts
}

fn severity_counts(verdicts: &[Verdict]) -> SeverityCounts {
    use crate::types::Severity::{Critical, High, Info, Low, Medium};
    let count = |severity| {
        verdicts
            .iter()
            .filter(|v| !matches!(v.status, VerdictStatus::Pass | VerdictStatus::Skipped))
            .filter(|v| v.severity == Some(severity))
            .count()
    };
    SeverityCounts {
        critical: count(Critical),
        high: count(High),
        medium: count(Medium),
        low: count(Low),
        info: count(Info),
    }
}

/// The outcome the report must state.
#[must_use]
pub fn overall_status(run: &RunRecord) -> OverallStatus {
    let threshold = run.profile.tier.fail_threshold();
    match run.state {
        RunState::Running | RunState::Incomplete => OverallStatus::Incomplete,
        RunState::Rejected => OverallStatus::Rejected,
        RunState::Failed => OverallStatus::Failed,
        RunState::Completed => {
            // A failure nobody rated counts as over the threshold.
            let failed = run.verdicts.iter().any(|v| {
                v.status == VerdictStatus::Fail && v.severity.is_none_or(|s| s >= threshold)
            });
            if failed {
                OverallStatus::FailedTierThreshold
            } else {
                OverallStatus::Passed
            }
        }
    }
}

/// The warnings the report must show.
#[must_use]
pub fn active_banners(run: &RunRecord) -> BTreeSet<Banner> {
    [
        (
            matches!(run.state, RunState::Running | RunState::Incomplete),
            Banner::Incomplete,
        ),
        (run.state == RunState::Rejected, Banner::Rejected),
        (run.state == RunState::Failed, Banner::Failed),
        (run.doc_coverage_incomplete, Banner::DocCoverageIncomplete),
        (run.custom_roles, Banner::CustomRoles),
        (run.custom_rules, Banner::CustomRules),
    ]
    .into_iter()
    .filter_map(|(active, banner)| active.then_some(banner))
    .collect()
}

fn summary(problems: &mut Problems, report: &ReportOutput, run: &RunRecord) {
    let summary = &report.summary;
    let status = overall_status(run);
    problems.check(summary.overall_status == status, || {
        format!("summary.overall_status must be {status:?}")
    });
    let tier = run.profile.tier;
    problems.check(summary.tier == tier, || {
        format!("summary.tier must be {tier:?}")
    });
    problems.check(summary.tier_fail_threshold == tier.fail_threshold(), || {
        format!(
            "summary.tier_fail_threshold must be {:?}",
            tier.fail_threshold()
        )
    });
    let counts = status_counts(&run.verdicts);
    problems.check(summary.counts == counts, || {
        format!("summary.counts must be {counts:?}")
    });
    let counts = severity_counts(&run.verdicts);
    problems.check(summary.severity_counts == counts, || {
        format!("summary.severity_counts must be {counts:?}")
    });
    problems.check(summary.pages_crawled == run.pages_crawled, || {
        format!("summary.pages_crawled must be {}", run.pages_crawled)
    });
    problems.check(summary.blocked_requests == run.blocked_hosts.len(), || {
        format!(
            "summary.blocked_requests must be {}",
            run.blocked_hosts.len()
        )
    });
    let banners: BTreeSet<Banner> = summary.banners.iter().copied().collect();
    let active = active_banners(run);
    problems.check(banners == active, || {
        format!("summary.banners must be {active:?}")
    });
}

fn findings(problems: &mut Problems, report: &ReportOutput, run: &RunRecord) {
    for verdict in run.verdicts.iter().filter(|v| needs_explaining(v.status)) {
        let id = verdict.case_id.as_str();
        let count = report
            .findings
            .iter()
            .filter(|finding| finding.case_id == id)
            .count();
        problems.check(count == 1, || {
            format!("findings must have {id} once, not {count} times")
        });
    }
    for finding in &report.findings {
        let id = &finding.case_id;
        let Some(verdict) = run.verdicts.iter().find(|v| v.case_id.as_str() == id) else {
            problems
                .0
                .push(format!("findings has {id:?}, which is not in the run"));
            continue;
        };
        problems.check(
            (finding.status, finding.severity, &finding.rule_id)
                == (verdict.status, verdict.severity, &verdict.rule_id),
            || format!("the finding for {id} changes the status, severity or rule_id"),
        );
        problems.check(
            needs_explaining(verdict.status) || verdict.status == VerdictStatus::Blocked,
            || format!("{id} is not a finding"),
        );
        for (name, text) in [("evidence", &finding.evidence), ("fix", &finding.fix)] {
            problems.check(!text.trim().is_empty(), || {
                format!("the finding for {id} has no {name}")
            });
        }
    }
}

fn coverage_row(problems: &mut Problems, row: &CoverageRow, verdicts: &[Verdict]) {
    let id = &row.req_id;
    if row.case_ids.is_empty() {
        let honest = matches!(
            row.status,
            CoverageStatus::NotTestable | CoverageStatus::Skipped
        );
        problems.check(honest, || {
            format!("coverage of {id} cites no case, so it was not tested")
        });
        return;
    }
    let mut statuses = Vec::new();
    for case in &row.case_ids {
        match verdicts.iter().find(|v| v.case_id.as_str() == case) {
            Some(verdict) => statuses.push(match verdict.status {
                VerdictStatus::Pass => CoverageStatus::Pass,
                VerdictStatus::Fail => CoverageStatus::Fail,
                VerdictStatus::Blocked => CoverageStatus::Blocked,
                VerdictStatus::Skipped => CoverageStatus::Skipped,
                VerdictStatus::NeedsReview => CoverageStatus::NeedsReview,
                VerdictStatus::Known => CoverageStatus::Known,
            }),
            None => problems
                .0
                .push(format!("coverage of {id} cites {case:?}, not in the run")),
        }
    }
    // One failure makes the requirement fail, and "pass" needs every case to pass.
    let honest = if statuses.contains(&CoverageStatus::Fail) {
        row.status == CoverageStatus::Fail
    } else if row.status == CoverageStatus::Pass {
        statuses
            .iter()
            .all(|status| *status == CoverageStatus::Pass)
    } else {
        statuses.contains(&row.status)
    };
    problems.check(honest, || {
        format!("coverage of {id} does not match its cases")
    });
}

fn blocked_hosts(problems: &mut Problems, report: &ReportOutput, run: &RunRecord) {
    let mut actual: BTreeMap<&str, usize> = BTreeMap::new();
    for request in &run.blocked_hosts {
        *actual.entry(&request.host).or_default() += 1;
    }
    let mut reported: BTreeMap<&str, usize> = BTreeMap::new();
    for host in &report.blocked_hosts {
        let count = reported.entry(&host.host).or_default();
        *count = count.saturating_add(host.count);
    }
    problems.check(actual == reported, || {
        format!("blocked_hosts must add up to {actual:?}")
    });
}

/// One whole tag. Quoted attribute values may contain `>`.
static TAG: LazyLock<Regex> =
    LazyLock::new(|| crate::pattern(r#"<[a-zA-Z/!](?:"[^"]*"|'[^']*'|[^'">])*>"#));
static STYLE_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| crate::pattern(r"(?is)<style\b[^>]*>(.*?)</style\s*>"));
static HANDLER: LazyLock<Regex> = LazyLock::new(|| crate::pattern(r#"(?i)[\s"'/]on[a-z]+\s*="#));
/// Tags that run code, load something or send something.
static BANNED_TAG: LazyLock<Regex> = LazyLock::new(|| {
    crate::pattern(r"(?i)<(?:script|iframe|frame|object|embed|applet|base|link|form)\b")
});
static REFRESH: LazyLock<Regex> = LazyLock::new(|| crate::pattern(r"(?i)<meta\b[^>]*\brefresh\b"));
static URL_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    crate::pattern(
        r#"(?i)[\s"'/](?P<name>src|srcset|href|xlink:href|poster|data|background|action|formaction|ping)\s*=\s*(?:"(?P<a>[^"]*)"|'(?P<b>[^']*)'|(?P<c>[^\s"'>]+))"#,
    )
});
static CSS_LOAD: LazyLock<Regex> = LazyLock::new(|| {
    crate::pattern(r#"(?i)@import|https?:|url\(\s*["']?\s*(?P<target>[^"')\s]*)"#)
});

/// The HTML must be one static page: no code, nothing loaded from outside.
// ponytail: text rules, not an HTML parser. They lean towards refusing, and a refused report only
// means the built-in template is used. CSS escapes (`\75rl(`) are not decoded; add a
// `default-src 'none'` CSP to the saved file if that matters.
fn html_is_static(problems: &mut Problems, html: &str) {
    let mut check = |ok, message: &str| problems.check(ok, || format!("html_body {message}"));
    let start = html.trim_start().get(..15).unwrap_or_default();
    check(
        start.eq_ignore_ascii_case("<!doctype html>"),
        "must start with <!doctype html>",
    );
    check(
        !BANNED_TAG.is_match(html),
        "has a script, frame, form, link or similar tag",
    );
    check(!REFRESH.is_match(html), "has a refresh tag");

    // Whatever is left after removing whole tags is text, and a raw `<` there was never escaped.
    let text = TAG.replace_all(html, "");
    check(!text.contains('<'), "has an unescaped < or a broken tag");

    let mut css: String = STYLE_BLOCK
        .captures_iter(html)
        .filter_map(|c| c.get(1))
        .map(|c| c.as_str())
        .collect();
    for tag in TAG.find_iter(html).map(|tag| tag.as_str()) {
        check(!HANDLER.is_match(tag), "has an on...= handler");
        let is_link = tag.get(..3).is_some_and(|t| t.eq_ignore_ascii_case("<a "));
        for attribute in URL_ATTRIBUTE.captures_iter(tag) {
            let value = ["a", "b", "c"]
                .iter()
                .find_map(|group| attribute.name(group))
                .map_or("", |value| value.as_str().trim());
            // Following a link is the reader's choice. Everything else loads by itself.
            let ok = if is_link && attribute["name"].eq_ignore_ascii_case("href") {
                ["#", "http://", "https://"]
                    .iter()
                    .any(|start| value.starts_with(start))
            } else {
                ["#", "data:image/"]
                    .iter()
                    .any(|start| value.starts_with(start))
            };
            check(
                ok,
                "links to something outside the page or runs code from a link",
            );
        }
        if tag.to_ascii_lowercase().contains("style") {
            css.push_str(tag);
        }
    }
    for load in CSS_LOAD.captures_iter(&css) {
        let target = load.name("target").map_or("", |target| target.as_str());
        let inside = target.starts_with("data:image/") || target.starts_with('#');
        check(inside, "has CSS that loads something from outside");
    }
}

/// Everything that stops `html` being one static page: no code, nothing loaded from outside.
///
/// The same check `verify_report` runs on `html_body`, so a report written by code can be held to
/// the rules an agent's report is. Empty means the page passes.
#[must_use]
pub fn static_html_problems(html: &str) -> Vec<String> {
    let mut problems = Problems::default();
    html_is_static(&mut problems, html);
    problems.0
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn html(problems: &mut Problems, report: &ReportOutput, run: &RunRecord) {
    let html = &report.html_body;
    html_is_static(problems, html);

    // Only what a reader sees counts, not a class name or a comment.
    let shown = STYLE_BLOCK.replace_all(html, " ");
    let shown = TAG.replace_all(&shown, " ");
    let shown = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    problems.check(shown.contains(DISCLAIMER), || {
        "html_body must show the disclaimer".into()
    });
    for verdict in run.verdicts.iter().filter(|v| needs_explaining(v.status)) {
        let id = verdict.case_id.as_str();
        // Whole IDs, so FT-A-10 does not count as FT-A-1.
        let found = shown
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .any(|word| word == id);
        problems.check(found, || format!("html_body leaves out {id}"));
    }
    for request in &run.blocked_hosts {
        problems.check(shown.contains(&escape(&request.host)), || {
            format!("html_body leaves out the blocked host {}", request.host)
        });
    }
    // "DOC COVERAGE INCOMPLETE" must not count as "INCOMPLETE".
    let without_long = shown.replace(Banner::DocCoverageIncomplete.text(), " ");
    for banner in active_banners(run) {
        let text = if banner == Banner::Incomplete {
            &without_long
        } else {
            &shown
        };
        problems.check(text.contains(banner.text()), || {
            format!("html_body leaves out the {} banner", banner.text())
        });
    }
}

fn no_secrets(problems: &mut Problems, report: &ReportOutput, secrets: &[&str]) {
    fn strings<'a>(value: &'a serde_json::Value, found: &mut Vec<&'a str>) {
        match value {
            serde_json::Value::String(text) => found.push(text),
            serde_json::Value::Array(items) => items.iter().for_each(|item| strings(item, found)),
            serde_json::Value::Object(fields) => {
                fields.values().for_each(|field| strings(field, found));
            }
            _ => {}
        }
    }
    let Ok(value) = serde_json::to_value(report) else {
        problems
            .0
            .push("the report could not be searched for secrets".into());
        return;
    };
    let mut texts = Vec::new();
    strings(&value, &mut texts);
    let leaks = texts.iter().any(|text| {
        has_known_secret(text)
            || secrets
                .iter()
                .filter(|secret| !secret.is_empty())
                .any(|secret| text.contains(*secret) || text.contains(&escape(secret)))
    });
    problems.check(!leaks, || "the report contains a secret. Mask it".into());
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::doc;

    const ROLE_HASH: &str = "7c4a8d09ca3762af61e59520943dc26494f8941b1234567890abcdef12345678";

    fn role(agent: &str) -> RoleAck {
        serde_json::from_value(json!({
            "agent": agent, "role_pack_hash": ROLE_HASH, "files_read": ROLE_FILES, "ready": true,
        }))
        .unwrap()
    }

    #[test]
    fn c5_1_role_ack() {
        let check = |ack: &RoleAck| verify_role_ack(ack, AgentKind::Security, ROLE_HASH);
        assert_eq!(check(&role("security")), Ok(()));
        assert!(check(&role("functional")).is_err());
        assert!(
            check(&RoleAck {
                ready: false,
                ..role("security")
            })
            .is_err()
        );
        assert!(
            check(&RoleAck {
                role_pack_hash: "x".into(),
                ..role("security")
            })
            .is_err()
        );
        for file in ROLE_FILES {
            let mut ack = role("security");
            ack.files_read.retain(|read| read != file);
            assert!(check(&ack).unwrap_err().to_string().contains(file));
        }
    }

    fn doc_and_ack() -> (DocModel, DocAck) {
        let doc = doc::parse(doc::tests::DOC.as_bytes()).unwrap();
        let sections: Vec<_> = (1..=7)
            .map(|n| json!({"id": format!("S{n}"), "summary": "Short."}))
            .collect();
        let ack = serde_json::from_value(json!({
            "role_pack_hash": ROLE_HASH,
            "doc_hash": doc.hash,
            "sections": sections,
            "map": {
                "FR-01": {"test_ids": ["FT-LOGIN-01"]},
                "FR-02": {"not_testable": "No delete button"},
                "SR-01": {"not_testable": "Security agent covers it"},
                "DR-01": {"test_ids": ["FT-NOTE-01"]},
            },
        }))
        .unwrap();
        (doc, ack)
    }

    fn check_doc(doc: &DocModel, ack: &DocAck, tier: Tier) -> Result<(), Rejection> {
        verify_doc_ack(
            ack,
            doc,
            tier,
            ROLE_HASH,
            &["FT-LOGIN-01", "FT-NOTE-01"].into(),
        )
    }

    #[test]
    fn c5_2_doc_ack_proves_the_document_was_read() {
        let (doc, good) = doc_and_ack();
        assert_eq!(check_doc(&doc, &good, Tier::L3), Ok(()));

        let refused = |change: &dyn Fn(&mut DocAck)| {
            let mut ack = good.clone();
            change(&mut ack);
            check_doc(&doc, &ack, Tier::L1).unwrap_err().to_string()
        };
        assert!(refused(&|ack| ack.doc_hash.push('0')).contains("doc_hash"));
        assert!(refused(&|ack| ack.role_pack_hash.clear()).contains("role_pack_hash"));
        assert!(refused(&|ack| drop(ack.sections.remove(3))).contains("S4"));
        assert!(refused(&|ack| ack.sections[1] = ack.sections[0].clone()).contains("S1"));
        assert!(refused(&|ack| ack.sections[0].id = "S9".into()).contains("S9"));
        assert!(refused(&|ack| ack.sections[0].summary = " ".into()).contains("0 words"));
        assert!(refused(&|ack| ack.sections[0].summary = "w ".repeat(21)).contains("21 words"));

        let mut ack = good.clone();
        ack.sections[0].summary = "w ".repeat(20);
        assert_eq!(check_doc(&doc, &ack, Tier::L1), Ok(()));
    }

    #[test]
    fn c5_3_each_tier_requires_more_priorities() {
        let (doc, good) = doc_and_ack();
        // FR-01 is P0, DR-01 is P1, FR-02 is P2.
        for (missing, refused_at) in [
            ("FR-01", [true, true, true]),
            ("DR-01", [false, true, true]),
            ("FR-02", [false, false, true]),
        ] {
            let mut ack = good.clone();
            ack.map.remove(missing);
            let refused = [Tier::L1, Tier::L2, Tier::L3].map(|t| check_doc(&doc, &ack, t).is_err());
            assert_eq!(refused, refused_at, "{missing}");
        }
    }

    #[test]
    fn c5_4_doc_ack_cites_only_real_things() {
        let (doc, good) = doc_and_ack();
        for (id, coverage) in [
            ("FR-01", ReqCoverage::TestIds(vec!["FT-MADE-UP".into()])),
            ("FR-01", ReqCoverage::TestIds(vec![])),
            ("FR-01", ReqCoverage::NotTestable(" ".into())),
            ("FR-77", ReqCoverage::NotTestable("Not there".into())),
        ] {
            let mut ack = good.clone();
            ack.map.insert(id.into(), coverage.clone());
            assert!(
                check_doc(&doc, &ack, Tier::L1).is_err(),
                "accepted {id}: {coverage:?}"
            );
        }
    }

    const HTML: &str = r##"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><style>body{color:#111;background:url(#g)}</style></head>
<body><h1>Report</h1><a href="#f">Findings</a> <a href="https://example.com/?a=1">site</a>
<article class="card" title="a > b">ST-AUTH-01 &lt;script&gt; <b>ST-HDR-01</b></article>
<p>Known: FT-NOTE-02</p><p>Blocked: fonts.googleapis.com</p>
<p>This is a basic check, not a penetration test.
It does not cover the full OWASP Top 10.</p><img src="data:image/png;base64,AA" alt="">
</body></html>"##;

    /// The worked example the report agent learns from, and the run it describes.
    fn example() -> (ReportOutput, RunRecord) {
        let markdown =
            include_str!("../../qa-agents/roles/report/examples.md").replace("\r\n", "\n");
        let block = markdown
            .split("```json\n")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let mut report: Value = serde_json::from_str(block).unwrap();
        report["html_body"] = HTML.into();
        let blocked = json!({
            "host": "fonts.googleapis.com", "url": "https://fonts.googleapis.com/css",
            "method": "GET", "layer": "filter", "reason": "not listed",
        });
        let verdict = |id: &str, status: &str, severity: Value, rule: &str| {
            json!({"case_id": id, "status": status, "severity": severity, "rule_id": rule,
                   "evidence": "seen"})
        };
        let run = json!({
            "run_id": "20261225-143012",
            "doc_hash": report["ack"]["doc_hash"],
            "state": "completed",
            "profile": {"app_types": ["saas"], "factors": ["login"], "score": 7, "tier": "L3"},
            "verdicts": [
                verdict("FT-LOGIN-01", "pass", Value::Null, "FR-01"),
                verdict("ST-AUTH-01", "fail", "high".into(), "SEC-AUTH-01"),
                verdict("ST-HDR-01", "fail", "medium".into(), "SEC-HDR-01"),
                verdict("FT-NOTE-02", "known", "low".into(), "FR-03"),
            ],
            "blocked_hosts": [blocked, blocked],
            "pages_crawled": 6,
            "doc_coverage_incomplete": false, "custom_roles": false, "custom_rules": false,
        });
        (
            serde_json::from_value(report).unwrap(),
            serde_json::from_value(run).unwrap(),
        )
    }

    fn refused(change: impl FnOnce(&mut ReportOutput, &mut RunRecord)) -> String {
        let (mut report, mut run) = example();
        change(&mut report, &mut run);
        verify_report(&report, &run, ROLE_HASH, &["p&ss-word"])
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn c5_5_the_worked_example_is_accepted() {
        let (report, run) = example();
        assert_eq!(
            verify_report(&report, &run, ROLE_HASH, &["p&ss-word", ""]),
            Ok(())
        );
    }

    #[test]
    fn c5_6_a_report_cannot_change_the_results() {
        use crate::types::Severity;
        assert!(refused(|r, _| r.findings[0].status = VerdictStatus::Known).contains("ST-AUTH-01"));
        assert!(refused(|r, _| r.findings[1].severity = Some(Severity::Low)).contains("ST-HDR-01"));
        assert!(refused(|r, _| r.findings[0].rule_id = None).contains("ST-AUTH-01"));
        assert!(refused(|r, _| r.findings[0].case_id = "ST-XSS-99".into()).contains("ST-XSS-99"));
        assert!(refused(|r, _| drop(r.findings.remove(2))).contains("FT-NOTE-02"));
        assert!(refused(|r, _| r.findings.push(r.findings[0].clone())).contains("2 times"));
        assert!(refused(|r, _| r.findings[0].fix.clear()).contains("no fix"));
        assert!(refused(|r, _| r.findings[0].evidence.clear()).contains("no evidence"));

        assert!(refused(|r, _| drop(r.ack.cited_case_ids.pop())).contains("cited_case_ids"));
        assert!(refused(|r, _| r.ack.cited_case_ids[0] = "FT-X".into()).contains("cited_case_ids"));
        assert!(refused(|r, _| r.ack.verdict_count = 3).contains("verdict_count"));
        assert!(refused(|r, _| r.ack.run_id.clear()).contains("run_id"));
        assert!(refused(|r, _| r.ack.doc_hash.clear()).contains("doc_hash"));
        assert!(refused(|r, _| r.ack.self_eval_passed = false).contains("self_eval"));

        assert!(refused(|r, _| r.summary.counts.pass = 2).contains("summary.counts"));
        assert!(refused(|r, _| r.summary.severity_counts.high = 0).contains("severity_counts"));
        assert!(refused(|r, _| r.summary.tier = Tier::L1).contains("summary.tier"));
        assert!(
            refused(|r, _| r.summary.overall_status = OverallStatus::Passed).contains("overall")
        );

        assert!(
            refused(|r, _| r.coverage_matrix[2].status = CoverageStatus::Pass).contains("SR-01")
        );
        assert!(refused(|r, _| r.coverage_matrix[0].case_ids.clear()).contains("FR-01"));
        assert!(
            refused(|r, _| r.coverage_matrix[0].case_ids = vec!["FT-X".into()]).contains("FT-X")
        );

        assert!(refused(|r, _| r.blocked_hosts.clear()).contains("blocked_hosts"));
        assert!(refused(|r, _| r.blocked_hosts[0].count = 1).contains("blocked_hosts"));
        assert!(refused(|r, _| r.html_body = HTML.replace("fonts.", "")).contains("fonts."));
        assert!(refused(|r, _| r.html_body = HTML.replace("OWASP", "")).contains("disclaimer"));
        assert!(
            refused(|r, _| r.html_body = HTML.replace("NOTE-02", "NOTE-021")).contains("NOTE-02")
        );
    }

    #[test]
    fn c5_6_every_banner_must_be_shown() {
        type Activate = fn(&mut RunRecord);
        let set: [(Activate, Banner); 6] = [
            (|run| run.state = RunState::Incomplete, Banner::Incomplete),
            (|run| run.state = RunState::Rejected, Banner::Rejected),
            (|run| run.state = RunState::Failed, Banner::Failed),
            (
                |run| run.doc_coverage_incomplete = true,
                Banner::DocCoverageIncomplete,
            ),
            (|run| run.custom_roles = true, Banner::CustomRoles),
            (|run| run.custom_rules = true, Banner::CustomRules),
        ];
        for (activate, banner) in set {
            let message = refused(|_, run| activate(run));
            assert!(message.contains("summary.banners"), "{message}");
            assert!(
                message.contains(&format!("the {} banner", banner.text())),
                "{message}"
            );

            let (mut report, mut run) = example();
            activate(&mut run);
            report.summary.banners = vec![banner];
            report.summary.overall_status = overall_status(&run);
            report.html_body = HTML.replace("<h1>", &format!("<p>{}</p><h1>", banner.text()));
            assert_eq!(
                verify_report(&report, &run, ROLE_HASH, &[]),
                Ok(()),
                "{banner:?}"
            );
        }
        assert!(refused(|r, _| r.summary.banners.push(Banner::CustomRules)).contains("banners"));

        let both = refused(|r, run| {
            run.state = RunState::Incomplete;
            run.doc_coverage_incomplete = true;
            r.html_body = HTML.replace("<h1>", "<p>DOC COVERAGE INCOMPLETE</p><h1>");
        });
        assert!(both.contains("the INCOMPLETE banner"), "{both}");
    }

    #[test]
    fn an_unrated_failure_is_over_every_threshold() {
        let (_, mut run) = example();
        run.profile.tier = Tier::L1;
        assert_eq!(
            overall_status(&run),
            OverallStatus::Passed,
            "high is under L1's critical"
        );
        run.verdicts[1].severity = None;
        assert_eq!(overall_status(&run), OverallStatus::FailedTierThreshold);
    }

    #[test]
    fn c5_7_the_html_must_be_static_and_hold_no_secrets() {
        for bad in [
            "<script>alert(1)</script>",
            "<SCRIPT src=x>",
            "<img src=x onerror=alert(1)>",
            "<img/onerror=alert(1) src='data:image/png,'>",
            "<!-- \" --><img src=\"data:image/png,\" onerror=alert(1)> \" >",
            "<svg onload = 'x'></svg>",
            "<img src=\"https://evil.test/x.png\">",
            "<img src='//evil.test/x.png'>",
            "<link rel=stylesheet href=https://evil.test/x.css>",
            "<iframe srcdoc='x'></iframe>",
            "<a href=\"javascript:alert(1)\">x</a>",
            "<a href='java&#115;cript:alert(1)'>x</a>",
            "<meta http-equiv=refresh content='0;url=https://evil.test'>",
            "<style>@import 'x.css';</style>",
            "<style>p{background:url(\"https://evil.test/x\")}</style>",
            "<p style=\"background:url(//evil.test/x)\">x</p>",
            "1 < 2",
            "<img src=x",
            "key gsk_abcdefghijklmnop1234",
            "password p&ss-word",
            "password p&amp;ss-word",
        ] {
            let html = HTML.replace("<h1>", &format!("{bad}<h1>"));
            let message = refused(|r, _| r.html_body = html);
            assert!(
                !message.contains("ss-word") && !message.contains("gsk_"),
                "{message}"
            );
        }
        assert!(
            refused(|r, _| r.html_body = HTML.replace("<!doctype html>", "")).contains("start")
        );
        assert!(refused(|r, _| r.findings[0].evidence = "p&ss-word".into()).contains("secret"));
    }

    #[test]
    fn static_html_problems_is_the_report_check() {
        assert_eq!(static_html_problems(HTML), Vec::<String>::new());
        let problems = static_html_problems(&HTML.replace("<h1>", "<script>x</script><h1>"));
        assert!(
            problems.iter().any(|p| p.contains("script")),
            "{problems:?}"
        );
        assert_ne!(
            static_html_problems("<p>no doctype</p>"),
            Vec::<String>::new()
        );
    }
}
