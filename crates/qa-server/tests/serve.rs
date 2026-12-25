//! Acceptance tests for the web API (spec `docs/specs/qa-server.md`, section 5, criteria 5.1 to 5.5).
//! A real server on `127.0.0.1:0` with a fake `RunService`, called over HTTP with `reqwest`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use qa_server::runs::{RunService, RunStatus, StartError, StartRun};
use qa_server::serve::{ServeConfig, ServeError, load_token, serve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

const TOKEN: &str = "a-long-enough-test-token-1234";

#[derive(Clone, Copy)]
enum Mode {
    Normal,
    Busy,
    Invalid,
    Slow,
}

struct Fake {
    mode: Mode,
    calls: AtomicUsize,
    started: Mutex<Vec<StartRun>>,
}

impl Fake {
    fn new(mode: Mode) -> Arc<Self> {
        Arc::new(Self {
            mode,
            calls: AtomicUsize::new(0),
            started: Mutex::new(Vec::new()),
        })
    }
}

impl RunService for Fake {
    fn start(&self, request: StartRun) -> Result<String, StartError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match self.mode {
            Mode::Busy => Err(StartError::Busy),
            Mode::Invalid => Err(StartError::Invalid("the document has no base_url".into())),
            _ => {
                self.started.lock().unwrap().push(request);
                Ok("run-1".into())
            }
        }
    }

    fn status(&self, id: &str) -> Option<RunStatus> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if matches!(self.mode, Mode::Slow) {
            std::thread::sleep(Duration::from_millis(1500));
        }
        (id == "run-1" || id == "done-1").then(|| RunStatus {
            id: id.to_owned(),
            state: (if id == "done-1" {
                "completed"
            } else {
                "running"
            })
            .into(),
            note: None,
            report_ready: id == "done-1",
        })
    }

    fn report(&self, id: &str) -> Option<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        (id == "done-1").then(|| "<html><body>report</body></html>".to_owned())
    }

    fn cancel(&self, id: &str) -> bool {
        self.calls.fetch_add(1, Ordering::SeqCst);
        id == "run-1"
    }
}

struct Server {
    base: String,
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    handle: tokio::task::JoinHandle<Result<(), ServeError>>,
}

impl Server {
    async fn shutdown(mut self) -> Result<(), ServeError> {
        self.stop.take().unwrap().send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), self.handle)
            .await
            .expect("server drained within 10 s")
            .unwrap()
    }
}

fn config(requests_per_minute: u32, request_timeout: Duration) -> ServeConfig {
    ServeConfig {
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        token: TOKEN.to_owned(),
        requests_per_minute,
        request_timeout,
    }
}

async fn start_with(fake: &Arc<Fake>, config: ServeConfig) -> Server {
    let (bound_tx, bound_rx) = oneshot::channel();
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let service: Arc<dyn RunService> = fake.clone();
    let handle = tokio::spawn(serve(
        service,
        config,
        move |addr| {
            bound_tx.send(addr).unwrap();
        },
        async move {
            let _ = stop_rx.await;
        },
    ));
    let addr = bound_rx.await.expect("server reported its address");
    Server {
        base: format!("http://{addr}"),
        addr,
        stop: Some(stop_tx),
        handle,
    }
}

async fn start(fake: &Arc<Fake>) -> Server {
    start_with(fake, config(1000, Duration::from_secs(30))).await
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn auth() -> String {
    format!("Bearer {TOKEN}")
}

async fn get(server: &Server, path: &str) -> reqwest::Response {
    client()
        .get(format!("{}{path}", server.base))
        .header("authorization", auth())
        .send()
        .await
        .unwrap()
}

async fn post_json(server: &Server, path: &str, body: String) -> reqwest::Response {
    client()
        .post(format!("{}{path}", server.base))
        .header("authorization", auth())
        .header("content-type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap()
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap()
}

// ---- 5.1 start a run ----

#[tokio::test]
async fn c5_1_post_runs_starts_a_run_and_answers_202_with_the_id() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let body = r#"{"doc":"the doc","url":"http://localhost:4000","no_ai":true,"code":"abc"}"#;
    let response = post_json(&server, "/v1/runs", body.to_owned()).await;
    assert_eq!(response.status(), 202);
    assert_eq!(
        json(&response.text().await.unwrap()),
        json(r#"{"id":"run-1"}"#)
    );
    let started = fake.started.lock().unwrap().clone();
    assert_eq!(
        started,
        vec![StartRun {
            doc: "the doc".into(),
            url: Some("http://localhost:4000".into()),
            no_ai: true,
            code: Some("abc".into()),
        }]
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_1_unknown_fields_such_as_a_file_path_are_refused() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let response = post_json(
        &server,
        "/v1/runs",
        r#"{"doc":"x","path":"/etc/passwd"}"#.into(),
    )
    .await;
    assert_eq!(response.status(), 422);
    assert!(json(&response.text().await.unwrap())["error"].is_string());
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_1_bad_json_is_400_and_wrong_content_type_is_415() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let bad = post_json(&server, "/v1/runs", "{not json".into()).await;
    assert_eq!(bad.status(), 400);
    assert!(json(&bad.text().await.unwrap())["error"].is_string());

    let text = client()
        .post(format!("{}/v1/runs", server.base))
        .header("authorization", auth())
        .header("content-type", "text/plain")
        .body(r#"{"doc":"x"}"#.to_owned())
        .send()
        .await
        .unwrap();
    assert_eq!(text.status(), 415);
    assert!(json(&text.text().await.unwrap())["error"].is_string());
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_1_body_over_1_mib_is_413() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let big = "x".repeat(2 * 1024 * 1024);
    let response = post_json(&server, "/v1/runs", format!(r#"{{"doc":"{big}"}}"#)).await;
    assert_eq!(response.status(), 413);
    assert!(json(&response.text().await.unwrap())["error"].is_string());
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_1_invalid_request_is_400_with_the_service_message() {
    let fake = Fake::new(Mode::Invalid);
    let server = start(&fake).await;
    let response = post_json(&server, "/v1/runs", r#"{"doc":"x"}"#.into()).await;
    assert_eq!(response.status(), 400);
    assert_eq!(
        json(&response.text().await.unwrap()),
        json(r#"{"error":"the document has no base_url"}"#)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_1_busy_is_429_with_retry_after_5() {
    let fake = Fake::new(Mode::Busy);
    let server = start(&fake).await;
    let response = post_json(&server, "/v1/runs", r#"{"doc":"x"}"#.into()).await;
    assert_eq!(response.status(), 429);
    assert_eq!(response.headers()["retry-after"], "5");
    assert!(json(&response.text().await.unwrap())["error"].is_string());
    server.shutdown().await.unwrap();
}

// ---- 5.2 status, report, cancel ----

#[tokio::test]
async fn c5_2_status_is_200_with_the_run_status_and_404_for_unknown() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let response = get(&server, "/v1/runs/run-1").await;
    assert_eq!(response.status(), 200);
    assert_eq!(
        json(&response.text().await.unwrap()),
        json(r#"{"id":"run-1","state":"running","note":null,"report_ready":false}"#)
    );
    assert_eq!(get(&server, "/v1/runs/nope").await.status(), 404);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_2_report_is_html_with_a_locked_down_csp_once_it_exists() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let response = get(&server, "/v1/runs/done-1/report").await;
    assert_eq!(response.status(), 200);
    let headers = response.headers().clone();
    assert_eq!(headers["content-type"], "text/html; charset=utf-8");
    assert_eq!(
        headers["content-security-policy"],
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:"
    );
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(
        response.text().await.unwrap(),
        "<html><body>report</body></html>"
    );
    // A run with no report yet, and a run that doesn't exist, are both 404.
    assert_eq!(get(&server, "/v1/runs/run-1/report").await.status(), 404);
    assert_eq!(get(&server, "/v1/runs/nope/report").await.status(), 404);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_2_cancel_is_202_for_a_running_run_and_404_otherwise() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let ok = post_json(&server, "/v1/runs/run-1/cancel", String::new()).await;
    assert_eq!(ok.status(), 202);
    assert_eq!(
        json(&ok.text().await.unwrap()),
        json(r#"{"cancelled":true}"#)
    );
    let missing = post_json(&server, "/v1/runs/nope/cancel", String::new()).await;
    assert_eq!(missing.status(), 404);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_2_ids_that_are_not_plain_are_404_and_never_reach_the_service() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let long = "x".repeat(41);
    for id in ["a%2Fb", "a%5Cb", "a.b", "run%00", "%2e%2e", long.as_str()] {
        for path in [format!("/v1/runs/{id}"), format!("/v1/runs/{id}/report")] {
            assert_eq!(get(&server, &path).await.status(), 404, "{path}");
        }
        let cancel = post_json(&server, &format!("/v1/runs/{id}/cancel"), String::new()).await;
        assert_eq!(cancel.status(), 404, "cancel {id}");
    }
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);

    // A literal `..` in the path, sent raw so the client can't tidy it up.
    let mut stream = tokio::net::TcpStream::connect(server.addr).await.unwrap();
    let request = format!(
        "GET /v1/runs/../x HTTP/1.1\r\nHost: localhost\r\nAuthorization: {}\r\nConnection: close\r\n\r\n",
        auth()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    assert!(reply.starts_with("HTTP/1.1 404"), "{reply}");
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    server.shutdown().await.unwrap();
}

// ---- 5.3 token ----

#[tokio::test]
async fn c5_3_health_answers_without_a_token() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    for path in ["/health", "/health/live", "/health/ready"] {
        let response = client()
            .get(format!("{}{path}", server.base))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{path}");
        assert_eq!(
            json(&response.text().await.unwrap()),
            json(r#"{"status":"ok"}"#)
        );
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_3_wrong_token_is_401() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    for header in [
        "Bearer wrong-token-of-some-length",
        "Bearer ",
        "Basic dXNlcjpwYXNz",
        TOKEN, // no scheme
    ] {
        let response = client()
            .get(format!("{}/v1/runs/run-1", server.base))
            .header("authorization", header)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{header}");
        assert_eq!(response.headers()["www-authenticate"], "Bearer");
    }
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_3_missing_token_is_401_with_the_same_body_as_a_wrong_one() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let missing = client()
        .get(format!("{}/v1/runs/run-1", server.base))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 401);
    assert_eq!(missing.headers()["www-authenticate"], "Bearer");
    let missing_body = missing.text().await.unwrap();

    let wrong = client()
        .get(format!("{}/v1/runs/run-1", server.base))
        .header("authorization", "Bearer not-the-right-token-at-all")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 401);
    assert_eq!(wrong.text().await.unwrap(), missing_body);
    assert!(!missing_body.contains(TOKEN));

    // Unknown paths and POSTs need the token too.
    let unknown = client()
        .get(format!("{}/nothing/here", server.base))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 401);
    let post = client()
        .post(format!("{}/v1/runs", server.base))
        .header("content-type", "application/json")
        .body(r#"{"doc":"x"}"#.to_owned())
        .send()
        .await
        .unwrap();
    assert_eq!(post.status(), 401);
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_3_the_right_token_is_accepted_whatever_the_scheme_case() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    let response = client()
        .get(format!("{}/v1/runs/run-1", server.base))
        .header("authorization", format!("bearer {TOKEN}"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    server.shutdown().await.unwrap();
}

fn env_with(token: Option<&'static str>) -> impl Fn(&str) -> Option<String> {
    move |name| {
        if name == "QA_API_TOKEN" {
            token.map(str::to_owned)
        } else {
            None
        }
    }
}

fn temp_file(name: &str, content: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("qa-serve-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    path
}

#[test]
fn c5_3_token_comes_from_the_environment() {
    let token = load_token(&env_with(Some("0123456789abcdef")), None).unwrap();
    assert_eq!(token, "0123456789abcdef");
}

#[test]
fn c5_3_token_file_first_line_is_used_and_crlf_is_stripped() {
    let lf = temp_file("lf.txt", "0123456789abcdef\nsecond line\n");
    assert_eq!(
        load_token(&env_with(None), Some(&lf)).unwrap(),
        "0123456789abcdef"
    );
    let crlf = temp_file("crlf.txt", "0123456789abcdef\r\nsecond line\r\n");
    assert_eq!(
        load_token(&env_with(None), Some(&crlf)).unwrap(),
        "0123456789abcdef"
    );
    let bare = temp_file("bare.txt", "0123456789abcdef");
    assert_eq!(
        load_token(&env_with(None), Some(&bare)).unwrap(),
        "0123456789abcdef"
    );
}

#[test]
fn c5_3_the_environment_wins_over_the_file() {
    let file = temp_file("both.txt", "file-token-0123456789\n");
    let token = load_token(&env_with(Some("env-token-0123456789")), Some(&file)).unwrap();
    assert_eq!(token, "env-token-0123456789");
}

#[test]
fn c5_3_no_token_is_refused() {
    assert!(matches!(
        load_token(&env_with(None), None),
        Err(ServeError::NoToken)
    ));
    assert!(matches!(
        load_token(&env_with(Some("")), None),
        Err(ServeError::NoToken)
    ));
}

#[test]
fn c5_3_short_or_empty_token_is_refused_without_echoing_it() {
    let err = load_token(&env_with(Some("short-secret")), None).unwrap_err();
    assert!(matches!(err, ServeError::WeakToken));
    assert!(!err.to_string().contains("short-secret"));
    let empty = temp_file("empty.txt", "");
    assert!(matches!(
        load_token(&env_with(None), Some(&empty)),
        Err(ServeError::WeakToken)
    ));
    let short = temp_file("short.txt", "fifteen-chars-x\r\n");
    assert!(matches!(
        load_token(&env_with(None), Some(&short)),
        Err(ServeError::WeakToken)
    ));
}

#[test]
fn c5_3_a_missing_token_file_is_an_error() {
    let missing = std::env::temp_dir().join("qa-serve-tests-no-such-file.txt");
    assert!(matches!(
        load_token(&env_with(None), Some(&missing)),
        Err(ServeError::TokenFile(_))
    ));
}

#[tokio::test]
async fn c5_3_the_server_refuses_to_start_without_a_usable_token() {
    for (token, weak) in [("", false), ("too-short", true)] {
        let fake = Fake::new(Mode::Normal);
        let service: Arc<dyn RunService> = fake;
        let mut cfg = config(30, Duration::from_secs(30));
        cfg.token = token.to_owned();
        let result = serve(
            service,
            cfg,
            |_| panic!("must not start listening"),
            std::future::pending(),
        )
        .await;
        match result {
            Err(ServeError::WeakToken) if weak => {}
            Err(ServeError::NoToken) if !weak => {}
            other => panic!("unexpected result: {other:?}"),
        }
    }
}

#[test]
fn c5_3_config_debug_does_not_show_the_token() {
    let cfg = config(30, Duration::from_secs(30));
    assert!(!format!("{cfg:?}").contains(TOKEN));
}

// ---- 5.4 limits and timeouts ----

#[tokio::test]
async fn c5_4_request_n_plus_1_in_a_minute_is_429_and_health_is_not_limited() {
    let fake = Fake::new(Mode::Normal);
    let server = start_with(&fake, config(3, Duration::from_secs(30))).await;
    for n in 1..=3 {
        assert_eq!(
            get(&server, "/v1/runs/run-1").await.status(),
            200,
            "request {n}"
        );
    }
    let limited = get(&server, "/v1/runs/run-1").await;
    assert_eq!(limited.status(), 429);
    let retry: u64 = limited.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=61).contains(&retry), "retry-after {retry}");

    // Unauthenticated callers use up the same budget, so guessing tokens is limited too.
    let guess = client()
        .get(format!("{}/v1/runs/run-1", server.base))
        .header("authorization", "Bearer guess-guess-guess-guess")
        .send()
        .await
        .unwrap();
    assert_eq!(guess.status(), 429);

    for _ in 0..10 {
        let health = client()
            .get(format!("{}/health", server.base))
            .send()
            .await
            .unwrap();
        assert_eq!(health.status(), 200);
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn c5_4_a_slow_handler_gets_504() {
    let fake = Fake::new(Mode::Slow);
    let server = start_with(&fake, config(1000, Duration::from_millis(200))).await;
    let response = get(&server, "/v1/runs/run-1").await;
    assert_eq!(response.status(), 504);
    assert_eq!(
        json(&response.text().await.unwrap()),
        json(r#"{"error":"timed out"}"#)
    );
    // Fast requests still work.
    assert_eq!(get(&server, "/v1/runs/nope/report").await.status(), 404);
    server.shutdown().await.unwrap();
}

// ---- 5.5 listening and shutdown ----

#[test]
fn c5_5_the_default_address_is_loopback_not_all_interfaces() {
    let cfg = ServeConfig::default();
    assert!(cfg.addr.ip().is_loopback());
    assert_eq!(cfg.addr.port(), 8080);
    assert_eq!(cfg.requests_per_minute, 30);
    assert_eq!(cfg.request_timeout, Duration::from_secs(30));
}

#[tokio::test]
async fn c5_5_serve_listens_on_the_given_address_and_stops_cleanly() {
    let fake = Fake::new(Mode::Normal);
    let server = start(&fake).await;
    assert!(server.addr.ip().is_loopback());
    assert_ne!(server.addr.port(), 0);
    let addr = server.addr;
    assert_eq!(get(&server, "/v1/runs/run-1").await.status(), 200);
    server.shutdown().await.unwrap();
    assert!(
        tokio::net::TcpStream::connect(addr).await.is_err(),
        "the port is closed after shutdown"
    );
}

#[tokio::test]
async fn c5_5_an_address_already_in_use_is_a_bind_error() {
    let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut cfg = config(30, Duration::from_secs(30));
    cfg.addr = taken.local_addr().unwrap();
    let fake = Fake::new(Mode::Normal);
    let service: Arc<dyn RunService> = fake;
    let result = serve(service, cfg, |_| {}, std::future::pending()).await;
    match result {
        Err(err @ ServeError::Bind { .. }) => assert!(!err.to_string().contains(TOKEN)),
        other => panic!("unexpected result: {other:?}"),
    }
}
