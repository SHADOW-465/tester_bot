//! Tests for how the research browser is started (docs/specs/camoufox-release.md, criteria 3.2 to
//! 3.4 and 5.2). The "server" is a tiny Node script that records its environment and fakes the
//! three camofox-browser routes `read_page` uses. Nothing here reaches the internet.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use qa_server::research::{ResearchBrowser, StartOptions};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

const SERVER_JS: &str = r#"
const http = require('http'), fs = require('fs'), path = require('path');
fs.writeFileSync(path.join(process.env.CAMOFOX_PROFILE_DIR, '..', 'env.json'), JSON.stringify(process.env));
http.createServer((q, r) => {
  r.writeHead(200, { 'content-type': 'application/json' });
  if (q.method === 'POST' && q.url === '/tabs') {
    let b = ''; q.on('data', c => b += c);
    q.on('end', () => r.end(JSON.stringify(JSON.parse(b).url.endsWith('/bad')
      ? { tabId: 't1', navigationOk: false, httpStatus: 500 } : { tabId: 't1', navigationOk: true, httpStatus: 200 })));
  } else if (q.url.startsWith('/tabs/t1/snapshot')) r.end('{"snapshot":"hello from the page"}');
  else r.end('{"ok":true}');
}).listen(+process.env.CAMOFOX_PORT, '127.0.0.1');
"#;

struct Setup {
    root: PathBuf,
    options: StartOptions,
}

impl Setup {
    fn new(proxy: Option<SocketAddr>) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("qa-research-env-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let install = root.join("inst");
        std::fs::create_dir_all(install.join("camofox")).unwrap();
        std::fs::create_dir_all(install.join("camoufox")).unwrap();
        std::fs::write(install.join("camofox").join("server.js"), SERVER_JS).unwrap();
        std::fs::write(install.join("camoufox").join("camoufox.exe"), b"MZ").unwrap();
        let options = StartOptions {
            node: PathBuf::from("node"),
            install_dir: install,
            data_dir: root.join("data"),
            proxy,
            startup: Duration::from_secs(30),
        };
        Self { root, options }
    }

    fn env(&self) -> serde_json::Value {
        let text = std::fs::read_to_string(self.root.join("data").join("env.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn c3_2_it_is_told_to_bind_loopback_and_to_download_nothing() {
    let setup = Setup::new(None);
    let mut browser = ResearchBrowser::start(&setup.options).await.unwrap();
    let env = setup.env();
    assert_eq!(env["CAMOFOX_BIND_HOST"], "127.0.0.1");
    assert_eq!(env["CAMOFOX_CRASH_REPORT_ENABLED"], "false");
    assert_eq!(env["CAMOFOX_DISABLE_DEFAULT_ADDONS"], "1");
    assert!(env.get("CAMOFOX_API_KEY").is_none());
    assert!(env.get("PROXY_HOST").is_none(), "no guard, no proxy");
    assert!(env.get("NODE_USE_ENV_PROXY").is_none());
    browser.stop().await;
}

#[tokio::test]
async fn c3_4_with_a_guard_all_of_nodes_own_traffic_goes_through_it_too() {
    let proxy: SocketAddr = "127.0.0.1:5555".parse().unwrap();
    let setup = Setup::new(Some(proxy));
    let mut browser = ResearchBrowser::start(&setup.options).await.unwrap();
    let env = setup.env();
    assert_eq!(env["PROXY_HOST"], "127.0.0.1");
    assert_eq!(env["PROXY_PORT"], "5555");
    assert_eq!(env["NODE_USE_ENV_PROXY"], "1");
    assert_eq!(env["HTTP_PROXY"], "http://127.0.0.1:5555");
    assert_eq!(env["HTTPS_PROXY"], "http://127.0.0.1:5555");
    assert!(env["NO_PROXY"].as_str().unwrap().contains("127.0.0.1"));
    browser.stop().await;
}

#[cfg(windows)]
#[tokio::test]
async fn c3_2_camoufox_is_found_through_a_private_profile_folder() {
    let setup = Setup::new(None);
    let mut browser = ResearchBrowser::start(&setup.options).await.unwrap();
    let home = setup.root.join("data").join("home");
    assert_eq!(
        PathBuf::from(setup.env()["USERPROFILE"].as_str().unwrap()),
        home
    );
    let cache = home.join(r"AppData\Local\camoufox\camoufox\Cache");
    assert!(cache.join("camoufox.exe").is_file(), "the junction works");
    browser.stop().await;
    // starting again relinks without an error
    let mut again = ResearchBrowser::start(&setup.options).await.unwrap();
    again.stop().await;
}

#[tokio::test]
async fn c5_2_read_page_returns_the_page_text_or_why_it_failed() {
    let setup = Setup::new(None);
    let mut browser = ResearchBrowser::start(&setup.options).await.unwrap();
    let text = browser
        .read_page("http://127.0.0.1:1/page", Duration::from_secs(10))
        .await
        .unwrap();
    assert!(text.contains("hello from the page"), "{text}");
    let why = browser
        .read_page("http://127.0.0.1:1/bad", Duration::from_secs(10))
        .await
        .unwrap_err();
    assert!(why.contains("did not load"), "{why}");
    browser.stop().await;
}
