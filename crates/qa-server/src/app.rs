//! `qa app`: the web API plus the page, opened in a plain app window (docs/specs/desktop-app.md).
//!
//! The page is served at `/` with no token. Everything under `/v1` still needs the token, which
//! reaches the page only through the URL fragment, so it is never sent to a server or logged.

use std::collections::hash_map::RandomState;
use std::ffi::OsString;
use std::hash::BuildHasher;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::response::{Html, IntoResponse};
use axum::routing::get;

use crate::runs::RunService;
use crate::serve::{ServeConfig, ServeError, router};
use crate::service::LiveRuns;

/// The page. It lives in the crate so `cargo build` needs nothing else.
const PAGE: &str = include_str!("../ui/index.html");

const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; \
script-src 'unsafe-inline'; font-src https://fonts.gstatic.com; img-src 'self' data:; \
connect-src 'self'; frame-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// A new random token: 32 hex characters from the operating system's random keys.
///
/// `RandomState` is seeded by the OS and every new one differs, so hashing a counter with four of
/// them gives 256 bits that can't be guessed from the port or the time.
#[must_use]
pub fn random_token() -> String {
    use std::fmt::Write as _;
    (0_u64..4)
        .fold(String::new(), |mut text, n| {
            let _ = write!(text, "{:016x}", RandomState::new().hash_one(n));
            text
        })
        .chars()
        .take(32)
        .collect()
}

async fn page() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static(CSP),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        Html(PAGE),
    )
}

/// The page at `/`, and the token-gated API for everything else.
pub fn app_router(service: Arc<dyn RunService>, config: &ServeConfig) -> Router {
    Router::new()
        .route("/", get(page))
        .fallback_service(router(service, config))
}

/// Where Edge and Chrome usually are, best first. `env` reads an environment variable.
#[must_use]
pub fn browser_candidates(env: &dyn Fn(&str) -> Option<OsString>) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for (variable, tail) in [
        (
            "ProgramFiles(x86)",
            r"Microsoft\Edge\Application\msedge.exe",
        ),
        ("ProgramFiles", r"Microsoft\Edge\Application\msedge.exe"),
        ("LOCALAPPDATA", r"Microsoft\Edge\Application\msedge.exe"),
        ("ProgramFiles", r"Google\Chrome\Application\chrome.exe"),
        ("ProgramFiles(x86)", r"Google\Chrome\Application\chrome.exe"),
        ("LOCALAPPDATA", r"Google\Chrome\Application\chrome.exe"),
    ] {
        if let Some(base) = env(variable) {
            found.push(PathBuf::from(base).join(tail));
        }
    }
    found
}

/// The arguments that make Edge or Chrome open `url` as a plain app window.
#[must_use]
pub fn window_args(url: &str, profile: &Path) -> Vec<String> {
    vec![
        format!("--app={url}"),
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        // Edge signs the Windows account into the fresh profile and pops up a sync notice
        "--disable-sync".to_owned(),
    ]
}

/// How `qa app` should run.
#[derive(Debug, Clone)]
pub struct AppOptions {
    /// The port, or 0 for any free one.
    pub port: u16,
    /// The token. `None` makes a random one.
    pub token: Option<String>,
    /// Open the window. With `false` the server just runs.
    pub window: bool,
    /// Edge's or Chrome's profile folder (`%LOCALAPPDATA%\qa\app-profile`).
    pub profile: PathBuf,
}

/// Serves the page and the API, opens the window, and returns when the window closes or on
/// Ctrl+C. Runs still going are cancelled first.
///
/// # Errors
/// [`ServeError`] if the server can't start.
pub async fn run_app(
    runs: Arc<LiveRuns>,
    options: AppOptions,
    on_bound: impl FnOnce(SocketAddr) + Send,
) -> Result<(), ServeError> {
    let token = options.token.unwrap_or_else(random_token);
    let config = ServeConfig {
        addr: SocketAddr::from(([127, 0, 0, 1], options.port)),
        token: token.clone(),
        requests_per_minute: 600,
        request_timeout: Duration::from_secs(30),
    };
    let listener = tokio::net::TcpListener::bind(config.addr)
        .await
        .map_err(|source| ServeError::Bind {
            addr: config.addr,
            source,
        })?;
    let bound = listener.local_addr().map_err(ServeError::Serve)?;
    let service: Arc<dyn RunService> = runs.clone();
    let app = app_router(service, &config).into_make_service_with_connect_info::<SocketAddr>();
    on_bound(bound);

    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let server = tokio::spawn(async move {
        let mut stop = stop_rx;
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = stop.wait_for(|stopped| *stopped).await;
            })
            .await
    });

    if options.window {
        wait_for_window(&format!("http://{bound}/#{token}"), &options.profile).await;
    } else {
        let _ = tokio::signal::ctrl_c().await;
    }
    runs.cancel_all();
    // Give each cancelled run time to write its partial report.
    for _ in 0..60 {
        if runs.running() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let _ = stop_tx.send(true);
    match server.await {
        Ok(Ok(())) | Err(_) => Ok(()),
        Ok(Err(error)) => Err(ServeError::Serve(error)),
    }
}

/// Opens the window and waits until it is closed or Ctrl+C is pressed.
async fn wait_for_window(url: &str, profile: &Path) {
    let browser = browser_candidates(&|name| std::env::var_os(name))
        .into_iter()
        .find(|path| path.is_file());
    let Some(browser) = browser else {
        // No Edge or Chrome: the default browser, which we can't wait on.
        let _ = tokio::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        eprintln!("qa: opened your default browser; press Ctrl+C here to stop the app");
        let _ = tokio::signal::ctrl_c().await;
        return;
    };
    let _ = std::fs::create_dir_all(profile);
    let child = tokio::process::Command::new(browser)
        .args(window_args(url, profile))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    match child {
        Ok(mut child) => {
            tokio::select! {
                _ = child.wait() => {}
                _ = tokio::signal::ctrl_c() => {
                    let _ = child.kill().await;
                }
            }
        }
        Err(error) => {
            eprintln!("qa: cannot open the window ({error}); open the address yourself");
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}
