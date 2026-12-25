//! Tests for `qa setup` (criterion 4.3 of docs/specs/qa-server.md). No test reaches the internet:
//! gitleaks comes from a local server and `node` is a fake script.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use qa_core::doc::sha256_hex;
use qa_server::setup::{SetupError, SetupOptions, run_setup};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A temp folder that is removed afterwards.
struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("qa-setup-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const EXE: &[u8] = b"MZ pretend this is gitleaks.exe";

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[derive(Clone)]
enum Reply {
    Body(Arc<Vec<u8>>),
    Status(u16),
    /// Promises 1000 bytes, sends 10, then hangs up.
    Truncated,
}

struct Server {
    url: String,
    hits: Arc<AtomicUsize>,
}

async fn serve(reply: Reply) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/gitleaks.zip", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            let reply = reply.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut chunk = [0_u8; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => request.extend_from_slice(&chunk[..n]),
                    }
                }
                let _ = match reply {
                    Reply::Body(body) => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = socket.write_all(head.as_bytes()).await;
                        socket.write_all(&body).await
                    }
                    Reply::Status(code) => {
                        let head = format!(
                            "HTTP/1.1 {code} Nope\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        socket.write_all(head.as_bytes()).await
                    }
                    Reply::Truncated => {
                        socket
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n0123456789",
                            )
                            .await
                    }
                };
                let _ = socket.shutdown().await;
            });
        }
    });
    Server { url, hits }
}

/// A fake `node`: makes a `chromium-1234` folder inside `PLAYWRIGHT_BROWSERS_PATH`, or fails.
#[cfg(windows)]
fn fake_node(dir: &Path, works: bool) -> PathBuf {
    let path = dir.join("fake-node.bat");
    let body = if works {
        "@echo off\r\necho fake node %*\r\nmkdir \"%PLAYWRIGHT_BROWSERS_PATH%\\chromium-1234\"\r\n"
    } else {
        "@echo off\r\necho no network\r\nexit /b 1\r\n"
    };
    std::fs::write(&path, body).unwrap();
    path
}

/// A fake `node`: makes a `chromium-1234` folder inside `PLAYWRIGHT_BROWSERS_PATH`, or fails.
#[cfg(not(windows))]
fn fake_node(dir: &Path, works: bool) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let path = dir.join("fake-node.sh");
    let body = if works {
        "#!/bin/sh\necho fake node \"$@\"\nmkdir -p \"$PLAYWRIGHT_BROWSERS_PATH/chromium-1234\"\n"
    } else {
        "#!/bin/sh\necho no network\nexit 1\n"
    };
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn options(root: &Path, url: &str) -> SetupOptions {
    let cli = root.join("cli.js");
    std::fs::write(&cli, "// not run").unwrap();
    SetupOptions {
        node: fake_node(root, true),
        playwright_cli: cli,
        playwright_dir: root.join("ms-playwright"),
        cache_dir: root.join("cache"),
        gitleaks_url: url.to_owned(),
        gitleaks_exe_sha256: sha256_hex(EXE),
    }
}

async fn setup(options: &SetupOptions) -> (Result<(), SetupError>, String) {
    let mut out = Vec::new();
    let result = run_setup(options, &mut out).await;
    (result, String::from_utf8_lossy(&out).into_owned())
}

/// No `*.part` file may stay behind.
fn assert_no_leftovers(dir: &Path) {
    let parts: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "part"))
                .map(|path| path.display().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(parts, Vec::<String>::new(), "partial files left behind");
}

#[tokio::test]
async fn c4_3_installs_chromium_and_gitleaks() {
    let tmp = Tmp::new();
    let server = serve(Reply::Body(Arc::new(zip_of(&[
        ("LICENSE", b"MIT"),
        ("gitleaks.exe", EXE),
    ]))))
    .await;
    let opts = options(&tmp.0, &server.url);
    let (result, out) = setup(&opts).await;
    result.unwrap();
    assert!(
        opts.playwright_dir.join("chromium-1234").is_dir(),
        "the child must get PLAYWRIGHT_BROWSERS_PATH"
    );
    assert!(
        out.contains("fake node") && out.contains("install chromium"),
        "{out}"
    );
    assert_eq!(
        std::fs::read(opts.cache_dir.join("gitleaks.exe")).unwrap(),
        EXE
    );
    assert!(
        !opts.cache_dir.join("LICENSE").exists(),
        "only gitleaks.exe is unzipped"
    );
    assert_no_leftovers(&opts.cache_dir);
}

#[tokio::test]
async fn c4_3_skips_what_is_already_there() {
    let tmp = Tmp::new();
    let server = serve(Reply::Status(500)).await;
    let mut opts = options(&tmp.0, &server.url);
    opts.node = tmp.0.join("no-such-node"); // would fail if it were run
    std::fs::create_dir_all(opts.playwright_dir.join("chromium_headless_shell-1")).unwrap();
    std::fs::create_dir_all(&opts.cache_dir).unwrap();
    std::fs::write(opts.cache_dir.join("gitleaks.exe"), EXE).unwrap();
    let (result, out) = setup(&opts).await;
    result.unwrap();
    assert_eq!(server.hits.load(Ordering::SeqCst), 0, "no download");
    assert!(out.contains("Chromium: already installed"), "{out}");
    assert!(out.contains("gitleaks: already installed"), "{out}");
}

#[tokio::test]
async fn c4_3_replaces_a_gitleaks_with_the_wrong_hash() {
    let tmp = Tmp::new();
    let server = serve(Reply::Body(Arc::new(zip_of(&[("gitleaks.exe", EXE)])))).await;
    let opts = options(&tmp.0, &server.url);
    std::fs::create_dir_all(&opts.cache_dir).unwrap();
    std::fs::write(opts.cache_dir.join("gitleaks.exe"), b"tampered").unwrap();
    setup(&opts).await.0.unwrap();
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        std::fs::read(opts.cache_dir.join("gitleaks.exe")).unwrap(),
        EXE
    );
}

#[tokio::test]
async fn c4_3_hash_mismatch_names_both_hashes_and_installs_nothing() {
    let tmp = Tmp::new();
    let evil = b"MZ not the pinned release";
    let server = serve(Reply::Body(Arc::new(zip_of(&[("gitleaks.exe", evil)])))).await;
    let opts = options(&tmp.0, &server.url);
    let (result, _) = setup(&opts).await;
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains(&sha256_hex(EXE)),
        "expected hash missing: {error}"
    );
    assert!(
        error.contains(&sha256_hex(evil)),
        "actual hash missing: {error}"
    );
    assert!(!opts.cache_dir.join("gitleaks.exe").exists());
    assert_no_leftovers(&opts.cache_dir);
}

#[tokio::test]
async fn c4_3_hash_mismatch_leaves_an_existing_file_untouched() {
    let tmp = Tmp::new();
    let server = serve(Reply::Body(Arc::new(zip_of(&[(
        "gitleaks.exe",
        b"MZ other",
    )]))))
    .await;
    let opts = options(&tmp.0, &server.url);
    std::fs::create_dir_all(&opts.cache_dir).unwrap();
    std::fs::write(opts.cache_dir.join("gitleaks.exe"), b"older copy").unwrap();
    let (result, _) = setup(&opts).await;
    assert!(matches!(result, Err(SetupError::HashMismatch { .. })));
    assert_eq!(
        std::fs::read(opts.cache_dir.join("gitleaks.exe")).unwrap(),
        b"older copy"
    );
    assert_no_leftovers(&opts.cache_dir);
}

#[tokio::test]
async fn c4_3_a_failed_download_leaves_no_partial_file() {
    let tmp = Tmp::new();
    for reply in [Reply::Status(404), Reply::Truncated] {
        let server = serve(reply).await;
        let opts = options(&tmp.0, &server.url);
        let (result, _) = setup(&opts).await;
        assert!(matches!(result, Err(SetupError::Download(_))), "{result:?}");
        assert_no_leftovers(&opts.cache_dir);
        assert!(!opts.cache_dir.join("gitleaks.exe").exists());
    }
}

#[tokio::test]
async fn c4_3_rejects_a_zip_slip_entry_even_next_to_a_good_one() {
    let tmp = Tmp::new();
    let server = serve(Reply::Body(Arc::new(zip_of(&[
        ("gitleaks.exe", EXE),
        ("../gitleaks.exe", b"evil"),
    ]))))
    .await;
    let opts = options(&tmp.0, &server.url);
    let (result, _) = setup(&opts).await;
    assert!(matches!(result, Err(SetupError::BadZip(_))), "{result:?}");
    assert!(
        !tmp.0.join("gitleaks.exe").exists(),
        "nothing escapes the cache folder"
    );
    assert!(!opts.cache_dir.join("gitleaks.exe").exists());
    assert_no_leftovers(&opts.cache_dir);
}

#[tokio::test]
async fn c4_3_rejects_a_zip_without_gitleaks_exe() {
    let tmp = Tmp::new();
    let server = serve(Reply::Body(Arc::new(zip_of(&[("README.md", b"hi")])))).await;
    let opts = options(&tmp.0, &server.url);
    let (result, _) = setup(&opts).await;
    assert!(matches!(result, Err(SetupError::BadZip(_))), "{result:?}");
}

#[tokio::test]
async fn c4_3_rejects_an_oversized_entry() {
    let tmp = Tmp::new();
    let big = vec![0_u8; 101 * 1024 * 1024];
    let server = serve(Reply::Body(Arc::new(zip_of(&[("gitleaks.exe", &big)])))).await;
    let mut opts = options(&tmp.0, &server.url);
    opts.gitleaks_exe_sha256 = sha256_hex(&big); // would pass the hash check if the size were not capped
    let (result, _) = setup(&opts).await;
    let error = result.unwrap_err();
    assert!(matches!(error, SetupError::BadZip(_)), "{error}");
    assert!(error.to_string().contains("100 MiB"), "{error}");
    assert!(!opts.cache_dir.join("gitleaks.exe").exists());
    assert_no_leftovers(&opts.cache_dir);
}

#[tokio::test]
async fn c4_3_a_failing_chromium_install_is_an_error_and_gitleaks_is_not_attempted() {
    let tmp = Tmp::new();
    let server = serve(Reply::Status(500)).await;
    let mut opts = options(&tmp.0, &server.url);
    opts.node = fake_node(&tmp.0, false);
    let (result, out) = setup(&opts).await;
    assert!(
        matches!(result, Err(SetupError::Playwright(_))),
        "{result:?}"
    );
    assert!(
        out.contains("no network"),
        "the installer's output is shown: {out}"
    );
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
}
