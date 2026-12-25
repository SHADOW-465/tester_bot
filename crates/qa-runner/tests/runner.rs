//! The runner end to end: real Node, real Chromium, a local fixture site and an outside host
//! that must never be reached. Needs `npm ci` and `npx playwright-core install chromium`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use qa_core::types::{FunctionalCase, RunMode, SecurityCase, Tier};
use qa_guard::Guard;
use qa_rules::Outcome;
use qa_runner::{CrawlLimits, Sidecar, SidecarOptions, crawl, fixed_checks, run_cases};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

const EMAIL: &str = "owner@example.test";
const PASSWORD: &str = "correct-horse-7";

/// A request the fixture saw: method and path.
type Log = Arc<Mutex<Vec<String>>>;

struct Site {
    url: Url,
    log: Log,
    outside_port: u16,
    outside_log: Log,
}

impl Site {
    fn hits(&self, line: &str) -> usize {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.as_str() == line)
            .count()
    }
}

async fn read_request(stream: &mut TcpStream) -> (String, String, String) {
    let mut data = Vec::new();
    let mut buf = [0_u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break data.len();
        }
        data.extend_from_slice(&buf[..n]);
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&data[..head_end.min(data.len())]).into_owned();
    let length: usize = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|v| v.trim().parse().unwrap_or(0))
        })
        .unwrap_or(0);
    while data.len() < head_end + length {
        let n = stream.read(&mut buf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
    }
    let body = String::from_utf8_lossy(&data[head_end.min(data.len())..]).into_owned();
    let request_line = head.lines().next().unwrap_or_default().to_owned();
    (request_line, head, body)
}

fn reply(status: &str, headers: &[(&str, &str)], body: &str) -> String {
    let mut text = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        let _ = write!(text, "{name}: {value}\r\n");
    }
    text.push_str("\r\n");
    text.push_str(body);
    text
}

const HTML: (&str, &str) = ("Content-Type", "text/html; charset=utf-8");

fn page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><title>{title}</title></head><body>{body}</body></html>"
    )
}

async fn serve(stream: &mut TcpStream, log: &Log, outside_port: u16) {
    let (request_line, head, body) = read_request(stream).await;
    let mut parts = request_line.split(' ');
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    log.lock().unwrap().push(format!("{method} {path}"));
    let logged_in = head.to_ascii_lowercase().contains("session=s3cr3t-value");
    let response = match (method.as_str(), path.as_str()) {
        ("GET", "/") => {
            let body = format!(
                "<h1>Home</h1><a href=\"/about\">About</a> <a href=\"/login\">Log in</a> <a href=\"/logout\">Log out</a>\
                 <img src=\"/missing.png\" alt=\"A missing picture\">\
                 <script src=\"http://127.0.0.1:{outside_port}/track.js\"></script><script>console.error('boom on home')</script>"
            );
            reply(
                "200 OK",
                &[HTML, ("Set-Cookie", "theme=dark; Path=/")],
                &page("Home", &body),
            )
        }
        ("GET", "/about") => reply(
            "200 OK",
            &[HTML],
            &page("About", "<h1>About</h1><a href=\"/\">Home</a>"),
        ),
        ("GET", "/login") => reply(
            "200 OK",
            &[HTML],
            &page(
                "Log in",
                "<h1>Log in</h1><form method=\"post\" action=\"/login\">\
                 <label>Email <input name=\"email\" type=\"email\"></label>\
                 <label>Password <input name=\"password\" type=\"password\"></label>\
                 <button type=\"submit\">Log in</button></form>",
            ),
        ),
        ("POST", "/login") => {
            let ok = body.contains("email=owner%40example.test")
                && body.contains(&format!("password={PASSWORD}"));
            if ok {
                reply(
                    "302 Found",
                    &[
                        ("Location", "/dashboard"),
                        (
                            "Set-Cookie",
                            "session=s3cr3t-value; HttpOnly; SameSite=Lax; Path=/",
                        ),
                    ],
                    "",
                )
            } else {
                reply(
                    "200 OK",
                    &[HTML],
                    &page("Log in", "<p>Invalid email or password</p>"),
                )
            }
        }
        ("GET", "/dashboard") if logged_in => {
            reply("200 OK", &[HTML], &page("Dashboard", "<h1>Dashboard</h1>"))
        }
        ("GET", "/dashboard") => reply("302 Found", &[("Location", "/login")], ""),
        ("GET", "/.env") => reply(
            "200 OK",
            &[("Content-Type", "text/plain")],
            "DB_PASSWORD=hunter2\n",
        ),
        _ => reply(
            "404 Not Found",
            &[("Content-Type", "text/plain")],
            "not found",
        ),
    };
    let _ = stream.write_all(response.as_bytes()).await;
}

async fn start_site() -> Site {
    let outside = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let outside_port = outside.local_addr().unwrap().port();
    let outside_log = Log::default();
    let seen = outside_log.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = outside.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let (request_line, _, _) = read_request(&mut stream).await;
                seen.lock().unwrap().push(request_line);
                let _ = stream
                    .write_all(reply("200 OK", &[], "outside").as_bytes())
                    .await;
            });
        }
    });

    let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = site.local_addr().unwrap().port();
    let log = Log::default();
    let seen = log.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = site.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move { serve(&mut stream, &seen, outside_port).await });
        }
    });
    Site {
        url: Url::parse(&format!("http://localhost:{port}/")).unwrap(),
        log,
        outside_port,
        outside_log,
    }
}

fn guard(site: &Site) -> Guard {
    Guard::new(&site.url, RunMode::Full, &[], 500).unwrap()
}

async fn sidecar(site: &Site, guard: &Guard) -> Sidecar {
    Sidecar::start(guard.clone(), &site.url, &SidecarOptions::from_repo())
        .await
        .expect("Node and Chromium are installed (npm ci; npx playwright-core install chromium)")
}

fn limits() -> CrawlLimits {
    CrawlLimits {
        max_pages: 10,
        max_time: Duration::from_secs(90),
    }
}

fn env(name: &str) -> Option<String> {
    let vars = HashMap::from([("QA_TEST_EMAIL", EMAIL), ("QA_TEST_PASS", PASSWORD)]);
    vars.get(name).map(|v| (*v).to_owned())
}

fn functional_login() -> FunctionalCase {
    serde_json::from_value(json!({
        "id": "FT-LOGIN-01", "agent": "functional", "source": "LOGIN-01", "priority": "P0", "mode": "full",
        "steps": [
            { "step": "goto", "target": "/login" },
            { "step": "fill", "target": "label=Email", "value": "${QA_TEST_EMAIL}" },
            { "step": "fill", "target": "label=Password", "value": "${QA_TEST_PASS}" },
            { "step": "click", "target": "role=button[name='Log in']" },
            { "step": "assert_url", "value": "/dashboard" },
            { "step": "assert_text", "value": "Dashboard" }
        ]
    }))
    .unwrap()
}

fn security(id: &str, steps: &serde_json::Value) -> SecurityCase {
    serde_json::from_value(json!({
        "id": id, "agent": "security", "source": "AUTH-01", "priority": "P0", "mode": "both", "steps": steps
    }))
    .unwrap()
}

#[tokio::test]
async fn c2_1_functional_first_then_the_saved_login_for_security() {
    let site = start_site().await;
    let guard = guard(&site);
    let sidecar = sidecar(&site, &guard).await;
    let functional = [functional_login()];
    let security = [
        security(
            "ST-SESSION-01",
            &json!([
                { "step": "goto", "target": "/dashboard", "auth": "session" },
                { "step": "assert_status", "expected": [200] },
                { "step": "check_cookie", "name": "*session*", "http_only": true, "same_site": ["Lax", "Strict"] }
            ]),
        ),
        security(
            "ST-AUTH-01",
            &json!([
                { "step": "request", "method": "GET", "target": "/dashboard", "auth": "none" },
                { "step": "assert_status", "expected": [302, 303, 401, 403] }
            ]),
        ),
        security(
            "ST-HDR-01",
            &json!([
                { "step": "request", "method": "GET", "target": "/", "auth": "none" },
                { "step": "check_header", "name": "content-security-policy", "must_exist": true }
            ]),
        ),
    ];
    let findings = run_cases(&sidecar, &functional, &security, RunMode::Full, &env).await;
    let outcomes: Vec<(&str, Outcome)> = findings
        .iter()
        .map(|f| (f.case_id.as_str(), f.outcome))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("FT-LOGIN-01", Outcome::Passed),
            ("ST-SESSION-01", Outcome::Passed),
            ("ST-AUTH-01", Outcome::Passed),
            ("ST-HDR-01", Outcome::Failed),
        ],
        "{findings:#?}"
    );
    assert!(
        findings[3]
            .evidence
            .contains("content-security-policy is missing"),
        "{}",
        findings[3].evidence
    );
    let everything = format!("{findings:?}");
    assert!(
        !everything.contains(PASSWORD) && !everything.contains("s3cr3t-value"),
        "a secret leaked: {everything}"
    );
    assert_eq!(site.hits("POST /login"), 1);
    assert!(
        sidecar.close().await,
        "the sidecar kept running after close"
    );
}

#[tokio::test]
async fn c1_2_outside_hosts_are_refused_and_never_reached() {
    let site = start_site().await;
    let guard = guard(&site);
    let sidecar = sidecar(&site, &guard).await;
    let result = crawl(&sidecar, &site.url, limits()).await.unwrap();
    let blocked_step = run_cases(
        &sidecar,
        &[serde_json::from_value(json!({
            "id": "FT-OUT-01", "agent": "functional", "source": "LNK-01", "priority": "P2", "mode": "both",
            "steps": [
                { "step": "goto", "target": format!("http://127.0.0.1:{}/page", site.outside_port) },
                { "step": "assert_text", "value": "outside" }
            ]
        }))
        .unwrap()],
        &[],
        RunMode::Full,
        &env,
    )
    .await;
    assert!(sidecar.close().await);

    assert!(
        site.outside_log.lock().unwrap().is_empty(),
        "the outside host was reached: {:?}",
        site.outside_log.lock().unwrap()
    );
    let outside = format!("127.0.0.1:{}", site.outside_port);
    assert!(
        guard
            .blocked()
            .iter()
            .any(|b| b.host == outside && b.layer == "filter"),
        "{:?}",
        guard.blocked()
    );
    assert_eq!(
        blocked_step[0].outcome,
        Outcome::Blocked,
        "{:?}",
        blocked_step[0]
    );

    let urls: Vec<&str> = result.pages.iter().map(|p| p.url.as_str()).collect();
    for path in ["", "about", "login"] {
        assert!(
            urls.contains(&site.url.join(path).unwrap().as_str()),
            "{path} not crawled: {urls:?}"
        );
    }
    assert_eq!(
        site.hits("GET /logout"),
        0,
        "the crawler followed a logout link"
    );
    assert!(result.complete);
    let signals = &result.observed.signals;
    assert!(
        signals.contains(&qa_rules::Signal::LoginForm),
        "{signals:?}"
    );
    assert!(
        signals.contains(&qa_rules::Signal::ThirdPartyScripts),
        "{signals:?}"
    );
    assert!(
        result.observed.hosts.contains("127.0.0.1"),
        "refused hosts still count for the profile"
    );
}

#[tokio::test]
async fn c4_1_fixed_checks_find_the_known_flaws() {
    let site = start_site().await;
    let guard = guard(&site);
    let sidecar = sidecar(&site, &guard).await;
    let result = crawl(&sidecar, &site.url, limits()).await.unwrap();
    let _ = run_cases(&sidecar, &[functional_login()], &[], RunMode::Full, &env).await;
    let findings = fixed_checks(&sidecar, &site.url, &result, Tier::L2).await;
    assert!(sidecar.close().await);

    let outcome = |rule: &str| {
        findings
            .iter()
            .find(|f| f.rule_id.as_deref() == Some(rule))
            .unwrap_or_else(|| panic!("no {rule} in {findings:#?}"))
            .outcome
    };
    for (rule, expected) in [
        ("HDR-01", Outcome::Failed),
        ("HDR-02", Outcome::Skipped),
        ("EXP-01", Outcome::Failed),
        ("CK-01", Outcome::Passed),
        ("TLS-01", Outcome::Skipped),
        ("MIX-01", Outcome::Skipped),
        ("LNK-01", Outcome::Failed),
        ("CON-01", Outcome::Failed),
        ("A11Y-01", Outcome::Passed),
    ] {
        assert_eq!(outcome(rule), expected, "{rule}: {findings:#?}");
    }
    let text = format!("{findings:?}");
    assert!(
        !text.contains("hunter2"),
        "the exposed file's contents were kept"
    );
    let ids: std::collections::BTreeSet<&str> =
        findings.iter().map(|f| f.case_id.as_str()).collect();
    assert_eq!(ids.len(), findings.len(), "case IDs repeat");
}
