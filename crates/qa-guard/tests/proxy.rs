//! The proxy and the ownership check, end to end against a local fixture site.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use qa_core::types::RunMode;
use qa_guard::{Guard, Layer, Lookup, OwnershipError, Proxy, Resolve};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

const WAIT: Duration = Duration::from_secs(10);

/// A site that logs every request head. It answers `ok`, except at the ownership file.
struct Site {
    port: u16,
    heads: Arc<Mutex<Vec<String>>>,
}

impl Site {
    async fn start(ownership_status: &'static str, ownership_body: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let heads = Arc::new(Mutex::new(Vec::new()));
        let log = heads.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let log = log.clone();
                let ownership_body = ownership_body.clone();
                tokio::spawn(async move {
                    let head = read_head(&mut stream).await;
                    let (status, body) = if head.starts_with("GET /.well-known/qa-check.txt ") {
                        (ownership_status, ownership_body)
                    } else {
                        ("200 OK", "ok".to_owned())
                    };
                    log.lock().unwrap().push(head);
                    let reply = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nLocation: http://127.0.0.1:9/\r\n\
                         Keep-Alive: timeout=5\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                });
            }
        });
        Self { port, heads }
    }

    async fn ok() -> Self {
        Self::start("200 OK", "qa-good\n".to_owned()).await
    }

    fn hits(&self) -> usize {
        self.heads.lock().unwrap().len()
    }

    fn last(&self) -> String {
        self.heads
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
            .to_lowercase()
    }
}

async fn read_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte).await {
            Ok(1) => head.push(byte[0]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&head).into_owned()
}

/// Sends one raw request to the proxy and reads the whole answer.
async fn send(proxy: &Proxy, request: &str) -> String {
    let mut stream = TcpStream::connect(proxy.addr()).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    tokio::time::timeout(WAIT, stream.read_to_end(&mut answer))
        .await
        .expect("the proxy answered")
        .unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

fn get(url: &str) -> String {
    format!("GET {url} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
}

fn guard(target: &str, mode: RunMode, allow: &[&str]) -> Guard {
    let allow: Vec<String> = allow.iter().map(|s| (*s).to_owned()).collect();
    Guard::new(&Url::parse(target).unwrap(), mode, &allow, 100).unwrap()
}

fn resolver(
    answer: impl Fn(&str, usize) -> Vec<IpAddr> + Send + Sync + 'static,
) -> (Resolve, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let resolve: Resolve = Arc::new(move |host: String| -> Lookup {
        let found = answer(&host, counter.fetch_add(1, Ordering::SeqCst));
        Box::pin(async move { Ok(found) })
    });
    (resolve, calls)
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[tokio::test]
async fn c4_1_listens_on_loopback_only() {
    let proxy = Proxy::start(guard("http://localhost:3000", RunMode::Full, &[]))
        .await
        .unwrap();
    assert_eq!(proxy.addr().ip(), ip("127.0.0.1"));
    assert_ne!(proxy.addr().port(), 0);
    proxy.close().await;
}

#[tokio::test]
async fn c4_2_forwards_allowed_http_with_the_path_and_checked_host() {
    let site = Site::ok().await;
    let target = format!("http://localhost:{}", site.port);
    let proxy = Proxy::start(guard(&target, RunMode::Full, &[]))
        .await
        .unwrap();
    let request = format!(
        "GET {target}/page?x=1 HTTP/1.1\r\nHost: other-site.example\r\nProxy-Authorization: Basic eA==\r\n\
         Proxy-Connection: keep-alive\r\nX-Custom: kept, hop\r\nConnection: close, x-custom-hop\r\n\
         X-Custom-Hop: dropped\r\n\r\n"
    );
    let answer = send(&proxy, &request).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.ends_with("ok"), "{answer}");
    assert!(
        !answer.to_lowercase().contains("keep-alive:"),
        "hop-by-hop header passed back: {answer}"
    );
    let head = site.last();
    assert!(head.starts_with("get /page?x=1 http/1.1\r\n"), "{head}");
    assert!(
        head.contains(&format!("host: localhost:{}\r\n", site.port)),
        "{head}"
    );
    assert!(head.contains("x-custom: kept, hop"), "{head}");
    for dropped in ["proxy-authorization", "proxy-connection", "x-custom-hop"] {
        assert!(!head.contains(dropped), "{dropped} passed on: {head}");
    }
    proxy.close().await;
}

#[tokio::test]
async fn c4_2_tunnels_allowed_connect() {
    let site = Site::ok().await;
    let proxy = Proxy::start(guard(
        &format!("http://localhost:{}", site.port),
        RunMode::Read,
        &[],
    ))
    .await
    .unwrap();
    let mut stream = TcpStream::connect(proxy.addr()).await.unwrap();
    let connect = format!(
        "CONNECT localhost:{0} HTTP/1.1\r\nHost: localhost:{0}\r\n\r\n",
        site.port
    );
    stream.write_all(connect.as_bytes()).await.unwrap();
    let head = read_head(&mut stream).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    stream
        .write_all(b"GET /inside HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .unwrap();
    let mut answer = String::new();
    tokio::time::timeout(WAIT, stream.read_to_string(&mut answer))
        .await
        .unwrap()
        .unwrap();
    assert!(answer.ends_with("ok"), "{answer}");
    assert!(site.last().starts_with("get /inside "));
    proxy.close().await;
}

#[tokio::test]
async fn c4_3_refused_requests_never_reach_the_site() {
    let site = Site::ok().await;
    let outside = Site::ok().await;
    let target = format!("http://localhost:{}", site.port);
    let full = Proxy::start(guard(&target, RunMode::Full, &[]))
        .await
        .unwrap();
    let read_guard = guard(&target, RunMode::Read, &[]);
    let read = Proxy::start(read_guard.clone()).await.unwrap();

    let other = format!("127.0.0.1:{}", outside.port);
    let answer = send(&full, &get(&format!("http://{other}/"))).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(answer.contains("is not listed"), "{answer}");
    let connect = format!("CONNECT {other} HTTP/1.1\r\nHost: {other}\r\nConnection: close\r\n\r\n");
    let answer = send(&full, &connect).await;
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");

    for method in ["POST", "PUT", "PATCH", "DELETE"] {
        let request = format!(
            "{method} {target}/api HTTP/1.1\r\nHost: x\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx"
        );
        let answer = send(&read, &request).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{method}: {answer}");
        assert!(answer.contains("read-only"), "{answer}");
    }
    assert_eq!(outside.hits(), 0, "the unlisted site was reached");
    assert_eq!(site.hits(), 0, "a write reached the site in read-only mode");
    let blocked = read_guard.blocked();
    assert_eq!(blocked.len(), 4);
    assert!(blocked.iter().all(|b| b.layer == "proxy"));
    full.close().await;
    read.close().await;
}

#[tokio::test]
async fn c4_4_resolves_once_and_connects_to_the_checked_address() {
    let site = Site::ok().await;
    // A rebinding attack: the first answer passes the check, a later one points elsewhere.
    let (resolve, calls) = resolver(|_, call| {
        vec![ip(if call == 0 {
            "127.0.0.1"
        } else {
            "10.255.255.1"
        })]
    });
    let g = guard(
        &format!("http://localhost:{}", site.port),
        RunMode::Full,
        &["rebind.test"],
    )
    .with_resolver(resolve)
    .allow_private_addresses();
    let proxy = Proxy::start(g).await.unwrap();
    let answer = send(&proxy, &get(&format!("http://rebind.test:{}/", site.port))).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the host was looked up again"
    );
    assert!(
        site.last()
            .contains(&format!("host: rebind.test:{}", site.port))
    );
    proxy.close().await;
}

#[tokio::test]
async fn c4_5_private_addresses_are_refused_before_connecting() {
    let (resolve, _) = resolver(|host, _| match host {
        "internal.test" => vec![ip("93.184.216.34"), ip("10.0.0.7")],
        _ => vec![],
    });
    let g = guard(
        "http://localhost:3000",
        RunMode::Full,
        &["internal.test", "169.254.169.254"],
    )
    .with_resolver(resolve);
    let proxy = Proxy::start(g.clone()).await.unwrap();
    for url in [
        "http://internal.test/",
        "http://169.254.169.254/latest/meta-data/",
    ] {
        let answer = send(&proxy, &get(url)).await;
        assert!(answer.starts_with("HTTP/1.1 403"), "{url}: {answer}");
        assert!(answer.contains("private or reserved"), "{answer}");
    }
    assert_eq!(g.blocked().len(), 2);
    proxy.close().await;
}

#[tokio::test]
async fn c4_8_close_stops_listening_and_ends_tunnels() {
    let site = Site::ok().await;
    let proxy = Proxy::start(guard(
        &format!("http://localhost:{}", site.port),
        RunMode::Full,
        &[],
    ))
    .await
    .unwrap();
    let addr: SocketAddr = proxy.addr();
    let mut tunnel = TcpStream::connect(addr).await.unwrap();
    let connect = format!(
        "CONNECT localhost:{0} HTTP/1.1\r\nHost: localhost:{0}\r\n\r\n",
        site.port
    );
    tunnel.write_all(connect.as_bytes()).await.unwrap();
    assert!(read_head(&mut tunnel).await.starts_with("HTTP/1.1 200"));

    proxy.close().await;
    let mut rest = Vec::new();
    let ended = tokio::time::timeout(WAIT, tunnel.read_to_end(&mut rest)).await;
    assert!(ended.is_ok(), "the tunnel stayed open after close");
    let again = tokio::time::timeout(WAIT, TcpStream::connect(addr)).await;
    assert!(
        !matches!(again, Ok(Ok(_))),
        "the proxy still accepts connections"
    );
}

/// A live target named `owned.test`, served by the local fixture.
fn live(site: &Site) -> (Guard, Arc<AtomicUsize>) {
    let (resolve, calls) = resolver(|_, _| vec![ip("127.0.0.1")]);
    let g = guard(
        &format!("http://owned.test:{}", site.port),
        RunMode::Read,
        &[],
    )
    .with_resolver(resolve)
    .allow_private_addresses();
    (g, calls)
}

#[tokio::test]
async fn c3_2_no_code_means_no_request() {
    let site = Site::ok().await;
    let (g, calls) = live(&site);
    let error = g.verify_ownership(None).await.unwrap_err();
    assert!(
        error.to_string().contains("needs proof of ownership"),
        "{error}"
    );
    assert_eq!(site.hits(), 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let target = format!("http://owned.test:{}/", site.port);
    assert!(
        g.check(Layer::Filter, "GET", &target).is_err(),
        "unverified site was allowed"
    );
}

#[tokio::test]
async fn c3_5_the_right_code_unlocks_the_site() {
    let site = Site::ok().await;
    let (g, _) = live(&site);
    let target = format!("http://owned.test:{}/", site.port);
    assert!(g.check(Layer::Filter, "GET", &target).is_err());
    g.verify_ownership(Some(" qa-good ")).await.unwrap();
    assert_eq!(site.hits(), 1);
    assert!(site.last().starts_with("get /.well-known/qa-check.txt "));
    assert!(g.check(Layer::Filter, "GET", &target).is_ok());
}

#[tokio::test]
async fn c3_5_a_wrong_code_is_refused_without_repeating_it() {
    let site = Site::ok().await;
    let (g, _) = live(&site);
    let error = g.verify_ownership(Some("qa-bad")).await.unwrap_err();
    assert!(matches!(error, OwnershipError::Mismatch { .. }), "{error}");
    let text = error.to_string();
    assert!(
        !text.contains("qa-bad") && !text.contains("qa-good"),
        "{text}"
    );
    let target = format!("http://owned.test:{}/", site.port);
    assert!(g.check(Layer::Filter, "GET", &target).is_err());
}

#[tokio::test]
async fn c3_4_redirects_are_not_followed() {
    let site = Site::start("302 Found", String::new()).await;
    let (g, _) = live(&site);
    let error = g.verify_ownership(Some("qa-good")).await.unwrap_err();
    assert!(matches!(error, OwnershipError::Mismatch { .. }), "{error}");
    assert_eq!(site.hits(), 1, "the redirect was followed");
}

#[tokio::test]
async fn c3_4_reads_at_most_4_kib() {
    let site = Site::start("200 OK", format!("qa-good{}", " ".repeat(5000))).await;
    let (g, _) = live(&site);
    let error = g.verify_ownership(Some("qa-good")).await.unwrap_err();
    assert!(matches!(error, OwnershipError::Mismatch { .. }), "{error}");
}
