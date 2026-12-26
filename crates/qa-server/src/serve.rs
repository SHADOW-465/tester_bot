//! The Axum web API behind `qa serve`: start, watch, read and cancel runs over HTTP.
//!
//! It talks only to [`RunService`], so it is tested with a fake and the real pipeline plugs in
//! behind the trait. Order of checks for every request except `/health*`: rate limit, then token.
//! Nothing here logs, and no error body ever holds the token, a document's text or a run's code.
#![allow(clippy::needless_pass_by_value)]

use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::runs::{RunService, RunStatus, StartError, StartRun};

/// The shortest token the server accepts, in characters.
const MIN_TOKEN_CHARS: usize = 16;
/// The largest request body, in bytes (1 MiB).
const MAX_BODY: usize = 1024 * 1024;
/// The rate-limit window.
const WINDOW: Duration = Duration::from_secs(60);
/// The most client IPs tracked at once; keeps the limiter's memory bounded.
const MAX_TRACKED: usize = 10_000;

/// How the web API listens and protects itself.
#[derive(Clone)]
pub struct ServeConfig {
    /// Where to listen. Default `127.0.0.1:8080`.
    pub addr: SocketAddr,
    /// The bearer token. Never logged and never put in an error message.
    pub token: String,
    /// Requests allowed per client IP per minute (except `/health*`). Default 30.
    pub requests_per_minute: u32,
    /// A handler that takes longer than this gets `504`. Default 30 seconds.
    pub request_timeout: Duration,
}

impl Default for ServeConfig {
    fn default() -> Self {
        Self {
            addr: SocketAddr::from(([127, 0, 0, 1], 8080)),
            token: String::new(),
            requests_per_minute: 30,
            request_timeout: Duration::from_secs(30),
        }
    }
}

impl std::fmt::Debug for ServeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServeConfig")
            .field("addr", &self.addr)
            .field("token", &"<hidden>")
            .field("requests_per_minute", &self.requests_per_minute)
            .field("request_timeout", &self.request_timeout)
            .finish()
    }
}

/// Why the web API could not start. No message holds the token.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// No token was given.
    #[error("no API token: set QA_API_TOKEN or pass --token-file")]
    NoToken,
    /// The token is empty or shorter than 16 characters.
    #[error("the API token is too weak: it needs at least 16 characters")]
    WeakToken,
    /// The token file could not be read.
    #[error("cannot read the token file: {0}")]
    TokenFile(std::io::Error),
    /// The address could not be bound.
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        /// The address that was asked for.
        addr: SocketAddr,
        /// The operating system's reason.
        source: std::io::Error,
    },
    /// The server stopped with an I/O error.
    #[error("the server stopped with an error: {0}")]
    Serve(std::io::Error),
}

/// Finds the API token: `QA_API_TOKEN` from `env`, else the first line of `token_file`.
///
/// # Errors
/// [`ServeError::NoToken`] if neither is given, [`ServeError::WeakToken`] if the token is empty
/// or shorter than 16 characters, [`ServeError::TokenFile`] if the file can't be read.
pub fn load_token(
    env: &dyn Fn(&str) -> Option<String>,
    token_file: Option<&FsPath>,
) -> Result<String, ServeError> {
    let from_env = env("QA_API_TOKEN").map(|v| v.trim().to_owned());
    let token = match (from_env, token_file) {
        (Some(value), _) if !value.is_empty() => value,
        (_, Some(path)) => {
            let text = std::fs::read_to_string(path).map_err(ServeError::TokenFile)?;
            text.lines().next().unwrap_or_default().trim().to_owned()
        }
        _ => return Err(ServeError::NoToken),
    };
    if token.chars().count() < MIN_TOKEN_CHARS {
        return Err(ServeError::WeakToken);
    }
    Ok(token)
}

struct AppState {
    service: Arc<dyn RunService>,
    token_digest: Vec<u8>,
    limiter: Mutex<Limiter>,
    requests_per_minute: u32,
    timeout: Duration,
}

/// A fixed one-minute window per client IP. Idle entries are dropped when the table is full.
#[derive(Default)]
struct Limiter {
    hits: HashMap<IpAddr, (Instant, u32)>,
}

impl Limiter {
    /// `Ok` if the call is allowed, else `Err(seconds until the window ends)`.
    fn check(&mut self, ip: IpAddr, now: Instant, limit: u32) -> Result<(), u64> {
        if self.hits.len() >= MAX_TRACKED {
            self.hits
                .retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
        }
        if self.hits.len() >= MAX_TRACKED && !self.hits.contains_key(&ip) {
            return Err(WINDOW.as_secs());
        }
        let entry = self.hits.entry(ip).or_insert((now, 0));
        let age = now.duration_since(entry.0);
        if age >= WINDOW {
            *entry = (now, 0);
        }
        if entry.1 >= limit {
            return Err(WINDOW.saturating_sub(age).as_secs() + 1);
        }
        entry.1 += 1;
        Ok(())
    }
}

/// Builds the web API around `service`.
///
/// The router needs the server to be started with connection info (as [`serve`] does) to rate
/// limit per client IP; without it every caller shares one bucket.
pub fn router(service: Arc<dyn RunService>, config: &ServeConfig) -> Router {
    let state = Arc::new(AppState {
        service,
        token_digest: Sha256::digest(config.token.as_bytes()).to_vec(),
        limiter: Mutex::new(Limiter::default()),
        requests_per_minute: config.requests_per_minute,
        timeout: config.request_timeout,
    });
    let ok = || async { Json(json!({ "status": "ok" })) };
    Router::new()
        .route("/health", get(ok))
        .route("/health/live", get(ok))
        .route("/health/ready", get(ok))
        .route("/v1/runs", post(start_run).get(list_runs))
        .route("/v1/app", get(app_info))
        .route("/v1/runs/{id}", get(get_status))
        .route("/v1/runs/{id}/report", get(get_report))
        .route("/v1/runs/{id}/cancel", post(cancel_run))
        .fallback(|| async { error(StatusCode::NOT_FOUND, "not found") })
        .layer(middleware::from_fn_with_state(state.clone(), gate))
        .layer(middleware::from_fn_with_state(state.clone(), with_timeout))
        .with_state(state)
}

/// Binds `config.addr` and serves until `shutdown` completes, then drains and returns.
/// `on_bound` gets the real address once the server is listening (so tests can use port 0).
///
/// # Errors
/// [`ServeError::NoToken`] or [`ServeError::WeakToken`] if the token is missing or shorter than
/// 16 characters, [`ServeError::Bind`] if the address can't be bound, or [`ServeError::Serve`]
/// if the server fails while running.
pub async fn serve(
    service: Arc<dyn RunService>,
    config: ServeConfig,
    on_bound: impl FnOnce(SocketAddr) + Send,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    if config.token.is_empty() {
        return Err(ServeError::NoToken);
    }
    if config.token.chars().count() < MIN_TOKEN_CHARS {
        return Err(ServeError::WeakToken);
    }
    let listener = tokio::net::TcpListener::bind(config.addr)
        .await
        .map_err(|source| ServeError::Bind {
            addr: config.addr,
            source,
        })?;
    let bound = listener.local_addr().map_err(ServeError::Serve)?;
    let app = router(service, &config).into_make_service_with_connect_info::<SocketAddr>();
    on_bound(bound);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
        .map_err(ServeError::Serve)
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn is_health(path: &str) -> bool {
    matches!(path, "/health" | "/health/live" | "/health/ready")
}

/// `1` to `40` characters of `0-9`, `A-Z`, `a-z` and `-`. Anything else can't be a run ID.
fn valid_id(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The token from `Authorization: Bearer <token>`, if the header has that shape.
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, rest) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then_some(rest.trim())
}

/// Compares SHA-256 digests byte by byte with no early exit.
fn authorized(expected: &[u8], headers: &HeaderMap) -> bool {
    let given = bearer(headers);
    let digest = Sha256::digest(given.unwrap_or_default().as_bytes());
    let diff = digest
        .iter()
        .zip(expected)
        .fold(expected.len() ^ digest.len(), |acc, (a, b)| {
            acc | usize::from(a ^ b)
        });
    diff == 0 && given.is_some()
}

/// Rate limit first (so guessing tokens is limited too), then the token. `/health*` skips both.
async fn gate(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    if is_health(req.uri().path()) {
        return next.run(req).await;
    }
    let ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::from([0, 0, 0, 0]), |c| c.0.ip());
    let verdict = state
        .limiter
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .check(ip, Instant::now(), state.requests_per_minute);
    if let Err(retry_after) = verdict {
        let mut response = error(StatusCode::TOO_MANY_REQUESTS, "too many requests");
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(retry_after));
        return response;
    }
    if !authorized(&state.token_digest, req.headers()) {
        let mut response = error(StatusCode::UNAUTHORIZED, "unauthorized");
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        return response;
    }
    next.run(req).await
}

async fn with_timeout(State(state): State<Arc<AppState>>, req: Request, next: Next) -> Response {
    tokio::time::timeout(state.timeout, next.run(req))
        .await
        .unwrap_or_else(|_| error(StatusCode::GATEWAY_TIMEOUT, "timed out"))
}

/// Runs a (blocking) service call off the async threads, so the timeout can still fire.
async fn call<T: Send + 'static>(
    state: &AppState,
    f: impl FnOnce(&dyn RunService) -> T + Send + 'static,
) -> Result<T, Response> {
    let service = Arc::clone(&state.service);
    tokio::task::spawn_blocking(move || f(service.as_ref()))
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "internal error"))
}

async fn start_run(State(state): State<Arc<AppState>>, headers: HeaderMap, body: Body) -> Response {
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.trim()
                .to_ascii_lowercase()
                .starts_with("application/json")
        });
    if !is_json {
        return error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "content type must be application/json",
        );
    }
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
        return error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large");
    };
    let request = match serde_json::from_slice::<StartRun>(&bytes) {
        Ok(request) => request,
        Err(e) if e.is_data() => {
            return error(StatusCode::UNPROCESSABLE_ENTITY, "invalid request fields");
        }
        Err(_) => return error(StatusCode::BAD_REQUEST, "invalid JSON"),
    };
    match call(&state, move |s| s.start(request)).await {
        Ok(Ok(id)) => (StatusCode::ACCEPTED, Json(json!({ "id": id }))).into_response(),
        Ok(Err(StartError::Busy)) => {
            let mut response = error(StatusCode::TOO_MANY_REQUESTS, &StartError::Busy.to_string());
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
            response
        }
        Ok(Err(StartError::Invalid(message))) => error(StatusCode::BAD_REQUEST, &message),
        Err(response) => response,
    }
}

async fn list_runs(State(state): State<Arc<AppState>>) -> Response {
    match call(&state, <dyn RunService>::list).await {
        Ok(runs) => Json(runs).into_response(),
        Err(response) => response,
    }
}

async fn app_info(State(state): State<Arc<AppState>>) -> Response {
    match call(&state, <dyn RunService>::info).await {
        Ok(info) => Json(info).into_response(),
        Err(response) => response,
    }
}

async fn get_status(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    if !valid_id(&id) {
        return error(StatusCode::NOT_FOUND, "not found");
    }
    match call(&state, move |s| s.status(&id)).await {
        Ok(Some(status)) => Json::<RunStatus>(status).into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "not found"),
        Err(response) => response,
    }
}

async fn get_report(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    if !valid_id(&id) {
        return error(StatusCode::NOT_FOUND, "not found");
    }
    match call(&state, move |s| s.report(&id)).await {
        Ok(Some(html)) => (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (
                    header::CONTENT_SECURITY_POLICY,
                    "default-src 'none'; style-src 'unsafe-inline'; img-src data:",
                ),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            html,
        )
            .into_response(),
        Ok(None) => error(StatusCode::NOT_FOUND, "not found"),
        Err(response) => response,
    }
}

async fn cancel_run(State(state): State<Arc<AppState>>, Path(id): Path<String>) -> Response {
    if !valid_id(&id) {
        return error(StatusCode::NOT_FOUND, "not found");
    }
    match call(&state, move |s| s.cancel(&id)).await {
        Ok(true) => (StatusCode::ACCEPTED, Json(json!({ "cancelled": true }))).into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, "not found"),
        Err(response) => response,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_counts_per_ip_and_drops_idle_entries() {
        let mut limiter = Limiter::default();
        let now = Instant::now();
        let a = IpAddr::from([10, 0, 0, 1]);
        let b = IpAddr::from([10, 0, 0, 2]);
        assert!(limiter.check(a, now, 2).is_ok());
        assert!(limiter.check(a, now, 2).is_ok());
        assert!(limiter.check(a, now, 2).is_err());
        assert!(limiter.check(b, now, 2).is_ok());
        assert!(limiter.check(a, now + WINDOW, 2).is_ok());

        let mut full = Limiter::default();
        for n in 0..MAX_TRACKED {
            let ip = IpAddr::from(u32::try_from(n).unwrap_or(0).to_be_bytes());
            full.hits.insert(ip, (now, 1));
        }
        assert!(full.check(b, now, 5).is_err(), "full and nothing idle");
        assert!(
            full.check(b, now + WINDOW, 5).is_ok(),
            "idle entries dropped"
        );
        assert_eq!(full.hits.len(), 1);
    }

    #[test]
    fn valid_ids() {
        assert!(valid_id("20261225120000-2"));
        assert!(!valid_id(""));
        assert!(!valid_id("a/b"));
        assert!(!valid_id(".."));
        assert!(!valid_id(&"x".repeat(41)));
    }
}
