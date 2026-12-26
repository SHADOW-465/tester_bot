//! The Playwright sidecar: a Node process that drives the browser while Rust decides.
//!
//! JSON lines over stdio, both ways (docs/specs/qa-runner.md). The sidecar asks about every
//! browser request, and the guard's filter layer answers.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use qa_guard::{Guard, Layer, Proxy};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};
use url::Url;

const CALL_TIMEOUT: Duration = Duration::from_secs(180);
const CLOSE_GRACE: Duration = Duration::from_secs(5);

type Answer = Result<Value, String>;
type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Answer>>>>;

/// Something went wrong talking to the sidecar.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunnerError {
    /// Node or the browser could not be started.
    #[error("could not start the browser: {0}")]
    Start(String),
    /// The sidecar exited.
    #[error("the browser sidecar stopped")]
    Stopped,
    /// The sidecar didn't answer in time.
    #[error("the browser sidecar took too long to answer `{0}`")]
    Timeout(String),
    /// The sidecar ran the command and it failed.
    #[error("`{cmd}` failed: {message}")]
    Command {
        /// The command.
        cmd: String,
        /// What went wrong.
        message: String,
    },
    /// The answer didn't have the expected shape.
    #[error("the browser sidecar gave an unexpected answer to `{0}`")]
    BadAnswer(String),
}

/// How to start the sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidecarOptions {
    /// The `node` executable, version 24 or newer.
    pub node: PathBuf,
    /// `services/playwright-runner/main.ts`.
    pub script: PathBuf,
    /// A Chromium to use instead of the one Playwright installed.
    pub browser: Option<PathBuf>,
    /// An installed browser by Playwright's channel name, such as `msedge`. Used instead of
    /// `browser` and Playwright's own Chromium.
    pub channel: Option<String>,
}

impl SidecarOptions {
    /// `node` from `PATH` and the script in this repository. `QA_BROWSER` may name a Chromium.
    ///
    /// In a release folder, `node.exe` and `app/services/playwright-runner/main.ts` beside `qa.exe`
    /// win, so the ZIP runs with nothing else installed.
    #[must_use]
    pub fn from_repo() -> Self {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf));
        let installed = |tail: &str| {
            beside
                .as_ref()
                .map(|dir| dir.join(tail))
                .filter(|path| path.is_file())
        };
        Self {
            node: installed("node.exe").unwrap_or_else(|| PathBuf::from("node")),
            script: installed("app/services/playwright-runner/main.ts").unwrap_or_else(|| {
                PathBuf::from(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../services/playwright-runner/main.ts"
                ))
            }),
            browser: std::env::var_os("QA_BROWSER").map(PathBuf::from),
            channel: None,
        }
    }
}

/// One page as the browser saw it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct PageVisit {
    pub url: String,
    pub final_url: String,
    /// 0 if the page didn't load.
    pub status: u16,
    pub error: Option<String>,
    /// Lowercase names.
    pub headers: BTreeMap<String, String>,
    pub html: bool,
    pub links: Vec<String>,
    pub forms: Vec<FormFacts>,
    /// The visible text, cut short.
    pub text: String,
    pub cookies: Vec<CookieFacts>,
    pub requests: Vec<RequestFacts>,
    pub console_errors: Vec<String>,
}

/// One form on a page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct FormFacts {
    pub method: String,
    pub has_password: bool,
    pub has_file: bool,
    pub has_textarea: bool,
    /// Each field's name, autocomplete and type, lowercase.
    pub fields: Vec<String>,
}

/// A cookie, without its value.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct CookieFacts {
    pub name: String,
    pub domain: String,
    pub path: String,
    pub http_only: bool,
    pub secure: bool,
    /// `Strict`, `Lax` or `None`.
    pub same_site: String,
}

/// One request a page made.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct RequestFacts {
    pub url: String,
    pub method: String,
    /// Playwright's resource type, such as `document` or `script`.
    #[serde(rename = "type")]
    pub kind: String,
    /// 0 if it failed.
    pub status: u16,
    #[serde(default)]
    pub content_type: String,
    /// Why it failed, if it did.
    #[serde(default)]
    pub failed: Option<String>,
    /// True if the guard refused it.
    #[serde(default)]
    pub refused: bool,
}

/// One request's response. The body is for checking only and is never stored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct Fetched {
    /// True if the guard refused it.
    pub refused: bool,
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    /// At most 64 KiB.
    pub body: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// How a case's steps went.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct StepRun {
    pub passed: bool,
    /// True if the guard refused a step.
    pub blocked: bool,
    /// The first step that failed, counted from 0.
    #[serde(default)]
    pub failed_step: Option<usize>,
    #[serde(default)]
    pub error: Option<String>,
}

/// An accessibility rule that failed on a page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[expect(missing_docs, reason = "the names say it")]
pub struct Violation {
    /// The axe rule, such as `image-alt`.
    pub id: String,
    pub impact: Option<String>,
    pub help: String,
    /// How many elements fail it.
    pub nodes: usize,
}

#[derive(Deserialize)]
struct StateCookies {
    cookies: Vec<CookieFacts>,
}

#[derive(Deserialize)]
struct AxeResult {
    violations: Vec<Violation>,
}

/// A running sidecar with its browser and the guard's proxy.
pub struct Sidecar {
    child: Child,
    pid: Option<u32>,
    writer: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
    proxy: Option<Proxy>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Sidecar {
    /// Starts the guard's proxy, then Node with the sidecar, then a browser that uses the proxy.
    ///
    /// # Errors
    /// If the proxy, Node or the browser can't start.
    pub async fn start(
        guard: Guard,
        base: &Url,
        options: &SidecarOptions,
    ) -> Result<Self, RunnerError> {
        let proxy = Proxy::start(guard.clone())
            .await
            .map_err(|e| RunnerError::Start(format!("the guard's proxy: {e}")))?;
        let mut child = Command::new(&options.node)
            .arg(&options.script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| RunnerError::Start(format!("{}: {e}", options.node.display())))?;
        let pid = child.id();
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(RunnerError::Start("no pipes to the sidecar".to_owned()));
        };

        let (writer, mut outbox) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = outbox.recv().await {
                let sent = async {
                    stdin.write_all(line.as_bytes()).await?;
                    stdin.write_all(b"\n").await?;
                    stdin.flush().await
                };
                if sent.await.is_err() {
                    break;
                }
            }
        });
        let pending = Pending::default();
        tokio::spawn(read_loop(stdout, guard, writer.clone(), pending.clone()));

        let sidecar = Self {
            child,
            pid,
            writer,
            pending,
            next: AtomicU64::new(1),
            proxy: Some(proxy),
        };
        let proxy_url = sidecar
            .proxy
            .as_ref()
            .map(|proxy| format!("http://{}", proxy.addr()));
        let open = json!({
            "proxy": proxy_url, "base": base.as_str(), "browser": options.browser, "channel": options.channel,
        });
        sidecar.call("open", open).await.map_err(|e| match e {
            RunnerError::Command { message, .. } => RunnerError::Start(message),
            other => other,
        })?;
        Ok(sidecar)
    }

    /// Where the guard's proxy listens, so other checks can go through it too.
    #[must_use]
    pub fn proxy_addr(&self) -> Option<std::net::SocketAddr> {
        self.proxy.as_ref().map(Proxy::addr)
    }

    /// Sends a command and waits for its answer.
    ///
    /// # Errors
    /// If the sidecar has stopped, takes too long, or the command fails.
    pub async fn call(&self, cmd: &str, args: Value) -> Result<Value, RunnerError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        lock(&self.pending).insert(id, answer);
        let mut message = match args {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };
        message.insert("id".to_owned(), id.into());
        message.insert("cmd".to_owned(), cmd.into());
        if self
            .writer
            .send(Value::Object(message).to_string())
            .is_err()
        {
            lock(&self.pending).remove(&id);
            return Err(RunnerError::Stopped);
        }
        match tokio::time::timeout(CALL_TIMEOUT, answered).await {
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(RunnerError::Timeout(cmd.to_owned()))
            }
            Ok(Err(_)) => Err(RunnerError::Stopped),
            Ok(Ok(Err(message))) => Err(RunnerError::Command {
                cmd: cmd.to_owned(),
                message,
            }),
            Ok(Ok(Ok(value))) => Ok(value),
        }
    }

    async fn call_as<T: DeserializeOwned>(&self, cmd: &str, args: Value) -> Result<T, RunnerError> {
        let value = self.call(cmd, args).await?;
        serde_json::from_value(value).map_err(|_| RunnerError::BadAnswer(cmd.to_owned()))
    }

    /// Loads one page in the logged-out crawl context.
    ///
    /// # Errors
    /// If the sidecar fails. A page that doesn't load is not an error: its `status` is 0.
    pub async fn visit(&self, url: &str) -> Result<PageVisit, RunnerError> {
        self.call_as("visit", json!({ "url": url })).await
    }

    /// One request without following redirects. `url` may be a path.
    ///
    /// # Errors
    /// If the sidecar fails.
    pub async fn fetch(&self, method: &str, url: &str) -> Result<Fetched, RunnerError> {
        self.call_as(
            "fetch",
            json!({ "method": method, "url": url, "auth": "none" }),
        )
        .await
    }

    /// Runs a case's steps. `steps` must already have their `${NAME}` placeholders filled in.
    ///
    /// # Errors
    /// If the sidecar fails.
    pub async fn run_steps(&self, security: bool, steps: &Value) -> Result<StepRun, RunnerError> {
        let cmd = if security {
            "run_security"
        } else {
            "run_functional"
        };
        self.call_as(cmd, json!({ "case": { "steps": steps } }))
            .await
    }

    /// Keeps the functional cases' logged-in state, in memory only, for the security cases.
    ///
    /// # Errors
    /// If the sidecar fails.
    pub async fn save_state(&self) -> Result<(), RunnerError> {
        self.call("save_state", json!({})).await.map(|_| ())
    }

    /// The saved logged-in state's cookies, without values. Empty before [`Sidecar::save_state`].
    ///
    /// # Errors
    /// If the sidecar fails.
    pub async fn state_cookies(&self) -> Result<Vec<CookieFacts>, RunnerError> {
        let result: StateCookies = self.call_as("state_cookies", json!({})).await?;
        Ok(result.cookies)
    }

    /// Accessibility violations on one page.
    ///
    /// # Errors
    /// If the sidecar fails or the page doesn't load.
    pub async fn axe(&self, url: &str) -> Result<Vec<Violation>, RunnerError> {
        let result: AxeResult = self.call_as("axe", json!({ "url": url })).await?;
        Ok(result.violations)
    }

    /// Asks the sidecar to quit, then makes sure it has: after 5 seconds it and its
    /// browser are killed. The guard's proxy is closed too. Returns true if the process ended.
    pub async fn close(mut self) -> bool {
        // Either answer, or none, is fine: what matters is that the process ends.
        let _ = tokio::time::timeout(CLOSE_GRACE, self.call("close", json!({}))).await;
        if tokio::time::timeout(CLOSE_GRACE, self.child.wait())
            .await
            .is_err()
        {
            self.kill_tree();
            let _ = self.child.kill().await;
        }
        if let Some(proxy) = self.proxy.take() {
            proxy.close().await;
        }
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    /// On Windows, kills the sidecar and every process it started, browser included.
    fn kill_tree(&self) {
        #[cfg(windows)]
        if let Some(pid) = self.pid {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(not(windows))]
        let _ = self.pid;
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            self.kill_tree();
        }
    }
}

/// Answers the sidecar's guard questions and hands command answers to their callers.
async fn read_loop(
    stdout: ChildStdout,
    guard: Guard,
    writer: mpsc::UnboundedSender<String>,
    pending: Pending,
) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(check) = message.get("check").and_then(Value::as_u64) {
            let method = message
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("GET");
            let url = message
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let allow = guard.check(Layer::Filter, method, url).is_ok();
            // If the sidecar is gone, nobody is waiting for the answer.
            let _ = writer.send(json!({ "check": check, "allow": allow }).to_string());
        } else if let Some(id) = message.get("id").and_then(Value::as_u64) {
            let answer = if message.get("ok") == Some(&Value::Bool(true)) {
                Ok(message.get("result").cloned().unwrap_or(Value::Null))
            } else {
                let error = message.get("error").and_then(Value::as_str);
                Err(error.unwrap_or("unknown error").to_owned())
            };
            if let Some(waiting) = lock(&pending).remove(&id) {
                let _ = waiting.send(answer);
            }
        }
    }
    // The sidecar is gone: dropping the senders tells every caller.
    lock(&pending).clear();
}
