//! A local fixture site for the pipeline tests: a login flow, a few deliberate flaws, an outside
//! host that must never be reached, and a page that never answers (for the Ctrl+C test).
#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    missing_docs
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use qa_llm::EnvSource;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const EMAIL: &str = "owner@example.test";
pub const PASSWORD: &str = "correct-horse-7";

pub type Log = Arc<Mutex<Vec<String>>>;

pub struct Site {
    pub url: String,
    pub host_port: String,
    pub log: Log,
    pub outside_log: Log,
    pub outside_port: u16,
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
    (
        head.lines().next().unwrap_or_default().to_owned(),
        head,
        body,
    )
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
    if path == "/hang" {
        tokio::time::sleep(std::time::Duration::from_secs(120)).await;
        return;
    }
    let logged_in = head.to_ascii_lowercase().contains("session=s3cr3t-value");
    let response = match (method.as_str(), path.as_str()) {
        ("GET", "/") => {
            let body = format!(
                "<h1>Home</h1><a href=\"/about\">About</a> <a href=\"/login\">Log in</a> <a href=\"/logout\">Log out</a> <a href=\"/more\">More</a>\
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
        ("GET", "/more") => reply(
            "200 OK",
            &[HTML],
            &page("More", "<h1>More</h1><a href=\"/about\">About</a>"),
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
            if body.contains("email=owner%40example.test")
                && body.contains(&format!("password={PASSWORD}"))
            {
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

pub async fn start_site() -> Site {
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
        url: format!("http://localhost:{port}/"),
        host_port: format!("localhost:{port}"),
        log,
        outside_log,
        outside_port,
    }
}

/// A test document for `base_url`, in full or read mode, that passes the linter.
pub fn doc(base_url: &str, mode: &str) -> String {
    let host = base_url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let host = host.split('/').next().unwrap_or(host);
    format!(
        "---\n\
         app: Fixture App\n\
         version: \"1.0.0\"\n\
         base_url: {base_url}\n\
         mode: {mode}\n\
         app_type:\n  - saas\n\
         factors:\n  - login\n\
         allowed_hosts:\n  - {host}\n\
         test_accounts:\n  user:\n    - QA_TEST_EMAIL\n    - QA_TEST_PASS\n\
         ---\n\
         # Fixture App\n\n\
         ## 1. Overview\nA small app used by the tests.\n\n\
         ## 2. Routes\n| Path | Login Required | Role / Notes |\n| :--- | :--- | :--- |\n| `/` | no | Home |\n| `/login` | no | Sign in |\n| `/dashboard` | yes | Workspace |\n\n\
         ## 3. Functional requirements\n- FR-01 [P0] Given a registered user, when they log in on `/login`, then `/dashboard` loads and shows \"Dashboard\".\n\n\
         ## 4. Security requirements\n- SR-01 [P0] `/dashboard` requires a login; a logged-out request is redirected to `/login`.\n\n\
         ## 5. Data rules\n- DR-01 [P1] Passwords are never shown on a page.\n\n\
         ## 6. Outside services\nNone.\n\n\
         ## 7. Out of scope and known bugs\n- Out of scope: email delivery.\n"
    )
}

pub fn env() -> EnvSource {
    EnvSource::from_map(BTreeMap::from([
        ("QA_TEST_EMAIL".to_owned(), EMAIL.to_owned()),
        ("QA_TEST_PASS".to_owned(), PASSWORD.to_owned()),
    ]))
}

pub fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("qa-server-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}
