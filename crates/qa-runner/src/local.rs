//! Checks on the owner's project folder that never run its code: known vulnerabilities in
//! `package-lock.json` (OSV) and secrets committed to the folder (gitleaks).
//!
//! Only package names and versions leave the machine, and only through the guard's proxy.
//! Results keep file names, line numbers and rule IDs, never a matched secret.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use qa_core::doc::{normalize, sha256_hex};
use qa_core::types::CaseId;
use qa_rules::{Finding, Outcome};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

/// A package with a critical or high advisory.
pub const DEP_01: &str = "DEP-01";
/// A package with only moderate, low or unrated advisories.
pub const DEP_02: &str = "DEP-02";
/// A secret in the project folder.
pub const SEC_01: &str = "SEC-01";

/// The public OSV API. The run's guard must allow `api.osv.dev` for the check to get out.
pub const OSV_API: &str = "https://api.osv.dev";
/// The most queries sent to OSV in one batch.
pub const OSV_BATCH: usize = 1000;
const OSV_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_SUMMARY: usize = 200;

/// Lockfiles that are not read. Each one in the folder is reported as skipped.
pub const OTHER_LOCKFILES: [&str; 5] = [
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "bun.lockb",
];

/// The gitleaks release that `qa setup` installs.
pub const GITLEAKS_VERSION: &str = "8.30.1";
/// SHA-256 of `gitleaks.exe` in `gitleaks_8.30.1_windows_x64.zip`.
pub const GITLEAKS_SHA256: &str =
    "17157e2ee8b76fc8b1d8bee607a250e34b8a8023c8bc81822d4b5ee4d78fcb7c";

/// One installed npm package.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Package {
    /// For example `lodash` or `@scope/name`.
    pub name: String,
    /// For example `4.17.21`.
    pub version: String,
}

/// Findings numbered per rule: `DEP-01-001`, `DEP-01-002` and so on.
#[derive(Default)]
struct Results {
    counts: BTreeMap<&'static str, usize>,
    findings: Vec<Finding>,
}

impl Results {
    fn add(&mut self, rule: &'static str, outcome: Outcome, evidence: String) {
        let count = self.counts.entry(rule).or_default();
        *count += 1;
        // Can't fail: rule IDs are constants made of capitals, digits and dashes.
        if let Ok(case_id) = CaseId::try_from(format!("{rule}-{count:03}")) {
            self.findings.push(Finding {
                case_id,
                rule_id: Some(rule.to_owned()),
                requirement: None,
                outcome,
                evidence,
            });
        }
    }
}

/// The unique packages in a `package-lock.json` of version 1, 2 or 3. The root package,
/// linked workspace packages and packages from outside the registry (`file:`, git) are left out.
///
/// # Errors
/// If the text is not JSON or not a lockfile of version 1, 2 or 3.
pub fn parse_package_lock(text: &str) -> Result<BTreeSet<Package>, String> {
    let lock: Value =
        serde_json::from_str(text).map_err(|_| "package-lock.json is not valid JSON".to_owned())?;
    let mut found = BTreeSet::new();
    match lock["lockfileVersion"].as_u64() {
        Some(1) => walk_v1(&lock["dependencies"], &mut found),
        Some(2 | 3) => {
            let packages = lock["packages"]
                .as_object()
                .ok_or_else(|| "package-lock.json has no packages".to_owned())?;
            for (path, entry) in packages {
                // The root is "" and workspace sources are like "packages/ui": only paths
                // under node_modules are installed packages.
                let Some((_, folder_name)) = path.rsplit_once("node_modules/") else {
                    continue;
                };
                if entry["link"].as_bool() == Some(true) {
                    continue;
                }
                let name = entry["name"].as_str().unwrap_or(folder_name);
                if let Some(version) = entry["version"].as_str() {
                    add_package(&mut found, name, version);
                }
            }
        }
        _ => return Err("package-lock.json is not lockfile version 1, 2 or 3".to_owned()),
    }
    Ok(found)
}

fn walk_v1(dependencies: &Value, found: &mut BTreeSet<Package>) {
    let Some(dependencies) = dependencies.as_object() else {
        return;
    };
    for (name, entry) in dependencies {
        if let Some(version) = entry["version"].as_str() {
            add_package(found, name, version);
        }
        walk_v1(&entry["dependencies"], found);
    }
}

fn add_package(found: &mut BTreeSet<Package>, name: &str, version: &str) {
    // An alias in version 1: "my-alias": { "version": "npm:real-name@1.2.3" }.
    let (name, version) = match version.strip_prefix("npm:") {
        Some(alias) => match alias.rsplit_once('@') {
            Some((real, version)) if !real.is_empty() => (real, version),
            _ => return,
        },
        None => (name, version),
    };
    // `file:`, `link:` and git versions are not on the registry, so OSV can't know them.
    if name.is_empty() || version.is_empty() || version.contains(':') {
        return;
    }
    found.insert(Package {
        name: name.to_owned(),
        version: version.to_owned(),
    });
}

/// How bad an advisory is, from OSV's `database_specific.severity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Unrated,
    Low,
    Moderate,
    High,
    Critical,
}

impl Level {
    // ponytail: GitHub's text severity only. An advisory with just a CVSS vector counts as
    // unrated (needs_review); score the vector here if too many land there.
    fn of(vuln: &Value) -> Self {
        let severity = vuln["database_specific"]["severity"]
            .as_str()
            .map(str::to_ascii_uppercase);
        match severity.as_deref() {
            Some("CRITICAL") => Self::Critical,
            Some("HIGH") => Self::High,
            Some("MODERATE" | "MEDIUM") => Self::Moderate,
            Some("LOW") => Self::Low,
            _ => Self::Unrated,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Unrated => "unrated",
            Self::Low => "low",
            Self::Moderate => "moderate",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

/// Affected packages with their advisories, by ID.
type Affected<'a> = Vec<(&'a Package, Vec<(String, Advisory)>)>;

#[derive(Clone)]
struct Advisory {
    level: Level,
    summary: String,
}

/// Checks `<folder>/package-lock.json` against OSV. Every request goes through the guard's
/// proxy at `proxy`; `osv` is the API's base URL, [`OSV_API`] or a local fake in tests.
///
/// One finding per affected package: `DEP-01` if it has a critical or high advisory, else
/// `DEP-02` (`needs_review` if every advisory is unrated). A rule with nothing found gets one
/// passed finding. Each lockfile in [`OTHER_LOCKFILES`] is a skipped `DEP-01` finding. With no
/// readable `package-lock.json` both rules are skipped, and if OSV can't be reached both are
/// blocked.
pub async fn check_dependencies(folder: &Path, osv: &str, proxy: SocketAddr) -> Vec<Finding> {
    let mut results = Results::default();
    for name in OTHER_LOCKFILES {
        if folder.join(name).is_file() {
            results.add(
                DEP_01,
                Outcome::Skipped,
                format!("{name} is not read: only package-lock.json is supported"),
            );
        }
    }
    let packages = match fs::read_to_string(folder.join("package-lock.json")) {
        Ok(text) => parse_package_lock(&normalize(&text)),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            Err("no package-lock.json in the folder".to_owned())
        }
        Err(_) => Err("cannot read package-lock.json".to_owned()),
    };
    let packages = match packages {
        Ok(packages) => packages,
        Err(reason) => {
            for rule in [DEP_01, DEP_02] {
                results.add(rule, Outcome::Skipped, reason.clone());
            }
            return results.findings;
        }
    };
    match query_osv(osv, proxy, &packages).await {
        Ok(affected) => judge(&mut results, packages.len(), &affected),
        Err(reason) => {
            for rule in [DEP_01, DEP_02] {
                results.add(
                    rule,
                    Outcome::Blocked,
                    format!("OSV could not be reached: {reason}"),
                );
            }
        }
    }
    results.findings
}

fn judge(results: &mut Results, checked: usize, affected: &[(&Package, Vec<(String, Advisory)>)]) {
    let mut hit = BTreeSet::new();
    for (package, advisories) in affected {
        let worst = advisories
            .iter()
            .map(|(_, advisory)| advisory.level)
            .max()
            .unwrap_or(Level::Unrated);
        let (rule, outcome) = match worst {
            Level::Critical | Level::High => (DEP_01, Outcome::Failed),
            Level::Moderate | Level::Low => (DEP_02, Outcome::Failed),
            Level::Unrated => (DEP_02, Outcome::NeedsReview),
        };
        let list: Vec<String> = advisories
            .iter()
            .map(|(id, advisory)| format!("{id} ({}): {}", advisory.level.name(), advisory.summary))
            .collect();
        hit.insert(rule);
        results.add(
            rule,
            outcome,
            format!("{}@{}: {}", package.name, package.version, list.join("; ")),
        );
    }
    for (rule, what) in [
        (DEP_01, "critical or high"),
        (DEP_02, "moderate, low or unrated"),
    ] {
        if !hit.contains(rule) {
            results.add(
                rule,
                Outcome::Passed,
                format!("{checked} packages checked: none has a {what} advisory"),
            );
        }
    }
}

/// Each affected package with its advisories, in package order.
async fn query_osv<'a>(
    base: &str,
    proxy: SocketAddr,
    packages: &'a BTreeSet<Package>,
) -> Result<Affected<'a>, String> {
    let base = Url::parse(base).map_err(|_| format!("{base} is not a URL"))?;
    let batch_url = endpoint(&base, &["v1", "querybatch"])?;
    let proxy = reqwest::Proxy::all(format!("http://{proxy}"))
        .map_err(|error| format!("bad proxy address: {error}"))?;
    let client = reqwest::Client::builder()
        .proxy(proxy)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(OSV_TIMEOUT)
        .build()
        .map_err(|error| format!("cannot start the HTTP client: {error}"))?;

    let list: Vec<&Package> = packages.iter().collect();
    let mut affected = Vec::new();
    for chunk in list.chunks(OSV_BATCH) {
        let queries: Vec<Value> = chunk
            .iter()
            .map(|package| {
                json!({
                    "package": { "name": package.name, "ecosystem": "npm" },
                    "version": package.version,
                })
            })
            .collect();
        let request = client
            .post(batch_url.clone())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(json!({ "queries": queries }).to_string());
        let reply = fetch(request).await?;
        let per_query = reply["results"]
            .as_array()
            .filter(|per_query| per_query.len() == chunk.len())
            .ok_or_else(|| "OSV sent the wrong number of results".to_owned())?;
        // ponytail: next_page_token is ignored; OSV pages only past 1,000 advisories for one
        // package version.
        for (package, answer) in chunk.iter().zip(per_query) {
            let ids: Vec<String> = answer["vulns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|vuln| vuln["id"].as_str())
                .map(str::to_owned)
                .collect();
            if !ids.is_empty() {
                affected.push((*package, ids));
            }
        }
    }

    // Each advisory is fetched once, however many packages it affects.
    let mut advisories: BTreeMap<String, Advisory> = BTreeMap::new();
    for id in affected.iter().flat_map(|(_, ids)| ids) {
        if advisories.contains_key(id) {
            continue;
        }
        let vuln = fetch(client.get(endpoint(&base, &["v1", "vulns", id.as_str()])?)).await?;
        let summary: String = vuln["summary"]
            .as_str()
            .unwrap_or("no summary")
            .chars()
            .take(MAX_SUMMARY)
            .collect();
        advisories.insert(
            id.clone(),
            Advisory {
                level: Level::of(&vuln),
                summary,
            },
        );
    }
    Ok(affected
        .into_iter()
        .map(|(package, ids)| {
            let found = ids
                .into_iter()
                .filter_map(|id| advisories.get(&id).cloned().map(|advisory| (id, advisory)))
                .collect();
            (package, found)
        })
        .collect())
}

fn endpoint(base: &Url, segments: &[&str]) -> Result<Url, String> {
    let mut url = base.clone();
    url.path_segments_mut()
        .map_err(|()| format!("{base} can't take a path"))?
        .pop_if_empty()
        .extend(segments);
    Ok(url)
}

async fn fetch(request: reqwest::RequestBuilder) -> Result<Value, String> {
    let response = request
        .send()
        .await
        .map_err(|error| format!("the request failed: {error}"))?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .map_err(|error| format!("the answer was cut off: {error}"))?;
    if !status.is_success() {
        let text: String = String::from_utf8_lossy(&body)
            .chars()
            .take(MAX_SUMMARY)
            .collect();
        return Err(format!("HTTP {status}: {}", text.trim()));
    }
    serde_json::from_slice(&body).map_err(|_| "OSV did not answer with JSON".to_owned())
}

/// Where `qa setup` puts gitleaks: `%LOCALAPPDATA%\qa\gitleaks.exe`.
#[must_use]
pub fn default_gitleaks() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("qa").join("gitleaks.exe"))
}

/// Runs gitleaks on `folder`. `binary` is its path, or `None` for [`default_gitleaks`]. It runs
/// only if its SHA-256 is `sha256` (pass [`GITLEAKS_SHA256`]); otherwise `SEC-01` is blocked.
/// A missing binary makes `SEC-01` skipped.
///
/// This blocks while gitleaks runs: from async code, call it in `spawn_blocking`.
#[must_use]
pub fn check_secrets(folder: &Path, binary: Option<&Path>, sha256: &str) -> Vec<Finding> {
    let single = |outcome, evidence| {
        let mut results = Results::default();
        results.add(SEC_01, outcome, evidence);
        results.findings
    };
    let Some(binary) = binary.map(Path::to_path_buf).or_else(default_gitleaks) else {
        return single(
            Outcome::Skipped,
            "gitleaks is not installed: run `qa setup`".to_owned(),
        );
    };
    if !binary.is_file() {
        return single(
            Outcome::Skipped,
            format!(
                "gitleaks is not installed at {}: run `qa setup`",
                binary.display()
            ),
        );
    }
    // ponytail: hashed, then run by path. Whoever can swap the file in between already
    // controls this machine.
    match fs::read(&binary) {
        Ok(bytes) if sha256_hex(&bytes).eq_ignore_ascii_case(sha256) => {}
        Ok(_) => {
            return single(
                Outcome::Blocked,
                format!(
                    "{} is not gitleaks {GITLEAKS_VERSION}: its SHA-256 does not match. Run `qa setup` again",
                    binary.display()
                ),
            );
        }
        Err(error) => {
            return single(
                Outcome::Blocked,
                format!("cannot read {}: {error}", binary.display()),
            );
        }
    }
    match run_gitleaks(&binary, folder) {
        Ok(report) => secret_findings(&report, folder),
        Err(reason) => single(Outcome::Blocked, reason),
    }
}

/// Runs gitleaks and returns its JSON report. The report file is deleted either way.
fn run_gitleaks(binary: &Path, folder: &Path) -> Result<String, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let report = std::env::temp_dir().join(format!(
        "qa-gitleaks-{}-{}.json",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_file(&report);
    // Its output is not kept: only the redacted report is read.
    let status = Command::new(binary)
        .arg("dir")
        .arg(folder)
        .args(["--report-format", "json", "--report-path"])
        .arg(&report)
        .args(["--redact", "--no-banner"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let text = fs::read_to_string(&report);
    let _ = fs::remove_file(&report);
    let status = status.map_err(|error| format!("cannot start gitleaks: {error}"))?;
    // 0 means no leaks and 1 means leaks. A fatal error is 1 too, but writes no report.
    if !matches!(status.code(), Some(0 | 1)) {
        return Err(format!("gitleaks failed ({status})"));
    }
    text.map_err(|_| "gitleaks failed and wrote no report".to_owned())
}

/// The only fields read from a leak. `Match` and `Secret` are never read.
#[derive(Deserialize)]
struct Leak {
    #[serde(rename = "RuleID")]
    rule: String,
    #[serde(rename = "File")]
    file: String,
    #[serde(rename = "StartLine")]
    line: u64,
}

/// `SEC-01` findings from a gitleaks JSON report: one failure per leak with its file (relative
/// to `folder` when it is inside it), line and gitleaks rule ID, or one pass if there are none.
#[must_use]
pub fn secret_findings(report: &str, folder: &Path) -> Vec<Finding> {
    let mut results = Results::default();
    match serde_json::from_str::<Vec<Leak>>(report) {
        // The parser's message could quote the report, so it is not passed on.
        Err(_) => results.add(
            SEC_01,
            Outcome::Blocked,
            "the gitleaks report is not in the expected format".to_owned(),
        ),
        Ok(leaks) if leaks.is_empty() => results.add(
            SEC_01,
            Outcome::Passed,
            "gitleaks found no secrets".to_owned(),
        ),
        Ok(leaks) => {
            let mut rows: Vec<(String, u64, String)> = leaks
                .into_iter()
                .map(|leak| (relative(&leak.file, folder), leak.line, leak.rule))
                .collect();
            rows.sort();
            for (file, line, rule) in rows {
                results.add(
                    SEC_01,
                    Outcome::Failed,
                    format!("{file} line {line}: {rule}"),
                );
            }
        }
    }
    results.findings
}

fn relative(file: &str, folder: &Path) -> String {
    let file = file.replace('\\', "/");
    let root = folder.to_string_lossy().replace('\\', "/");
    let inside = file
        .strip_prefix(root.trim_end_matches('/'))
        .and_then(|rest| rest.strip_prefix('/'))
        .map(str::to_owned);
    inside.unwrap_or(file)
}
