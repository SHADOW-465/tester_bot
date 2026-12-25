//! Tests for the fallback report, named after docs/specs/qa-runner-fallback-report.md.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use qa_core::doc::Requirement;
use qa_core::secrets::has_known_secret;
use qa_core::types::{Banner, RunRecord, RunState};
use qa_core::verify::{DISCLAIMER, static_html_problems};
use qa_runner::report::{FALLBACK_BANNER, fallback_report};
use serde_json::{Value, json};

fn verdict(id: &str, status: &str, severity: Value, rule: &str, evidence: &str) -> Value {
    json!({"case_id": id, "status": status, "severity": severity, "rule_id": rule,
           "evidence": evidence})
}

/// A realistic finished run at L3.
fn sample() -> RunRecord {
    let blocked = |host: &str, layer: &str| {
        json!({"host": host, "url": format!("https://{host}/x"), "method": "GET",
               "layer": layer, "reason": "not listed"})
    };
    serde_json::from_value(json!({
        "run_id": "20261225-143012",
        "doc_hash": "ab12cd34ef56",
        "state": "completed",
        "profile": {"app_types": ["saas"], "factors": ["login", "file_upload"], "score": 7,
                    "tier": "L3"},
        "verdicts": [
            verdict("FT-LOGIN-01", "pass", Value::Null, "FR-01", "Logged in"),
            verdict("ST-HDR-01", "fail", "low".into(), "HDR-03", "No Referrer-Policy header"),
            verdict("ST-AUTH-01", "fail", "high".into(), "SR-01", "Session cookie lacks HttpOnly"),
            verdict("ST-XSS-01", "fail", "critical".into(), "SR-02", "Marker rendered as <b>"),
            verdict("FT-NOTE-01", "needs_review", "medium".into(), "FR-02", "Layout shifted"),
            verdict("FT-NOTE-02", "known", "low".into(), "FR-03", "Known bug BUG-12"),
            verdict("CHK-LNK-01", "skipped", Value::Null, "LNK-01", ""),
        ],
        "blocked_hosts": [
            blocked("fonts.googleapis.com", "filter"),
            blocked("fonts.googleapis.com", "filter"),
            blocked("cdn.evil.test", "proxy"),
        ],
        "pages_crawled": 6,
        "doc_coverage_incomplete": false, "custom_roles": false, "custom_rules": false,
    }))
    .unwrap()
}

fn reqs() -> Vec<Requirement> {
    serde_json::from_value(json!([
        {"id": "FR-01", "kind": "FR", "priority": "P0", "text": "A user can log in"},
        {"id": "SR-01", "kind": "SR", "priority": "P0", "text": "Sessions are safe"},
        {"id": "DR-01", "kind": "DR", "priority": "P2", "text": "Notes keep their order"},
    ]))
    .unwrap()
}

/// What a reader sees: no style block, no tags, whitespace collapsed.
fn shown(html: &str) -> String {
    let body = html.split("</style>").nth(1).unwrap_or(html);
    let mut text = String::new();
    let mut in_tag = false;
    for c in body.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn c1_1_one_html_file_starting_with_doctype() {
    let html = fallback_report(&sample(), &reqs());
    assert!(html.starts_with("<!doctype html>"), "{html}");
    assert_eq!(html.matches("<html").count(), 1);
    assert!(html.trim_end().ends_with("</html>"));
}

#[test]
fn c1_2_fallback_banner_and_every_active_banner() {
    type Activate = fn(&mut RunRecord);
    let set: [(Activate, Banner); 6] = [
        (|run| run.state = RunState::Incomplete, Banner::Incomplete),
        (|run| run.state = RunState::Running, Banner::Incomplete),
        (|run| run.state = RunState::Rejected, Banner::Rejected),
        (|run| run.state = RunState::Failed, Banner::Failed),
        (|run| run.custom_roles = true, Banner::CustomRoles),
        (|run| run.custom_rules = true, Banner::CustomRules),
    ];
    let plain = shown(&fallback_report(&sample(), &reqs()));
    assert!(plain.contains(FALLBACK_BANNER), "{plain}");
    for (_, banner) in &set {
        assert!(!plain.contains(banner.text()), "{banner:?} shown when off");
    }
    for (activate, banner) in set {
        let mut run = sample();
        activate(&mut run);
        let text = shown(&fallback_report(&run, &reqs()));
        assert!(text.contains(FALLBACK_BANNER), "{banner:?}");
        assert!(text.contains(banner.text()), "{banner:?}: {text}");
        assert_eq!(
            static_html_problems(&fallback_report(&run, &reqs())),
            Vec::<String>::new()
        );
    }

    // DOC COVERAGE INCOMPLETE alone must not read as INCOMPLETE, and both can show.
    let mut run = sample();
    run.doc_coverage_incomplete = true;
    let text = shown(&fallback_report(&run, &reqs()));
    assert!(text.contains("DOC COVERAGE INCOMPLETE"));
    assert!(
        !text
            .replace("DOC COVERAGE INCOMPLETE", "")
            .contains("INCOMPLETE")
    );
    run.state = RunState::Incomplete;
    let text = shown(&fallback_report(&run, &reqs()));
    assert!(text.contains("DOC COVERAGE INCOMPLETE"));
    assert!(
        text.replace("DOC COVERAGE INCOMPLETE", "")
            .contains("INCOMPLETE")
    );
}

#[test]
fn c1_3_sections_in_order() {
    let html = fallback_report(&sample(), &reqs());
    let marks = [
        "<header>",
        FALLBACK_BANNER,
        "id=\"summary\"",
        "id=\"profile\"",
        "id=\"coverage\"",
        "id=\"fix\"",
        "id=\"review\"",
        "id=\"known\"",
        "id=\"blocked\"",
        DISCLAIMER,
        "id=\"run\"",
    ];
    let at: Vec<usize> = marks
        .iter()
        .map(|mark| html.find(mark).unwrap_or_else(|| panic!("no {mark}")))
        .collect();
    assert!(at.windows(2).all(|w| w[0] < w[1]), "{at:?}");

    let text = shown(&html);
    // Summary: the outcome and the counts.
    assert!(text.contains("Outcome: Failed."), "{text}");
    assert!(
        text.contains("2 findings at medium severity or above"),
        "{text}"
    );
    assert!(text.contains("pass fail known needs review blocked skipped 1 3 1 1 0 1"));
    assert!(
        text.contains("critical high medium low info 1 1 1 2 0"),
        "{text}"
    );
    assert!(text.contains("6 pages crawled, 7 cases checked, 3 requests blocked"));
    // Profile.
    assert!(text.contains("App types saas"));
    assert!(text.contains("Risk factors login, file upload"));
    assert!(text.contains("Risk score 7"));
    assert!(text.contains("Tier L3"));
    // Coverage: each requirement with the cases that cite it.
    assert!(text.contains("FR-01 A user can log in P0 FT-LOGIN-01: pass"));
    assert!(text.contains("SR-01 Sessions are safe P0 ST-AUTH-01: fail"));
    assert!(text.contains("DR-01 Notes keep their order P2 not tested"));
    // Each finding is in its own section.
    let section = |id: &str| {
        let start = html.find(&format!("id=\"{id}\"")).unwrap();
        let end = start + html[start..].find("</section>").unwrap();
        shown(&html[start..end])
    };
    assert!(section("fix").contains("ST-AUTH-01") && !section("fix").contains("FT-NOTE"));
    assert!(section("review").contains("FT-NOTE-01"));
    assert!(section("known").contains("FT-NOTE-02") && !section("known").contains("ST-"));
    // A skipped case is not a finding.
    assert!(!text.contains("CHK-LNK-01"));
    // Blocked hosts counted per host, layer and reason.
    assert!(section("blocked").contains("fonts.googleapis.com filter not listed 2"));
    assert!(section("blocked").contains("cdn.evil.test proxy not listed 1"));
    // The disclaimer word for word, and the run's IDs.
    assert!(text.contains(DISCLAIMER));
    assert!(section("run").contains("Run ID 20261225-143012"));
    assert!(section("run").contains("Document hash ab12cd34ef56"));
}

#[test]
fn c1_3_a_clean_run_passes_and_empty_sections_say_so() {
    let mut run = sample();
    run.verdicts.retain(|v| v.case_id.as_str() == "FT-LOGIN-01");
    run.blocked_hosts.clear();
    let html = fallback_report(&run, &[]);
    let text = shown(&html);
    assert!(text.contains("Outcome: Passed."), "{text}");
    assert!(text.contains("Findings to fix None."));
    assert!(text.contains("The guard blocked nothing."));
    assert!(text.contains("The test document lists no requirements."));
    assert_eq!(static_html_problems(&html), Vec::<String>::new());
}

#[test]
fn c1_4_failures_most_severe_first_with_their_effect() {
    let html = fallback_report(&sample(), &reqs());
    let fix = &html[html.find("id=\"fix\"").unwrap()..html.find("id=\"review\"").unwrap()];
    let order: Vec<usize> = ["ST-XSS-01", "ST-AUTH-01", "ST-HDR-01"]
        .iter()
        .map(|id| fix.find(id).unwrap())
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");

    let text = shown(fix);
    assert!(text.contains(
        "ST-AUTH-01 Rule SR-01 Severity high Effect Fails the run at tier L3 \
         Session cookie lacks HttpOnly"
    ));
    // Low is under L3's medium threshold, so it only warns.
    assert!(text.contains(
        "ST-HDR-01 Rule HDR-03 Severity low Effect Warning only: below the tier L3 limit \
         No Referrer-Policy header"
    ));

    // An unrated failure fails at every tier and sorts with the critical ones.
    let mut run = sample();
    run.profile.tier = qa_core::types::Tier::L1;
    run.verdicts[1].severity = None;
    let html = fallback_report(&run, &reqs());
    let fix = shown(&html[html.find("id=\"fix\"").unwrap()..]);
    assert!(
        fix.contains(
            "Findings to fix Most severe first. \
             ST-HDR-01 Rule HDR-03 Severity unrated Effect Fails the run at tier L1"
        ),
        "{fix}"
    );
    assert!(fix.contains("ST-AUTH-01 Rule SR-01 Severity high Effect Warning only"));
}

#[test]
fn c2_1_every_value_is_escaped() {
    let mut run = sample();
    let script = "<script>alert('x')</script>&\"";
    run.run_id = script.into();
    run.doc_hash = script.into();
    run.verdicts[1].evidence = script.into();
    run.verdicts[1].rule_id = Some(script.into());
    run.blocked_hosts[0].host = format!("{script}.test");
    run.blocked_hosts[0].layer = script.into();
    run.blocked_hosts[0].reason = script.into();
    let mut reqs = reqs();
    reqs[0].id = script.into();
    reqs[0].text = script.into();

    let html = fallback_report(&run, &reqs);
    assert!(!html.contains("<script"), "{html}");
    assert!(!html.contains("alert('x')"));
    let escaped = "&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt;&amp;&quot;";
    // Title, header, two fields in the findings, three in the blocked table, two in coverage,
    // and two in the run details.
    assert_eq!(html.matches(escaped).count(), 11, "{html}");
    assert!(html.contains(&format!("{escaped}.test")));
    assert_eq!(static_html_problems(&html), Vec::<String>::new());
}

#[test]
fn c2_2_passes_the_static_html_check() {
    let html = fallback_report(&sample(), &reqs());
    assert_eq!(static_html_problems(&html), Vec::<String>::new());
    assert_eq!(html.matches("<style").count(), 1, "all CSS in one block");
    for banned in [
        "http:", "https:", "url(", "@import", "<link", "<form", "<a ",
    ] {
        assert!(!html.contains(banned), "{banned}");
    }
}

#[test]
fn c2_3_never_contains_a_secret() {
    let mut run = sample();
    let key = "sk-abcdefghijklmnop1234";
    run.verdicts[1].evidence = format!("Found key={key} in the page source");
    run.verdicts[2].evidence = "-----BEGIN RSA PRIVATE KEY----- in /backup".into();
    run.blocked_hosts[0].reason = "url postgres://admin:hunter2@db.test/app".into();
    let mut reqs = reqs();
    reqs[0].text = "Token gsk_abcdefghijklmnop1234 works".into();

    let html = fallback_report(&run, &reqs);
    assert!(!has_known_secret(&html), "{html}");
    for secret in [key, "hunter2", "PRIVATE KEY", "gsk_"] {
        assert!(!html.contains(secret), "{secret}");
    }
    // The rest of the evidence stays, so the finding still makes sense.
    assert!(html.contains("Found [hidden] in the page source"), "{html}");
    assert!(html.contains("Token [hidden] works"));
}

#[test]
fn c3_1_plain_readable_light_and_dark() {
    let html = fallback_report(&sample(), &reqs());
    assert!(html.contains("font:16px/1.55 system-ui"));
    assert!(html.contains("max-width:72ch"));
    assert!(html.contains("color-scheme:light dark"));
    assert!(html.contains("@media (prefers-color-scheme:dark)"));
    // The outcome line comes before any section, and says it in words, not only in color.
    let outcome = html
        .find("class=\"outcome fail\"><strong>Outcome: Failed.")
        .unwrap();
    assert!(outcome < html.find("<h2>").unwrap());
    assert!(!html.contains("<img") && !html.contains("<svg"));
    // Sentence-case headings, no emoji.
    for heading in [
        "Summary",
        "Profile",
        "Requirement coverage",
        "Findings to fix",
    ] {
        assert!(html.contains(&format!("<h2>{heading}</h2>")), "{heading}");
    }
    assert!(html.is_ascii(), "plain ASCII, so no emoji");
}

#[test]
fn c3_2_prints_well() {
    let html = fallback_report(&sample(), &reqs());
    assert!(html.contains("@media print"));
    for bad in [
        "height:",
        "overflow:hidden",
        "overflow:auto",
        "position:fixed",
    ] {
        assert!(!html.contains(bad), "{bad}");
    }
}
