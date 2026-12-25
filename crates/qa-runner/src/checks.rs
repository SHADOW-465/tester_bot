//! Fixed checks: the same for every app, run and decided by code.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use qa_core::types::{CaseId, Tier};
use qa_rules::{Finding, Outcome};
use url::Url;

use crate::crawl::{CrawlResult, is_session_cookie};
use crate::sidecar::{CookieFacts, PageVisit, Sidecar};

/// Paths that must never be readable, with what the real file starts with or contains.
const EXPOSED: [(&str, Option<&str>); 8] = [
    ("/.env", Some("env")),
    ("/.git/config", Some("[core]")),
    ("/.git/HEAD", Some("ref:")),
    ("/.htpasswd", None),
    ("/backup.zip", None),
    ("/db.sqlite", None),
    ("/phpinfo.php", None),
    ("/server-status", None),
];

/// The axe rules behind `A11Y-01`: labels and text alternatives.
const A11Y_RULES: [&str; 8] = [
    "label",
    "image-alt",
    "input-image-alt",
    "select-name",
    "area-alt",
    "object-alt",
    "svg-img-alt",
    "role-img-alt",
];

/// Pages checked with axe.
const A11Y_PAGES: usize = 3;

/// Most items listed in one finding's evidence.
const LISTED: usize = 10;

#[expect(
    clippy::expect_used,
    reason = "rule IDs are constants, so the case ID is always valid"
)]
fn finding(rule: &str, outcome: Outcome, evidence: impl Into<String>) -> Finding {
    Finding {
        case_id: CaseId::try_from(format!("CHK-{rule}")).expect("a valid case ID"),
        rule_id: Some(rule.to_owned()),
        requirement: None,
        outcome,
        evidence: evidence.into(),
    }
}

fn listed(items: &[String]) -> String {
    let mut text = items
        .iter()
        .take(LISTED)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if items.len() > LISTED {
        let _ = write!(text, "; and {} more", items.len() - LISTED);
    }
    text
}

/// Runs every fixed check. Call it after [`crate::cases::run_cases`], so `CK-01` also sees the
/// logged-in cookies.
pub async fn fixed_checks(
    sidecar: &Sidecar,
    start: &Url,
    crawl: &CrawlResult,
    tier: Tier,
) -> Vec<Finding> {
    let https = start.scheme() == "https";
    let mut findings = match crawl.visits.first() {
        Some(home) if home.status != 0 => header_checks(home, https, tier),
        _ => (1..=6)
            .map(|n| {
                finding(
                    &format!("HDR-0{n}"),
                    Outcome::Skipped,
                    "The start page did not load.",
                )
            })
            .collect(),
    };
    let mut cookies: Vec<CookieFacts> = crawl
        .visits
        .iter()
        .flat_map(|v| v.cookies.clone())
        .collect();
    // Without the logged-in cookies, CK-01 still checks the ones the crawl saw.
    cookies.extend(sidecar.state_cookies().await.unwrap_or_default());
    findings.push(cookie_check(&cookies, https));
    findings.push(exposed_files(sidecar, start).await);
    findings.push(tls_redirect(sidecar, start).await);
    findings.push(mixed_content(&crawl.visits, https));
    findings.push(broken_links(&crawl.visits));
    findings.push(console_errors(&crawl.visits));
    findings.push(accessibility(sidecar, &crawl.visits).await);
    findings
}

/// `HDR-01..06` on the start page's response.
#[must_use]
pub fn header_checks(home: &PageVisit, https: bool, tier: Tier) -> Vec<Finding> {
    let header = |name: &str| home.headers.get(name).map(String::as_str);
    let csp = header("content-security-policy")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let check = |rule: &str, ok: bool, what: &str| {
        if ok {
            finding(
                rule,
                Outcome::Passed,
                format!("{what} is set on {}.", home.url),
            )
        } else {
            finding(
                rule,
                Outcome::Failed,
                format!("The response to {} has no {what}.", home.url),
            )
        }
    };
    let mut findings = Vec::new();
    if csp.is_empty() {
        findings.push(check("HDR-01", false, "Content-Security-Policy"));
    } else if tier == Tier::L3 && csp.contains("'unsafe-inline'") {
        let evidence = format!(
            "The Content-Security-Policy on {} allows 'unsafe-inline', which L3 forbids.",
            home.url
        );
        findings.push(finding("HDR-01", Outcome::Failed, evidence));
    } else {
        findings.push(check("HDR-01", true, "Content-Security-Policy"));
    }
    if https {
        findings.push(check(
            "HDR-02",
            header("strict-transport-security").is_some(),
            "Strict-Transport-Security",
        ));
    } else {
        findings.push(finding(
            "HDR-02",
            Outcome::Skipped,
            "Strict-Transport-Security applies to HTTPS sites only.",
        ));
    }
    let nosniff = header("x-content-type-options")
        .is_some_and(|v| v.to_ascii_lowercase().contains("nosniff"));
    findings.push(check("HDR-03", nosniff, "X-Content-Type-Options: nosniff"));
    let framing = csp.contains("frame-ancestors") || header("x-frame-options").is_some();
    findings.push(check(
        "HDR-04",
        framing,
        "frame-ancestors (or X-Frame-Options)",
    ));
    findings.push(check(
        "HDR-05",
        header("referrer-policy").is_some(),
        "Referrer-Policy",
    ));
    findings.push(check(
        "HDR-06",
        header("permissions-policy").is_some(),
        "Permissions-Policy",
    ));
    findings
}

/// `CK-01` on every session-like cookie. Values are never read.
#[must_use]
pub fn cookie_check(cookies: &[CookieFacts], https: bool) -> Finding {
    let mut checked = BTreeSet::new();
    let mut problems = Vec::new();
    for cookie in cookies.iter().filter(|c| is_session_cookie(&c.name)) {
        if !checked.insert((cookie.name.clone(), cookie.domain.clone())) {
            continue;
        }
        let mut missing = Vec::new();
        if !cookie.http_only {
            missing.push("HttpOnly");
        }
        if https && !cookie.secure {
            missing.push("Secure");
        }
        if cookie.same_site.eq_ignore_ascii_case("none") {
            missing.push("SameSite=Lax or Strict");
        }
        if !missing.is_empty() {
            problems.push(format!(
                "cookie \"{}\" lacks {}",
                cookie.name,
                missing.join(", ")
            ));
        }
    }
    if checked.is_empty() {
        finding("CK-01", Outcome::Skipped, "No session cookie was seen.")
    } else if problems.is_empty() {
        finding(
            "CK-01",
            Outcome::Passed,
            format!("{} session cookie(s) have the right flags.", checked.len()),
        )
    } else {
        finding("CK-01", Outcome::Failed, listed(&problems))
    }
}

/// `EXP-01`: each path once, logged out, never following redirects. Bodies are checked, then dropped.
async fn exposed_files(sidecar: &Sidecar, start: &Url) -> Finding {
    let mut exposed = Vec::new();
    let mut possible = Vec::new();
    for (path, signature) in EXPOSED {
        let Ok(url) = start.join(path) else {
            continue;
        };
        let Ok(response) = sidecar.fetch("GET", url.as_str()).await else {
            return finding(
                "EXP-01",
                Outcome::NeedsReview,
                "The browser could not check the exposed files.",
            );
        };
        let content_type = response
            .headers
            .get("content-type")
            .map_or("", String::as_str);
        if response.refused || response.status != 200 || content_type.contains("html") {
            continue;
        }
        match signature {
            Some(signature) if looks_like(signature, &response.body) => {
                exposed.push(format!("{path} is readable"));
            }
            Some(_) => {}
            None => possible.push(format!("{path} returned 200 ({content_type})")),
        }
    }
    if !exposed.is_empty() {
        finding(
            "EXP-01",
            Outcome::Failed,
            format!("{}. The contents were not saved.", listed(&exposed)),
        )
    } else if !possible.is_empty() {
        finding(
            "EXP-01",
            Outcome::NeedsReview,
            format!("{}. The contents were not inspected.", listed(&possible)),
        )
    } else {
        finding(
            "EXP-01",
            Outcome::Passed,
            format!(
                "None of the {} sensitive paths could be read.",
                EXPOSED.len()
            ),
        )
    }
}

fn looks_like(signature: &str, body: &str) -> bool {
    match signature {
        // A line like `NAME=value`.
        "env" => body.lines().any(|line| {
            line.split_once('=').is_some_and(|(name, _)| {
                let name = name.trim();
                name.starts_with(|c: char| c.is_ascii_uppercase())
                    && name
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            })
        }),
        "ref:" => body.starts_with("ref:"),
        other => body.contains(other),
    }
}

/// `TLS-01`: an HTTPS site's `http://` address must redirect to `https://`.
async fn tls_redirect(sidecar: &Sidecar, start: &Url) -> Finding {
    if start.scheme() != "https" {
        return finding("TLS-01", Outcome::Skipped, "The site is not on HTTPS.");
    }
    let host = start.host_str().unwrap_or_default();
    let url = format!("http://{host}/");
    match sidecar.fetch("GET", &url).await {
        Err(error) => finding(
            "TLS-01",
            Outcome::NeedsReview,
            format!("{url} could not be checked: {error}"),
        ),
        Ok(response) if response.refused => finding(
            "TLS-01",
            Outcome::Skipped,
            format!("{host}:80 is not in the allowed hosts, so {url} was not checked."),
        ),
        Ok(response) => {
            let location = response.headers.get("location").map_or("", String::as_str);
            if (300..400).contains(&response.status) && location.starts_with("https://") {
                finding(
                    "TLS-01",
                    Outcome::Passed,
                    format!("{url} redirects to {location}."),
                )
            } else {
                finding(
                    "TLS-01",
                    Outcome::Failed,
                    format!(
                        "{url} returned {} without redirecting to HTTPS.",
                        response.status
                    ),
                )
            }
        }
    }
}

/// `MIX-01`: nothing loaded over plain HTTP by an HTTPS page.
#[must_use]
pub fn mixed_content(visits: &[PageVisit], https: bool) -> Finding {
    if !https {
        return finding("MIX-01", Outcome::Skipped, "The site is not on HTTPS.");
    }
    let mixed: Vec<String> = visits
        .iter()
        .flat_map(|v| {
            v.requests
                .iter()
                .filter(|r| r.url.starts_with("http://"))
                .map(move |r| format!("{} loads {}", v.url, r.url))
        })
        .collect();
    if mixed.is_empty() {
        finding(
            "MIX-01",
            Outcome::Passed,
            "No page loads anything over plain HTTP.",
        )
    } else {
        finding("MIX-01", Outcome::Failed, listed(&mixed))
    }
}

/// `LNK-01`: pages and resources that fail. Requests the guard refused don't count.
#[must_use]
pub fn broken_links(visits: &[PageVisit]) -> Finding {
    let mut broken = Vec::new();
    for visit in visits {
        if visit.status == 0 || visit.status >= 400 {
            let why = visit
                .error
                .clone()
                .unwrap_or_else(|| format!("status {}", visit.status));
            broken.push(format!("{} ({why})", visit.url));
        }
        for request in visit
            .requests
            .iter()
            .filter(|r| !r.refused && r.kind != "document")
        {
            if let Some(why) = &request.failed {
                broken.push(format!(
                    "{} {} failed on {} ({why})",
                    request.method, request.url, visit.url
                ));
            } else if request.status >= 400 {
                broken.push(format!(
                    "{} {} returned {} on {}",
                    request.method, request.url, request.status, visit.url
                ));
            }
        }
    }
    if broken.is_empty() {
        finding(
            "LNK-01",
            Outcome::Passed,
            format!("All {} pages and their resources loaded.", visits.len()),
        )
    } else {
        finding("LNK-01", Outcome::Failed, listed(&broken))
    }
}

/// `CON-01`: JavaScript console errors on any page.
#[must_use]
pub fn console_errors(visits: &[PageVisit]) -> Finding {
    let errors: Vec<String> = visits
        .iter()
        .flat_map(|v| {
            v.console_errors
                .iter()
                .map(move |e| format!("{}: {e}", v.url))
        })
        .collect();
    if errors.is_empty() {
        finding("CON-01", Outcome::Passed, "No console errors.")
    } else {
        finding("CON-01", Outcome::Failed, listed(&errors))
    }
}

/// `A11Y-01`: labels and text alternatives, with axe, on the first few pages that loaded.
async fn accessibility(sidecar: &Sidecar, visits: &[PageVisit]) -> Finding {
    let mut problems = Vec::new();
    let pages = visits
        .iter()
        .filter(|v| v.html && (200..400).contains(&v.status))
        .take(A11Y_PAGES);
    let mut checked = 0;
    for visit in pages {
        match sidecar.axe(&visit.url).await {
            Ok(violations) => {
                checked += 1;
                for v in violations
                    .iter()
                    .filter(|v| A11Y_RULES.contains(&v.id.as_str()))
                {
                    problems.push(format!(
                        "{}: {} ({} element(s))",
                        visit.url, v.help, v.nodes
                    ));
                }
            }
            Err(error) => {
                return finding(
                    "A11Y-01",
                    Outcome::NeedsReview,
                    format!("axe could not run on {}: {error}", visit.url),
                );
            }
        }
    }
    if checked == 0 {
        finding(
            "A11Y-01",
            Outcome::Skipped,
            "No page loaded, so nothing was checked.",
        )
    } else if problems.is_empty() {
        finding(
            "A11Y-01",
            Outcome::Passed,
            format!("Labels and text alternatives are fine on {checked} page(s)."),
        )
    } else {
        finding("A11Y-01", Outcome::Failed, listed(&problems))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::sidecar::RequestFacts;

    fn page(url: &str, headers: &[(&str, &str)]) -> PageVisit {
        PageVisit {
            url: url.to_owned(),
            final_url: url.to_owned(),
            status: 200,
            error: None,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            html: true,
            links: vec![],
            forms: vec![],
            text: String::new(),
            cookies: vec![],
            requests: vec![],
            console_errors: vec![],
        }
    }

    fn outcomes(findings: &[Finding]) -> Vec<(String, Outcome)> {
        findings
            .iter()
            .map(|f| (f.rule_id.clone().unwrap_or_default(), f.outcome))
            .collect()
    }

    fn cookie(name: &str, http_only: bool, secure: bool, same_site: &str) -> CookieFacts {
        CookieFacts {
            name: name.into(),
            domain: "localhost".into(),
            path: "/".into(),
            http_only,
            secure,
            same_site: same_site.into(),
        }
    }

    #[test]
    fn c4_1_headers() {
        let bare = page("http://localhost:3000/", &[]);
        let got = outcomes(&header_checks(&bare, false, Tier::L1));
        let want = [
            ("HDR-01", Outcome::Failed),
            ("HDR-02", Outcome::Skipped),
            ("HDR-03", Outcome::Failed),
            ("HDR-04", Outcome::Failed),
            ("HDR-05", Outcome::Failed),
            ("HDR-06", Outcome::Failed),
        ]
        .map(|(r, o)| (r.to_owned(), o));
        assert_eq!(got, want);

        let good = page(
            "https://example.com/",
            &[
                (
                    "content-security-policy",
                    "default-src 'self'; frame-ancestors 'none'",
                ),
                ("strict-transport-security", "max-age=63072000"),
                ("x-content-type-options", "NOSNIFF"),
                ("referrer-policy", "no-referrer"),
                ("permissions-policy", "camera=()"),
            ],
        );
        assert!(
            header_checks(&good, true, Tier::L3)
                .iter()
                .all(|f| f.outcome == Outcome::Passed)
        );
        assert_eq!(
            header_checks(&good, false, Tier::L1)[1].outcome,
            Outcome::Skipped
        );

        let inline = page(
            "https://example.com/",
            &[(
                "content-security-policy",
                "script-src 'self' 'unsafe-inline'",
            )],
        );
        assert_eq!(
            header_checks(&inline, true, Tier::L2)[0].outcome,
            Outcome::Passed
        );
        assert_eq!(
            header_checks(&inline, true, Tier::L3)[0].outcome,
            Outcome::Failed,
            "L3 forbids 'unsafe-inline'"
        );
        let framed = page("https://example.com/", &[("x-frame-options", "DENY")]);
        assert_eq!(
            header_checks(&framed, true, Tier::L1)[3].outcome,
            Outcome::Passed
        );
        assert!(
            header_checks(&bare, false, Tier::L1)
                .iter()
                .all(|f| f.case_id.as_str().starts_with("CHK-HDR-0"))
        );
    }

    #[test]
    fn c4_1_cookies() {
        assert_eq!(
            cookie_check(&[cookie("theme", false, false, "None")], true).outcome,
            Outcome::Skipped
        );
        let good = [cookie("session", true, false, "Lax")];
        assert_eq!(cookie_check(&good, false).outcome, Outcome::Passed);
        let https = cookie_check(&good, true);
        assert_eq!(https.outcome, Outcome::Failed);
        assert!(
            https.evidence.contains("lacks Secure"),
            "{}",
            https.evidence
        );
        let bad = cookie_check(
            &[
                cookie("connect.sid", false, true, "None"),
                cookie("connect.sid", false, true, "None"),
            ],
            true,
        );
        assert_eq!(
            bad.evidence,
            "cookie \"connect.sid\" lacks HttpOnly, SameSite=Lax or Strict"
        );
    }

    #[test]
    fn c4_1_exposed_file_signatures() {
        assert!(looks_like("env", "# comment\nDB_PASSWORD=hunter2\n"));
        assert!(!looks_like("env", "<html>not=really</html>"));
        assert!(looks_like(
            "[core]",
            "[core]\n\trepositoryformatversion = 0"
        ));
        assert!(looks_like("ref:", "ref: refs/heads/main"));
        assert!(!looks_like("ref:", "nope"));
    }

    #[test]
    fn c4_1_links_console_and_mixed_content() {
        let mut home = page("https://example.com/", &[]);
        home.console_errors = vec!["boom".into()];
        home.requests = vec![
            RequestFacts {
                url: "http://cdn.example.com/a.js".into(),
                method: "GET".into(),
                kind: "script".into(),
                status: 200,
                content_type: String::new(),
                failed: None,
                refused: false,
            },
            RequestFacts {
                url: "https://example.com/missing.png".into(),
                method: "GET".into(),
                kind: "image".into(),
                status: 404,
                content_type: String::new(),
                failed: None,
                refused: false,
            },
            RequestFacts {
                url: "https://tracker.example/x".into(),
                method: "POST".into(),
                kind: "fetch".into(),
                status: 0,
                content_type: String::new(),
                failed: Some("net::ERR_BLOCKED_BY_CLIENT".into()),
                refused: true,
            },
        ];
        let mut gone = page("https://example.com/old", &[]);
        gone.status = 404;
        let visits = [home, gone];
        let links = broken_links(&visits);
        assert_eq!(links.outcome, Outcome::Failed);
        assert!(
            links.evidence.contains("missing.png returned 404"),
            "{}",
            links.evidence
        );
        assert!(
            links
                .evidence
                .contains("https://example.com/old (status 404)"),
            "{}",
            links.evidence
        );
        assert!(
            !links.evidence.contains("tracker.example"),
            "the guard's own refusals are not broken links"
        );
        assert_eq!(console_errors(&visits).outcome, Outcome::Failed);
        assert_eq!(mixed_content(&visits, true).outcome, Outcome::Failed);
        assert_eq!(mixed_content(&visits, false).outcome, Outcome::Skipped);
        let clean = [page("https://example.com/", &[])];
        assert_eq!(broken_links(&clean).outcome, Outcome::Passed);
        assert_eq!(console_errors(&clean).outcome, Outcome::Passed);
        assert_eq!(mixed_content(&clean, true).outcome, Outcome::Passed);
    }
}
