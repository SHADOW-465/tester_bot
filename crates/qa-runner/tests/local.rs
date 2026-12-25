//! Local checks: lockfiles, a fake OSV server behind a real guard proxy, and gitleaks reports.
//! Nothing here reaches the internet.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::collections::{BTreeSet, HashMap};
use std::convert::Infallible;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use qa_core::types::{AgentKind, RunMode, Severity, Tier};
use qa_guard::{Guard, Proxy};
use qa_rules::{Finding, Outcome, RuleSet, decide};
use qa_runner::local::{
    GITLEAKS_SHA256, OSV_BATCH, Package, check_dependencies, check_secrets, parse_package_lock,
    secret_findings,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use url::Url;

/// A fake OSV API. It records every batch size and every advisory fetched.
#[derive(Default)]
struct Osv {
    /// `name@version` to advisory IDs.
    affected: HashMap<String, Vec<String>>,
    /// Advisory ID to its record.
    records: HashMap<String, Value>,
    batches: Mutex<Vec<usize>>,
    fetched: Mutex<Vec<String>>,
    hits: AtomicUsize,
}

impl Osv {
    fn affects(mut self, package: &str, ids: &[&str]) -> Self {
        self.affected.insert(
            package.to_owned(),
            ids.iter().map(|id| (*id).to_owned()).collect(),
        );
        self
    }

    /// An advisory; `severity` is GitHub's text severity, or `None` for an unrated one.
    fn advisory(mut self, id: &str, severity: Option<&str>) -> Self {
        let mut record = json!({
            "id": id,
            "summary": format!("summary of {id}"),
            "severity": [{ "type": "CVSS_V3", "score": "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H" }],
        });
        if let Some(severity) = severity {
            record["database_specific"] = json!({ "severity": severity, "cwe_ids": ["CWE-1321"] });
        }
        self.records.insert(id.to_owned(), record);
        self
    }

    /// Starts serving on `127.0.0.1` and returns the base URL, `http://localhost:<port>`.
    async fn start(self) -> (Arc<Self>, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://localhost:{}", listener.local_addr().unwrap().port());
        let osv = Arc::new(self);
        let shared = osv.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let osv = shared.clone();
                tokio::spawn(async move {
                    let service = service_fn(move |request| answer(osv.clone(), request));
                    let _ = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        (osv, base)
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

async fn answer(
    osv: Arc<Osv>,
    request: Request<Incoming>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    osv.hits.fetch_add(1, Ordering::SeqCst);
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let body = request.into_body().collect().await.unwrap().to_bytes();
    let reply = if method == Method::POST && path == "/v1/querybatch" {
        let batch: Value = serde_json::from_slice(&body).unwrap();
        let queries = batch["queries"].as_array().unwrap();
        osv.batches.lock().unwrap().push(queries.len());
        let results: Vec<Value> = queries
            .iter()
            .map(|query| {
                assert_eq!(query["package"]["ecosystem"], "npm");
                let key = format!(
                    "{}@{}",
                    query["package"]["name"].as_str().unwrap(),
                    query["version"].as_str().unwrap()
                );
                osv.affected.get(&key).map_or_else(
                    || json!({}),
                    |ids| {
                        let vulns: Vec<Value> = ids
                            .iter()
                            .map(|id| json!({ "id": id, "modified": "2026-12-01T00:00:00Z" }))
                            .collect();
                        json!({ "vulns": vulns })
                    },
                )
            })
            .collect();
        Some(json!({ "results": results }))
    } else if method == Method::GET
        && let Some(id) = path.strip_prefix("/v1/vulns/")
    {
        osv.fetched.lock().unwrap().push(id.to_owned());
        osv.records.get(id).cloned()
    } else {
        None
    };
    let (status, body) = reply.map_or((404, "{}".to_owned()), |json| (200, json.to_string()));
    Ok(Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body)))
        .unwrap())
}

/// A real guard and proxy for a run whose target is `target`.
async fn guard_proxy(target: &str) -> (Guard, Proxy) {
    let guard = Guard::new(&Url::parse(target).unwrap(), RunMode::Full, &[], 10_000).unwrap();
    let proxy = Proxy::start(guard.clone()).await.unwrap();
    (guard, proxy)
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("qa-runner-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A project folder whose `package-lock.json` (version 3) holds `packages`.
fn project(name: &str, packages: &[(String, String)]) -> PathBuf {
    let dir = temp_dir(name);
    let mut entries = serde_json::Map::new();
    entries.insert(String::new(), json!({ "name": "app", "version": "1.0.0" }));
    for (package, version) in packages {
        entries.insert(
            format!("node_modules/{package}"),
            json!({ "version": version }),
        );
    }
    let lock = json!({ "name": "app", "lockfileVersion": 3, "packages": entries });
    fs::write(dir.join("package-lock.json"), lock.to_string()).unwrap();
    dir
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(name, version)| ((*name).to_owned(), (*version).to_owned()))
        .collect()
}

/// Case ID, outcome and evidence of each finding.
fn rows(findings: &[Finding]) -> Vec<(String, Outcome, String)> {
    findings
        .iter()
        .map(|f| (f.case_id.to_string(), f.outcome, f.evidence.clone()))
        .collect()
}

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/local")
        .join(path)
}

/// A port with nothing listening on it.
async fn closed_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap().port()
}

#[test]
fn c1_1_lockfile_versions_1_2_and_3_give_unique_pairs() {
    let expected: BTreeSet<Package> = [
        ("@scope/util", "3.0.0"),
        ("express", "4.17.1"),
        ("left-pad", "1.3.0"),
        ("lodash", "4.17.20"),
        ("lodash", "4.17.21"),
        ("minimist", "1.2.5"),
        ("other", "2.0.0"),
    ]
    .iter()
    .map(|(name, version)| Package {
        name: (*name).to_owned(),
        version: (*version).to_owned(),
    })
    .collect();
    for version in ["v1", "v2", "v3"] {
        let text = fs::read_to_string(fixture(&format!("{version}/package-lock.json"))).unwrap();
        let found = parse_package_lock(&text).unwrap();
        assert_eq!(found, expected, "{version}");
        assert!(
            !found
                .iter()
                .any(|p| p.name == "shop" || p.name == "shop-ui"),
            "{version}: the root or a workspace link was read"
        );
    }
}

#[test]
fn c1_1_bad_lockfiles_are_errors() {
    for text in ["{", r#"{"lockfileVersion": 4, "packages": {}}"#, "{}"] {
        assert!(parse_package_lock(text).is_err(), "{text}");
    }
}

#[tokio::test]
async fn c1_1_other_lockfiles_are_reported_as_skipped() {
    let dir = temp_dir("other-lockfiles");
    fs::write(dir.join("yarn.lock"), "# yarn lockfile v1\n").unwrap();
    fs::write(dir.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();
    // No package-lock.json, so nothing is sent: this address is never contacted.
    let unused: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let findings = check_dependencies(&dir, "http://localhost:9", unused).await;
    let rows = rows(&findings);
    assert!(
        rows.iter()
            .all(|(_, outcome, _)| *outcome == Outcome::Skipped),
        "{rows:?}"
    );
    let ids: Vec<&str> = rows.iter().map(|(id, _, _)| id.as_str()).collect();
    assert_eq!(
        ids,
        ["DEP-01-001", "DEP-01-002", "DEP-01-003", "DEP-02-001"]
    );
    assert!(rows[0].2.contains("yarn.lock"), "{rows:?}");
    assert!(rows[1].2.contains("pnpm-lock.yaml"), "{rows:?}");
    assert!(rows[3].2.contains("no package-lock.json"), "{rows:?}");
}

#[tokio::test]
async fn c1_2_batches_of_at_most_1000_and_each_advisory_fetched_once() {
    let packages: Vec<(String, String)> = (0..2500)
        .map(|n| (format!("pkg-{n:04}"), "1.0.0".to_owned()))
        .collect();
    let dir = project("batches", &packages);
    let (osv, base) = Osv::default()
        .affects("pkg-0001@1.0.0", &["GHSA-aaaa-aaaa-aaaa"])
        .affects(
            "pkg-2400@1.0.0",
            &["GHSA-aaaa-aaaa-aaaa", "GHSA-bbbb-bbbb-bbbb"],
        )
        .advisory("GHSA-aaaa-aaaa-aaaa", Some("HIGH"))
        .advisory("GHSA-bbbb-bbbb-bbbb", Some("LOW"))
        .start()
        .await;
    let (_guard, proxy) = guard_proxy(&base).await;
    let findings = check_dependencies(&dir, &base, proxy.addr()).await;

    assert_eq!(OSV_BATCH, 1000);
    assert_eq!(*osv.batches.lock().unwrap(), [1000, 1000, 500]);
    let mut fetched = osv.fetched.lock().unwrap().clone();
    fetched.sort();
    assert_eq!(fetched, ["GHSA-aaaa-aaaa-aaaa", "GHSA-bbbb-bbbb-bbbb"]);
    let rows = rows(&findings);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(
        (rows[0].0.as_str(), rows[0].1),
        ("DEP-01-001", Outcome::Failed)
    );
    assert!(rows[0].2.starts_with("pkg-0001@1.0.0: "), "{rows:?}");
    assert_eq!(
        (rows[1].0.as_str(), rows[1].1),
        ("DEP-01-002", Outcome::Failed)
    );
    assert!(
        rows[1].2.contains("GHSA-bbbb-bbbb-bbbb (low)"),
        "every advisory is listed: {rows:?}"
    );
    assert_eq!(
        (rows[2].0.as_str(), rows[2].1),
        ("DEP-02-001", Outcome::Passed)
    );
    proxy.close().await;
}

#[tokio::test]
async fn c1_3_every_osv_request_goes_through_the_guard_proxy() {
    let dir = project("proxy", &pairs(&[("lodash", "4.17.20")]));
    let (osv, base) = Osv::default().start().await;

    // A guard for another target refuses the OSV host, and the fake is never reached:
    // the request went to the proxy, not straight out.
    let (guard, proxy) = guard_proxy("http://localhost:1").await;
    let findings = check_dependencies(&dir, &base, proxy.addr()).await;
    assert_eq!(osv.hits(), 0, "a request skipped the proxy");
    let blocked = guard.blocked();
    assert_eq!(blocked.len(), 1, "{blocked:?}");
    assert_eq!(
        (blocked[0].layer.as_str(), blocked[0].method.as_str()),
        ("proxy", "POST")
    );
    for finding in &findings {
        assert_eq!(finding.outcome, Outcome::Blocked);
        assert!(finding.evidence.contains("is not listed"), "{finding:?}");
    }
    proxy.close().await;

    // A guard that allows it lets the same check through.
    let (guard, proxy) = guard_proxy(&base).await;
    let findings = check_dependencies(&dir, &base, proxy.addr()).await;
    assert_eq!(osv.hits(), 1);
    assert_eq!(guard.blocked().len(), 0, "{:?}", guard.blocked());
    assert!(
        findings.iter().all(|f| f.outcome == Outcome::Passed),
        "{findings:?}"
    );
    proxy.close().await;
}

#[tokio::test]
async fn c1_4_severity_decides_the_rule() {
    let dir = project(
        "severity",
        &pairs(&[
            ("a", "1.0.0"),
            ("b", "1.0.0"),
            ("c", "1.0.0"),
            ("d", "1.0.0"),
            ("e", "1.0.0"),
        ]),
    );
    let (_osv, base) = Osv::default()
        .affects("a@1.0.0", &["GHSA-crit"])
        .affects("b@1.0.0", &["GHSA-mod", "GHSA-low", "GHSA-none"])
        .affects("c@1.0.0", &["GHSA-none"])
        .affects("d@1.0.0", &["GHSA-none", "GHSA-high"])
        .advisory("GHSA-crit", Some("CRITICAL"))
        .advisory("GHSA-high", Some("HIGH"))
        .advisory("GHSA-mod", Some("MODERATE"))
        .advisory("GHSA-low", Some("LOW"))
        .advisory("GHSA-none", None)
        .start()
        .await;
    let (_guard, proxy) = guard_proxy(&base).await;
    let findings = check_dependencies(&dir, &base, proxy.addr()).await;
    let got: Vec<(String, Option<String>, Outcome, String)> = findings
        .iter()
        .map(|f| {
            let package = f.evidence.split(':').next().unwrap().to_owned();
            (f.case_id.to_string(), f.rule_id.clone(), f.outcome, package)
        })
        .collect();
    let want = |id: &str, rule: &str, outcome, package: &str| {
        (
            id.to_owned(),
            Some(rule.to_owned()),
            outcome,
            package.to_owned(),
        )
    };
    assert_eq!(
        got,
        [
            want("DEP-01-001", "DEP-01", Outcome::Failed, "a@1.0.0"),
            want("DEP-02-001", "DEP-02", Outcome::Failed, "b@1.0.0"),
            want("DEP-02-002", "DEP-02", Outcome::NeedsReview, "c@1.0.0"),
            want("DEP-01-002", "DEP-01", Outcome::Failed, "d@1.0.0"),
        ]
    );
    assert!(
        findings[0]
            .evidence
            .contains("GHSA-crit (critical): summary of GHSA-crit"),
        "{}",
        findings[0].evidence
    );
    assert!(findings[2].evidence.contains("GHSA-none (unrated)"));
    proxy.close().await;
}

#[tokio::test]
async fn c1_5_unreachable_osv_is_blocked_never_passed() {
    let dir = project("unreachable", &pairs(&[("lodash", "4.17.20")]));

    // Nothing listens: the proxy can't connect.
    let base = format!("http://localhost:{}", closed_port().await);
    let (_guard, proxy) = guard_proxy(&base).await;
    let findings = check_dependencies(&dir, &base, proxy.addr()).await;
    let ids: Vec<String> = findings.iter().map(|f| f.case_id.to_string()).collect();
    assert_eq!(ids, ["DEP-01-001", "DEP-02-001"]);
    for finding in &findings {
        assert_eq!(finding.outcome, Outcome::Blocked, "{finding:?}");
        assert!(finding.evidence.starts_with("OSV could not be reached: "));
    }
    proxy.close().await;

    // OSV answers, but with an error.
    let (_osv, base) = Osv::default().start().await;
    let (_guard, proxy) = guard_proxy(&base).await;
    let broken = format!("{base}/no-such-api");
    let findings = check_dependencies(&dir, &broken, proxy.addr()).await;
    assert_eq!(findings.len(), 2);
    for finding in &findings {
        assert_eq!(finding.outcome, Outcome::Blocked, "{finding:?}");
        assert!(finding.evidence.contains("404"), "{finding:?}");
    }
    proxy.close().await;
}

#[test]
fn c2_2_a_missing_binary_is_skipped() {
    let dir = temp_dir("no-gitleaks");
    let findings = check_secrets(&dir, Some(&dir.join("gitleaks.exe")), GITLEAKS_SHA256);
    let rows = rows(&findings);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].0.as_str(), rows[0].1),
        ("SEC-01-001", Outcome::Skipped)
    );
    assert!(rows[0].2.contains("run `qa setup`"), "{rows:?}");
}

#[test]
fn c2_2_a_binary_with_the_wrong_hash_is_blocked() {
    let dir = temp_dir("bad-gitleaks");
    let binary = dir.join("gitleaks.exe");
    fs::write(&binary, b"not gitleaks").unwrap();
    assert_eq!(GITLEAKS_SHA256.len(), 64);
    let findings = check_secrets(&dir, Some(&binary), GITLEAKS_SHA256);
    let rows = rows(&findings);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].0.as_str(), rows[0].1),
        ("SEC-01-001", Outcome::Blocked)
    );
    assert!(rows[0].2.contains("SHA-256 does not match"), "{rows:?}");
}

#[test]
fn c2_3_each_leak_fails_sec_01_without_the_matched_text() {
    let report = fs::read_to_string(fixture("gitleaks-report.json")).unwrap();
    assert!(
        report.contains("REDACTED"),
        "the fixture is a --redact report"
    );
    let findings = secret_findings(&report, Path::new("C:\\Users\\owner\\project"));
    let rows = rows(&findings);
    assert_eq!(
        rows,
        [
            (
                "SEC-01-001".to_owned(),
                Outcome::Failed,
                "app.js line 1: github-pat".to_owned()
            ),
            (
                "SEC-01-002".to_owned(),
                Outcome::Failed,
                "config/settings.ini line 1: aws-access-token".to_owned()
            ),
            (
                "SEC-01-003".to_owned(),
                Outcome::Failed,
                "config/settings.ini line 2: generic-api-key".to_owned()
            ),
        ]
    );
    for finding in &findings {
        assert_eq!(finding.rule_id.as_deref(), Some("SEC-01"));
        for kept_out in [
            "REDACTED",
            "aws_secret_access_key",
            "Fingerprint",
            "Entropy",
        ] {
            assert!(!finding.evidence.contains(kept_out), "{finding:?}");
        }
    }
    let unreadable = secret_findings(r#"[{"RuleID": "x", "Match": "abc"}]"#, Path::new("."));
    assert_eq!(unreadable[0].outcome, Outcome::Blocked);
    assert!(!unreadable[0].evidence.contains("abc"));
}

/// 2.1 and 2.4 with a stand-in for gitleaks: a batch file that records its arguments.
#[cfg(windows)]
#[test]
fn c2_1_runs_gitleaks_with_fixed_arguments_and_deletes_the_report() {
    use qa_core::doc::sha256_hex;

    let dir = temp_dir("fake-gitleaks");
    let folder = dir.join("project");
    fs::create_dir_all(&folder).unwrap();
    let canned = json!([{
        "RuleID": "generic-api-key",
        "File": format!("{}\\src\\app.js", folder.display()),
        "StartLine": 4,
        "Match": "REDACTED",
        "Secret": "REDACTED",
    }]);
    fs::write(dir.join("canned.json"), canned.to_string()).unwrap();
    let binary = dir.join("gitleaks.bat");
    fs::write(
        &binary,
        "@echo off\r\necho %*> \"%~dp0args.txt\"\r\ncopy /y \"%~dp0canned.json\" \"%~6\" >nul\r\nexit /b 1\r\n",
    )
    .unwrap();
    let sha256 = sha256_hex(&fs::read(&binary).unwrap());

    let findings = check_secrets(&folder, Some(&binary), &sha256);
    let rows = rows(&findings);
    assert_eq!(
        rows,
        [(
            "SEC-01-001".to_owned(),
            Outcome::Failed,
            "src/app.js line 4: generic-api-key".to_owned()
        )]
    );
    let args = fs::read_to_string(dir.join("args.txt")).unwrap();
    let args: Vec<&str> = args
        .split_whitespace()
        .map(|a| a.trim_matches('"'))
        .collect();
    assert_eq!(args.len(), 8, "{args:?}");
    assert_eq!(args[0], "dir");
    assert_eq!(Path::new(args[1]), folder);
    assert_eq!(args[2..5], ["--report-format", "json", "--report-path"]);
    assert_eq!(args[6..], ["--redact", "--no-banner"]);
    assert!(
        !Path::new(args[5]).exists(),
        "the temp report was left behind"
    );
}

#[tokio::test]
async fn c3_1_one_passed_finding_per_rule_when_nothing_is_found() {
    let dir = project(
        "clean",
        &pairs(&[("left-pad", "1.3.0"), ("lodash", "4.17.21")]),
    );
    let (_osv, base) = Osv::default().start().await;
    let (_guard, proxy) = guard_proxy(&base).await;
    let mut findings = check_dependencies(&dir, &base, proxy.addr()).await;
    findings.extend(secret_findings("[]", &dir));
    let rows = rows(&findings);
    let ids: Vec<&str> = rows.iter().map(|(id, _, _)| id.as_str()).collect();
    assert_eq!(ids, ["DEP-01-001", "DEP-02-001", "SEC-01-001"]);
    assert!(
        rows.iter()
            .all(|(_, outcome, _)| *outcome == Outcome::Passed)
    );
    assert!(rows[0].2.starts_with("2 packages checked"), "{rows:?}");

    // The verdict engine knows every rule the findings name.
    let rules = RuleSet::bundled().unwrap();
    for finding in &findings {
        let failed = Finding {
            outcome: Outcome::Failed,
            ..finding.clone()
        };
        let verdict = decide(&failed, &rules, Tier::L1, &BTreeSet::new());
        assert!(
            verdict.severity.is_some(),
            "{:?} has no rule",
            finding.rule_id
        );
    }
    proxy.close().await;
}

#[test]
fn c3_2_the_rules_are_in_the_base_pack() {
    let rules = RuleSet::bundled().unwrap();
    for (id, severity) in [
        ("DEP-01", Severity::High),
        ("DEP-02", Severity::Low),
        ("SEC-01", Severity::Critical),
    ] {
        let rule = rules.get(id).unwrap();
        assert_eq!(rule.pack, "base", "{id}");
        assert_eq!(rule.agent, AgentKind::Security, "{id}");
        assert_eq!(rule.severity, severity, "{id}");
        assert_eq!(rule.modes, [RunMode::Full, RunMode::Read], "{id}");
    }
}
