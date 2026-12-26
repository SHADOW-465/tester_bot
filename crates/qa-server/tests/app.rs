//! Tests for `qa app` (docs/specs/desktop-app.md, criteria 1 and 2). The page is served by a real
//! local server; the run service is a fake.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use qa_server::app::{app_router, browser_candidates, random_token, window_args};
use qa_server::runs::{RunService, RunStatus, RunSummary, StartError, StartRun};
use qa_server::serve::ServeConfig;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

struct Fake;

impl RunService for Fake {
    fn start(&self, _request: StartRun) -> Result<String, StartError> {
        Ok("run-1".to_owned())
    }
    fn status(&self, _id: &str) -> Option<RunStatus> {
        None
    }
    fn report(&self, _id: &str) -> Option<String> {
        None
    }
    fn cancel(&self, _id: &str) -> bool {
        false
    }
    fn list(&self) -> Vec<RunSummary> {
        vec![RunSummary {
            id: "20261226090000".to_owned(),
            state: "completed".to_owned(),
            note: None,
            report_ready: true,
            url: Some("http://localhost:3000/".to_owned()),
            started_at: Some("2026-12-26T09:00:00Z".to_owned()),
        }]
    }
    fn info(&self) -> serde_json::Value {
        serde_json::json!({"version": "0.1.0", "chromium": true})
    }
}

/// A bare service: only the four required methods.
struct Bare;

impl RunService for Bare {
    fn start(&self, _request: StartRun) -> Result<String, StartError> {
        Err(StartError::Busy)
    }
    fn status(&self, _id: &str) -> Option<RunStatus> {
        None
    }
    fn report(&self, _id: &str) -> Option<String> {
        None
    }
    fn cancel(&self, _id: &str) -> bool {
        false
    }
}

async fn serve(service: Arc<dyn RunService>) -> SocketAddr {
    let config = ServeConfig {
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        token: TOKEN.to_owned(),
        requests_per_minute: 1000,
        request_timeout: std::time::Duration::from_secs(30),
    };
    let listener = tokio::net::TcpListener::bind(config.addr).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = app_router(service, &config).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await });
    addr
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

#[tokio::test]
async fn c1_3_the_page_needs_no_token_but_the_api_does() {
    let addr = serve(Arc::new(Fake)).await;
    let page = client()
        .get(format!("http://{addr}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), 200);
    assert!(
        page.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let csp = page.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(csp.contains("frame-ancestors 'none'") && csp.contains("default-src 'self'"));
    let body = page.text().await.unwrap();
    assert!(body.contains("Website QA"), "the page is served");
    assert!(!body.contains(TOKEN), "the token is never in the page");
    for path in ["/v1/runs", "/v1/app", "/v1/runs/run-1"] {
        let r = client()
            .get(format!("http://{addr}{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "{path}");
    }
}

#[tokio::test]
async fn c2_1_and_2_2_the_list_and_the_info_need_the_token_and_work() {
    let addr = serve(Arc::new(Fake)).await;
    let get = |path: &str| {
        client()
            .get(format!("http://{addr}{path}"))
            .bearer_auth(TOKEN)
            .send()
    };
    let runs: serde_json::Value = get("/v1/runs").await.unwrap().json().await.unwrap();
    assert_eq!(runs[0]["id"], "20261226090000");
    assert_eq!(runs[0]["url"], "http://localhost:3000/");
    assert_eq!(runs[0]["report_ready"], true);
    let info: serde_json::Value = get("/v1/app").await.unwrap().json().await.unwrap();
    assert_eq!(info["chromium"], true);
    assert!(!runs.to_string().contains(TOKEN) && !info.to_string().contains(TOKEN));
}

#[tokio::test]
async fn c2_4_a_service_without_them_answers_empty() {
    let addr = serve(Arc::new(Bare)).await;
    let get = |path: &str| {
        client()
            .get(format!("http://{addr}{path}"))
            .bearer_auth(TOKEN)
            .send()
    };
    let runs: serde_json::Value = get("/v1/runs").await.unwrap().json().await.unwrap();
    assert_eq!(runs, serde_json::json!([]));
    let info: serde_json::Value = get("/v1/app").await.unwrap().json().await.unwrap();
    assert_eq!(info, serde_json::json!({}));
}

#[test]
fn c1_2_tokens_are_long_hex_and_never_repeat() {
    let a = random_token();
    let b = random_token();
    assert_eq!(a.len(), 32);
    assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(a, b);
}

#[test]
fn c1_5_edge_is_tried_before_chrome_and_the_window_is_a_plain_app() {
    let env = |name: &str| match name {
        "ProgramFiles(x86)" => Some(OsString::from(r"C:\Program Files (x86)")),
        "ProgramFiles" => Some(OsString::from(r"C:\Program Files")),
        _ => None,
    };
    let found = browser_candidates(&env);
    assert!(
        found[0]
            .to_string_lossy()
            .ends_with(r"Edge\Application\msedge.exe")
    );
    assert!(found.iter().any(|p| {
        p.to_string_lossy()
            .ends_with(r"Chrome\Application\chrome.exe")
    }));
    let args = window_args(
        "http://127.0.0.1:5000/#abc",
        Path::new(r"C:\cache\app-profile"),
    );
    assert_eq!(args[0], "--app=http://127.0.0.1:5000/#abc");
    assert!(args.contains(&r"--user-data-dir=C:\cache\app-profile".to_owned()));
    assert_eq!(PathBuf::from(&found[0]).file_name().unwrap(), "msedge.exe");
}
