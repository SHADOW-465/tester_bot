//! `qa doctor`: checks that this machine is ready, one OK, WARN or FAIL line per check.
//!
//! It never prints an API key, and never sends one: the reachability check is a plain `GET`.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use qa_core::config::{AgentModelConfig, Provider, QaConfig};
use qa_core::types::{AgentKind, RunMode};
use qa_guard::{Guard, Proxy};
use qa_llm::{EnvSource, ModelHub, ModelOverrides};
use url::Url;

use crate::setup::has_chromium;

/// The first Windows build the tool supports (Windows 10 1809, Windows Server 2019, Windows 11 and later).
const MIN_WINDOWS_BUILD: u32 = 17_763;
const DEFAULT_OLLAMA_URL: &str = "http://localhost:11434";

/// How one check came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Fine.
    Ok,
    /// Worth a look, but runs still work.
    Warn,
    /// Runs will not work. `qa doctor` exits 2.
    Fail,
}

/// One line of the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// What was checked.
    pub name: String,
    /// How it came out.
    pub level: Level,
    /// What was found. Never holds a key.
    pub detail: String,
}

impl Check {
    fn new(name: impl Into<String>, level: Level, detail: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            level,
            detail: detail.into(),
        }
    }
}

/// Every check, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    /// The checks, in the order they ran.
    pub checks: Vec<Check>,
}

impl DoctorReport {
    /// One line per check, ready to print.
    #[must_use]
    pub fn render(&self) -> String {
        let mut text = String::new();
        for check in &self.checks {
            let level = match check.level {
                Level::Ok => "OK",
                Level::Warn => "WARN",
                Level::Fail => "FAIL",
            };
            let _ = writeln!(text, "{level:<4}  {}: {}", check.name, check.detail);
        }
        text
    }

    /// `true` if any check is a `FAIL`.
    #[must_use]
    pub fn has_failures(&self) -> bool {
        self.checks.iter().any(|check| check.level == Level::Fail)
    }
}

/// What to check.
#[derive(Debug, Clone)]
pub struct DoctorOptions {
    /// Where runs are written.
    pub out_dir: PathBuf,
    /// Where `gitleaks.exe` lives.
    pub cache_dir: PathBuf,
    /// Where Playwright's browsers live.
    pub playwright_dir: PathBuf,
    /// `--browser-path`, if given.
    pub browser_path: Option<PathBuf>,
    /// The `qa.toml`, or `None` if there is none.
    pub config: Option<QaConfig>,
    /// `--functional-model` and friends.
    pub overrides: ModelOverrides,
    /// Where API keys come from.
    pub env: EnvSource,
    /// `--no-ai`: skip the model checks.
    pub no_ai: bool,
}

/// Runs every check. Never fails: a problem is a `FAIL` line.
#[must_use = "the report says what is wrong"]
pub async fn run_doctor(options: &DoctorOptions) -> DoctorReport {
    let mut checks = vec![
        os_check().await,
        writable_check("output folder", &options.out_dir),
        writable_check("cache folder", &options.cache_dir),
        chromium_check(options),
    ];
    if options.no_ai {
        checks.push(Check::new("ai", Level::Ok, "AI is off (--no-ai)"));
    } else {
        checks.extend(agent_checks(options).await);
    }
    checks.push(proxy_check().await);
    DoctorReport { checks }
}

async fn os_check() -> Check {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    if os != "windows" || arch != "x86_64" {
        return Check::new(
            "operating system",
            Level::Warn,
            format!("{os} {arch}: not the shipped platform (Windows x64)"),
        );
    }
    match windows_build().await {
        Some(build) if build < MIN_WINDOWS_BUILD => Check::new(
            "operating system",
            Level::Warn,
            format!(
                "Windows x64 build {build}: older than Windows Server 2019 (build {MIN_WINDOWS_BUILD})"
            ),
        ),
        Some(build) => Check::new(
            "operating system",
            Level::Ok,
            format!("Windows x64, build {build}"),
        ),
        None => Check::new("operating system", Level::Ok, "Windows x64"),
    }
}

/// The build number from `cmd /C ver`, such as 26200.
async fn windows_build() -> Option<u32> {
    let output = tokio::process::Command::new("cmd")
        .args(["/C", "ver"])
        .output()
        .await
        .ok()?;
    parse_windows_build(&String::from_utf8_lossy(&output.stdout))
}

fn parse_windows_build(ver: &str) -> Option<u32> {
    let version = ver.split("Version ").nth(1)?;
    version.split('.').nth(2)?.parse().ok()
}

fn writable_check(name: &str, dir: &Path) -> Check {
    let probe = dir.join(format!(".qa-doctor-{}.tmp", std::process::id()));
    let result = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&probe, b"qa"));
    let _ = std::fs::remove_file(&probe);
    match result {
        Ok(()) => Check::new(name, Level::Ok, format!("{} is writable", dir.display())),
        Err(error) => Check::new(
            name,
            Level::Fail,
            format!("cannot write to {}: {error}", dir.display()),
        ),
    }
}

fn chromium_check(options: &DoctorOptions) -> Check {
    if let Some(path) = &options.browser_path {
        return if path.is_file() {
            Check::new("chromium", Level::Ok, format!("using {}", path.display()))
        } else {
            Check::new(
                "chromium",
                Level::Fail,
                format!("--browser-path {} does not exist", path.display()),
            )
        };
    }
    if has_chromium(&options.playwright_dir) {
        Check::new(
            "chromium",
            Level::Ok,
            format!("found in {}", options.playwright_dir.display()),
        )
    } else {
        Check::new(
            "chromium",
            Level::Fail,
            format!(
                "not found in {}. Run `qa setup`",
                options.playwright_dir.display()
            ),
        )
    }
}

async fn agent_checks(options: &DoctorOptions) -> Vec<Check> {
    let Some(config) = &options.config else {
        return AgentKind::ALL
            .map(|agent| Check::new(format!("{agent} model"), Level::Warn, "no qa.toml"))
            .into();
    };
    let configs = match ModelHub::resolve_configs(config, &options.overrides) {
        Ok(configs) => configs,
        Err(error) => return vec![Check::new("models", Level::Fail, error.to_string())],
    };
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Ok(client) => client,
        Err(error) => return vec![Check::new("models", Level::Fail, error.to_string())],
    };
    let mut seen: HashMap<String, bool> = HashMap::new();
    let mut checks = Vec::new();
    for agent in AgentKind::ALL {
        let name = format!("{agent} model");
        let check = match configs.get(&agent) {
            Some(cfg) => agent_check(name, cfg, &options.env, &client, &mut seen).await,
            None => Check::new(name, Level::Fail, "no model settings"),
        };
        checks.push(check);
    }
    checks
}

/// One agent: its key is set, and its provider answers a plain `GET` (never sent with the key).
async fn agent_check(
    name: String,
    cfg: &AgentModelConfig,
    env: &EnvSource,
    client: &reqwest::Client,
    seen: &mut HashMap<String, bool>,
) -> Check {
    let provider = format!("{:?}", cfg.provider).to_lowercase();
    let describe = |what: &str| format!("{provider} {}: {what}", cfg.model);
    let target = match provider_target(cfg.provider, env) {
        Ok(target) => target,
        Err(reason) => return Check::new(name, Level::Fail, describe(&reason)),
    };
    if let Some(var) = target.key_var.filter(|var| env.get(var).is_none()) {
        return Check::new(name, Level::Fail, describe(&format!("{var} is not set")));
    }
    let key = if target.key_var.is_some() {
        "key set, "
    } else {
        ""
    };
    let host = target.host();
    let reachable = if let Some(known) = seen.get(target.probe.as_str()) {
        *known
    } else {
        let up = client.get(target.probe.clone()).send().await.is_ok();
        seen.insert(target.probe.to_string(), up);
        up
    };
    if reachable {
        Check::new(name, Level::Ok, describe(&format!("{key}{host} reachable")))
    } else {
        Check::new(
            name,
            Level::Warn,
            describe(&format!("{key}{host} is not reachable")),
        )
    }
}

/// Where a provider lives and which variable holds its key.
struct Target {
    key_var: Option<&'static str>,
    probe: Url,
}

impl Target {
    /// `host` or `host:port`. Never the path, the query or any login in the address.
    fn host(&self) -> String {
        let host = self.probe.host_str().unwrap_or("?");
        self.probe
            .port()
            .map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"))
    }
}

/// The URL to probe, taken from the same variables the model hub reads. A login or query in the
/// address is dropped, so nothing secret is ever sent.
fn provider_target(provider: Provider, env: &EnvSource) -> Result<Target, String> {
    let (key_var, base_var, default) = match provider {
        Provider::Ollama => (None, None, DEFAULT_OLLAMA_URL),
        Provider::Groq => (
            Some("GROQ_API_KEY"),
            Some("GROQ_BASE_URL"),
            "https://api.groq.com",
        ),
        Provider::OpenAi => (
            Some("OPENAI_API_KEY"),
            Some("OPENAI_BASE_URL"),
            "https://api.openai.com",
        ),
        Provider::Anthropic => (
            Some("ANTHROPIC_API_KEY"),
            Some("ANTHROPIC_BASE_URL"),
            "https://api.anthropic.com",
        ),
        Provider::Bedrock => return Err("AWS Bedrock is not available in this build".to_owned()),
    };
    let mut base = match base_var {
        Some(var) => env.get(var),
        None => env
            .get("OLLAMA_API_BASE_URL")
            .or_else(|| env.get("OLLAMA_HOST")),
    }
    .unwrap_or_else(|| default.to_owned());
    if !base.contains("://") {
        base = format!("http://{base}");
    }
    let mut probe =
        Url::parse(&base).map_err(|_| "the base URL is not a valid address".to_owned())?;
    if !matches!(probe.scheme(), "http" | "https") || probe.host_str().is_none() {
        return Err("the base URL must be an http(s) address".to_owned());
    }
    // Both setters only fail for addresses without a host, which was checked above.
    let _ = probe.set_username("");
    let _ = probe.set_password(None);
    probe.set_query(None);
    probe.set_fragment(None);
    if provider == Provider::Ollama {
        let path = format!("{}/api/tags", probe.path().trim_end_matches('/'));
        probe.set_path(&path);
    }
    Ok(Target { key_var, probe })
}

async fn proxy_check() -> Check {
    let name = "guard proxy";
    let guard = Url::parse("http://localhost:1/")
        .map_err(|error| error.to_string())
        .and_then(|url| Guard::new(&url, RunMode::Read, &[], 1).map_err(|error| error.to_string()));
    let guard = match guard {
        Ok(guard) => guard,
        Err(error) => return Check::new(name, Level::Fail, error),
    };
    match Proxy::start(guard).await {
        Ok(proxy) => {
            let addr = proxy.addr();
            proxy.close().await;
            Check::new(name, Level::Ok, format!("can listen on {addr}"))
        }
        Err(error) => Check::new(
            name,
            Level::Fail,
            format!("cannot listen on 127.0.0.1: {error}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_windows_build;

    #[test]
    fn reads_the_build_from_ver() {
        assert_eq!(
            parse_windows_build("\r\nMicrosoft Windows [Version 10.0.26200.1234]\r\n"),
            Some(26200)
        );
        assert_eq!(parse_windows_build("nonsense"), None);
    }
}
