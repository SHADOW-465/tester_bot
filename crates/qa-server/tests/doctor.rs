//! Tests for `qa doctor` (criterion 4.4 of docs/specs/qa-server.md). Providers are local servers.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use qa_core::config::QaConfig;
use qa_llm::{EnvSource, ModelOverrides};
use qa_server::doctor::{DoctorOptions, DoctorReport, Level, run_doctor};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A temp folder that is removed afterwards.
struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("qa-doctor-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A server that answers every request with 200 and keeps what it was sent.
struct Server {
    addr: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn seen(&self) -> String {
        self.requests.lock().unwrap().join("\n---\n")
    }
}

async fn serve() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&requests);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let log = Arc::clone(&log);
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut chunk = [0_u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&chunk[..n]),
                    }
                }
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&request).into_owned());
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
                let _ = socket.shutdown().await;
            });
        }
    });
    Server { addr, requests }
}

fn env(vars: &[(&str, &str)]) -> EnvSource {
    vars.iter()
        .fold(EnvSource::from_map(BTreeMap::new()), |env, (key, value)| {
            env.with_var(*key, *value)
        })
}

/// Everything fine except the model checks, which each test sets up.
fn options(root: &Path, toml: Option<&str>, env: EnvSource) -> DoctorOptions {
    let playwright_dir = root.join("ms-playwright");
    std::fs::create_dir_all(playwright_dir.join("chromium-1234")).unwrap();
    DoctorOptions {
        out_dir: root.join("qa-runs"),
        cache_dir: root.join("cache"),
        playwright_dir,
        browser_path: None,
        config: toml.map(|text| QaConfig::parse(text).unwrap()),
        overrides: ModelOverrides::default(),
        env,
        no_ai: false,
    }
}

fn check<'a>(report: &'a DoctorReport, name: &str) -> &'a qa_server::doctor::Check {
    report
        .checks
        .iter()
        .find(|check| check.name == name)
        .unwrap_or_else(|| panic!("no check `{name}` in:\n{}", report.render()))
}

const ALL_OLLAMA: &str = "[model.default]\nprovider = \"ollama\"\nmodel = \"qwen2.5:14b\"\n";

#[tokio::test]
async fn c4_4_no_ai_is_one_ok_line_and_no_model_checks() {
    let tmp = Tmp::new();
    let mut opts = options(&tmp.0, None, env(&[]));
    opts.no_ai = true;
    let report = run_doctor(&opts).await;
    assert!(!report.has_failures(), "{}", report.render());
    assert!(report.render().contains("AI is off (--no-ai)"));
    assert!(!report.checks.iter().any(|c| c.name.ends_with(" model")));
}

#[tokio::test]
async fn c4_4_without_a_qa_toml_the_model_checks_warn() {
    let tmp = Tmp::new();
    let report = run_doctor(&options(&tmp.0, None, env(&[]))).await;
    for agent in ["functional", "security", "report"] {
        let line = check(&report, &format!("{agent} model"));
        assert_eq!(line.level, Level::Warn);
        assert_eq!(line.detail, "no qa.toml");
    }
    assert!(!report.has_failures(), "{}", report.render());
}

#[tokio::test]
async fn c4_4_the_operating_system_is_checked_and_never_fails() {
    let tmp = Tmp::new();
    let report = run_doctor(&options(&tmp.0, None, env(&[]))).await;
    let os = check(&report, "operating system");
    assert_ne!(os.level, Level::Fail);
    if !cfg!(all(windows, target_arch = "x86_64")) {
        assert_eq!(os.level, Level::Warn);
        assert!(
            os.detail.contains("not the shipped platform"),
            "{}",
            os.detail
        );
    }
}

#[tokio::test]
async fn c4_4_output_and_cache_folders_must_be_writable() {
    let tmp = Tmp::new();
    let good = run_doctor(&options(&tmp.0, None, env(&[]))).await;
    assert_eq!(check(&good, "output folder").level, Level::Ok);
    assert_eq!(check(&good, "cache folder").level, Level::Ok);
    let leftover = std::fs::read_dir(tmp.0.join("qa-runs")).unwrap().count();
    assert_eq!(leftover, 0, "the probe file is deleted");

    // A folder below a plain file can never be created.
    let file = tmp.0.join("a-file");
    std::fs::write(&file, "x").unwrap();
    let mut opts = options(&tmp.0, None, env(&[]));
    opts.out_dir = file.join("out");
    opts.cache_dir = file.join("cache");
    let bad = run_doctor(&opts).await;
    assert_eq!(check(&bad, "output folder").level, Level::Fail);
    assert_eq!(check(&bad, "cache folder").level, Level::Fail);
    assert!(bad.has_failures());
}

#[tokio::test]
async fn c4_4_chromium_must_be_present() {
    let tmp = Tmp::new();
    let mut opts = options(&tmp.0, None, env(&[]));
    assert_eq!(check(&run_doctor(&opts).await, "chromium").level, Level::Ok);

    std::fs::remove_dir_all(&opts.playwright_dir).unwrap();
    let missing = run_doctor(&opts).await;
    assert_eq!(check(&missing, "chromium").level, Level::Fail);
    assert!(check(&missing, "chromium").detail.contains("qa setup"));
    assert!(missing.has_failures());

    let exe = tmp.0.join("chrome.exe");
    opts.browser_path = Some(exe.clone());
    assert_eq!(
        check(&run_doctor(&opts).await, "chromium").level,
        Level::Fail
    );
    std::fs::write(&exe, "x").unwrap();
    assert_eq!(check(&run_doctor(&opts).await, "chromium").level, Level::Ok);
}

#[tokio::test]
async fn c4_4_a_missing_key_fails_and_names_only_the_variable() {
    let tmp = Tmp::new();
    let toml = "[model.default]\nprovider = \"groq\"\nmodel = \"llama\"\n";
    let report = run_doctor(&options(&tmp.0, Some(toml), env(&[]))).await;
    let line = check(&report, "functional model");
    assert_eq!(line.level, Level::Fail);
    assert!(
        line.detail.contains("GROQ_API_KEY is not set"),
        "{}",
        line.detail
    );
    assert!(report.has_failures());
}

#[tokio::test]
async fn c4_4_the_key_is_never_printed_or_sent() {
    let tmp = Tmp::new();
    let groq = serve().await;
    let ollama = serve().await;
    let secret = "gsk_SuperSecretKey1234567890";
    let toml = "[model.default]\nprovider = \"ollama\"\nmodel = \"qwen\"\n\
                [model.security]\nprovider = \"groq\"\nmodel = \"llama\"\n";
    // A login inside the base URL must not be sent either.
    let groq_url = format!("http://user:urlpassword@{}/v1?token=querysecret", groq.addr);
    let env = env(&[
        ("GROQ_API_KEY", secret),
        ("GROQ_BASE_URL", &groq_url),
        ("OLLAMA_HOST", &ollama.addr),
    ]);
    let report = run_doctor(&options(&tmp.0, Some(toml), env)).await;
    for line in ["functional model", "security model", "report model"] {
        assert_eq!(check(&report, line).level, Level::Ok, "{}", report.render());
    }
    let security = &check(&report, "security model").detail;
    assert!(
        security.contains("groq") && security.contains("llama"),
        "{security}"
    );
    assert!(security.contains("key set"), "{security}");

    let everything = format!("{}\n{}\n{}", report.render(), groq.seen(), ollama.seen());
    for hidden in [secret, "urlpassword", "querysecret", "SuperSecret"] {
        assert!(
            !everything.contains(hidden),
            "`{hidden}` leaked:\n{everything}"
        );
    }
    assert!(
        !everything.to_lowercase().contains("authorization"),
        "no credentials of any kind are sent:\n{everything}"
    );
    assert!(groq.seen().starts_with("GET /v1 "), "{}", groq.seen());
    assert!(
        ollama.seen().starts_with("GET /api/tags "),
        "ollama is probed at /api/tags: {}",
        ollama.seen()
    );
}

#[tokio::test]
async fn c4_4_an_unreachable_provider_is_a_warning_not_a_failure() {
    let tmp = Tmp::new();
    let env = env(&[("OLLAMA_HOST", "http://127.0.0.1:1")]);
    let report = run_doctor(&options(&tmp.0, Some(ALL_OLLAMA), env)).await;
    let line = check(&report, "report model");
    assert_eq!(line.level, Level::Warn);
    assert!(line.detail.contains("not reachable"), "{}", line.detail);
    assert!(!report.has_failures(), "{}", report.render());
}

#[tokio::test]
async fn c4_4_a_model_override_changes_what_is_checked() {
    let tmp = Tmp::new();
    let server = serve().await;
    let env = env(&[("OLLAMA_HOST", &server.addr)]);
    let mut opts = options(&tmp.0, Some(ALL_OLLAMA), env);
    opts.overrides.security = Some("anthropic/claude-sonnet-4-20250514".to_owned());
    let report = run_doctor(&opts).await;
    let line = check(&report, "security model");
    assert_eq!(line.level, Level::Fail);
    assert!(
        line.detail.contains("anthropic claude-sonnet-4-20250514"),
        "{}",
        line.detail
    );
    assert!(
        line.detail.contains("ANTHROPIC_API_KEY is not set"),
        "{}",
        line.detail
    );
    assert_eq!(check(&report, "functional model").level, Level::Ok);

    opts.overrides.security = Some("nonsense/model".to_owned());
    let bad = run_doctor(&opts).await;
    assert!(bad.has_failures(), "{}", bad.render());
}

#[tokio::test]
async fn c4_4_the_proxy_can_listen_on_loopback() {
    let tmp = Tmp::new();
    let report = run_doctor(&options(&tmp.0, None, env(&[]))).await;
    let line = check(&report, "guard proxy");
    assert_eq!(line.level, Level::Ok, "{}", line.detail);
    assert!(line.detail.contains("127.0.0.1"), "{}", line.detail);
}

#[tokio::test]
async fn c4_4_every_line_says_ok_warn_or_fail() {
    let tmp = Tmp::new();
    let mut opts = options(&tmp.0, None, env(&[]));
    opts.browser_path = Some(tmp.0.join("missing.exe"));
    let report = run_doctor(&opts).await;
    let text = report.render();
    assert_eq!(text.lines().count(), report.checks.len());
    for line in text.lines() {
        assert!(
            ["OK ", "WARN ", "FAIL "]
                .iter()
                .any(|level| line.starts_with(level)),
            "{line}"
        );
    }
    assert!(text.contains("FAIL  chromium"), "{text}");
    assert!(report.has_failures());
}
