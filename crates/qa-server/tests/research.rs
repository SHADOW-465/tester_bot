//! Tests for the research browser (docs/specs/camoufox-release.md, criteria 2, 3 and 4). No test
//! reaches the internet: the ZIP is made here, and the "server" is a tiny Node script.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, missing_docs)]

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use qa_core::doc::sha256_hex;
use qa_server::research::{
    InstallOutcome, ResearchBrowser, ResearchError, StartOptions, find_zip, install, installed,
    verify,
};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Tmp(PathBuf);

impl Tmp {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("qa-research-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SERVER_JS: &[u8] = b"const http=require('http');\
http.createServer((q,r)=>{r.writeHead(200,{'content-type':'application/json'});r.end('{\"ok\":true}')})\
.listen(+process.env.CAMOFOX_PORT,'127.0.0.1');";

fn files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("camofox/server.js", SERVER_JS.to_vec()),
        ("camoufox/camoufox.exe", b"MZ pretend".to_vec()),
        ("LICENSES/MIT.txt", b"MIT".to_vec()),
    ]
}

fn manifest(files: &[(&str, Vec<u8>)], camofox: &str) -> String {
    let list: Vec<String> = files
        .iter()
        .map(|(path, bytes)| format!(r#"{{"path":"{path}","sha256":"{}"}}"#, sha256_hex(bytes)))
        .collect();
    format!(
        r#"{{"camofox_version":"{camofox}","camoufox_version":"159.0-beta.43","unpacked_bytes":1,"files":[{}]}}"#,
        list.join(",")
    )
}

fn zip_of(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn good_zip(camofox: &str) -> Vec<u8> {
    let files = files();
    let mut all = files.clone();
    all.push(("research.json", manifest(&files, camofox).into_bytes()));
    zip_of(&all)
}

fn write_zip(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn c2_2_unpacks_checks_and_finds_it_again() {
    let tmp = Tmp::new();
    let zip = write_zip(
        &tmp.0,
        "qa-research-v0.1.0-win-x64.zip",
        &good_zip("1.19.0"),
    );
    let cache = tmp.0.join("cache");
    let (got, outcome) = install(&zip, &cache).unwrap();
    assert_eq!(outcome, InstallOutcome::Installed);
    assert!(got.dir.join("camofox/server.js").is_file());
    assert!(got.dir.ends_with("1.19.0-159.0-beta.43"));
    let found = installed(&cache).unwrap();
    assert_eq!(found.manifest.camoufox_version, "159.0-beta.43");
    verify(&found).unwrap();
}

#[test]
fn c2_7_a_second_install_does_nothing_and_a_new_version_replaces_the_old() {
    let tmp = Tmp::new();
    let cache = tmp.0.join("cache");
    let zip = write_zip(&tmp.0, "qa-research-a-win-x64.zip", &good_zip("1.19.0"));
    install(&zip, &cache).unwrap();
    let (_, again) = install(&zip, &cache).unwrap();
    assert_eq!(again, InstallOutcome::AlreadyThere);
    let newer = write_zip(&tmp.0, "qa-research-b-win-x64.zip", &good_zip("1.20.0"));
    let (got, outcome) = install(&newer, &cache).unwrap();
    assert_eq!(outcome, InstallOutcome::Installed);
    let folders: Vec<_> = std::fs::read_dir(cache.join("camoufox"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(folders.len(), 1, "the old version was removed");
    assert!(got.dir.ends_with("1.20.0-159.0-beta.43"));
}

#[test]
fn c2_2_a_tampered_file_installs_nothing() {
    let tmp = Tmp::new();
    let cache = tmp.0.join("cache");
    let good = files();
    let mut bad = good.clone();
    bad[1].1 = b"MZ tampered".to_vec();
    let mut all = bad;
    all.push(("research.json", manifest(&good, "1.19.0").into_bytes()));
    let zip = write_zip(&tmp.0, "qa-research-x-win-x64.zip", &zip_of(&all));
    let error = install(&zip, &cache).unwrap_err();
    assert!(matches!(error, ResearchError::BadZip(_)), "{error}");
    let root = cache.join("camoufox");
    let left = std::fs::read_dir(&root).map_or(0, Iterator::count);
    assert_eq!(left, 0, "no half-unpacked folder");
}

#[test]
fn c2_4_a_path_that_climbs_out_stops_the_install() {
    let tmp = Tmp::new();
    let cache = tmp.0.join("cache");
    let mut all = files();
    all.push(("../evil.txt", b"x".to_vec()));
    let listed = files();
    all.push(("research.json", manifest(&listed, "1.19.0").into_bytes()));
    let zip = write_zip(&tmp.0, "qa-research-x-win-x64.zip", &zip_of(&all));
    assert!(matches!(
        install(&zip, &cache),
        Err(ResearchError::BadZip(_))
    ));
    assert!(!tmp.0.join("evil.txt").exists());
    assert!(!cache.join("evil.txt").exists());
}

#[test]
fn c2_2_an_unlisted_file_and_a_missing_file_both_stop_the_install() {
    let tmp = Tmp::new();
    let cache = tmp.0.join("cache");
    let listed = files();
    let mut extra = listed.clone();
    extra.push(("camofox/extra.js", b"x".to_vec()));
    extra.push(("research.json", manifest(&listed, "1.19.0").into_bytes()));
    let zip = write_zip(&tmp.0, "qa-research-x-win-x64.zip", &zip_of(&extra));
    assert!(matches!(
        install(&zip, &cache),
        Err(ResearchError::BadZip(_))
    ));

    let mut missing = listed[..2].to_vec();
    missing.push(("research.json", manifest(&listed, "1.19.0").into_bytes()));
    let zip = write_zip(&tmp.0, "qa-research-y-win-x64.zip", &zip_of(&missing));
    assert!(matches!(
        install(&zip, &cache),
        Err(ResearchError::BadZip(_))
    ));
}

#[test]
fn c2_1_checksums_txt_beside_the_zip_must_match() {
    let tmp = Tmp::new();
    let cache = tmp.0.join("cache");
    let bytes = good_zip("1.19.0");
    let zip = write_zip(&tmp.0, "qa-research-v1-win-x64.zip", &bytes);
    std::fs::write(
        tmp.0.join("checksums.txt"),
        format!("{}  qa-research-v1-win-x64.zip\n", "0".repeat(64)),
    )
    .unwrap();
    assert!(matches!(
        install(&zip, &cache),
        Err(ResearchError::BadZip(_))
    ));
    std::fs::write(
        tmp.0.join("checksums.txt"),
        format!("{}  qa-research-v1-win-x64.zip\n", sha256_hex(&bytes)),
    )
    .unwrap();
    assert!(install(&zip, &cache).is_ok());
}

#[test]
fn c4_1_verify_reports_a_changed_file() {
    let tmp = Tmp::new();
    let cache = tmp.0.join("cache");
    let zip = write_zip(&tmp.0, "qa-research-v1-win-x64.zip", &good_zip("1.19.0"));
    let (got, _) = install(&zip, &cache).unwrap();
    std::fs::write(got.dir.join("camoufox/camoufox.exe"), b"changed").unwrap();
    let why = verify(&got).unwrap_err();
    assert!(why.contains("camoufox.exe"), "{why}");
}

#[test]
fn c2_1_find_zip_prefers_the_given_path_then_the_newest_match() {
    let tmp = Tmp::new();
    write_zip(&tmp.0, "qa-research-v0.1.0-win-x64.zip", b"a");
    write_zip(&tmp.0, "qa-research-v0.2.0-win-x64.zip", b"b");
    write_zip(&tmp.0, "qa-v0.2.0-win-x64.zip", b"c");
    let found = find_zip(None, std::slice::from_ref(&tmp.0)).unwrap();
    assert!(found.ends_with("qa-research-v0.2.0-win-x64.zip"));
    let own = write_zip(&tmp.0, "mine.zip", b"d");
    assert_eq!(find_zip(Some(&own), &[]).unwrap(), own);
    assert!(find_zip(Some(&tmp.0.join("nope.zip")), &[]).is_none());
    assert!(find_zip(None, &[tmp.0.join("empty")]).is_none());
}

#[tokio::test]
async fn c3_2_the_server_starts_on_loopback_answers_health_and_stops() {
    let tmp = Tmp::new();
    let cache = tmp.0.join("cache");
    let zip = write_zip(&tmp.0, "qa-research-v1-win-x64.zip", &good_zip("1.19.0"));
    let (got, _) = install(&zip, &cache).unwrap();
    let options = StartOptions {
        node: PathBuf::from("node"),
        install_dir: got.dir,
        data_dir: tmp.0.join("data"),
        proxy: None,
        startup: Duration::from_secs(30),
    };
    let mut browser = ResearchBrowser::start(&options).await.unwrap();
    assert!(browser.base_url.starts_with("http://127.0.0.1:"));
    assert!(
        tmp.0.join("data/profiles").is_dir(),
        "data goes to the data folder"
    );
    let url = format!("{}/health", browser.base_url);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    assert!(client.get(&url).send().await.unwrap().status().is_success());
    browser.stop().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(client.get(&url).send().await.is_err(), "stopped");
}

#[tokio::test]
async fn c3_6_a_server_that_never_comes_up_is_an_error_not_a_hang() {
    let tmp = Tmp::new();
    let install_dir = tmp.0.join("inst");
    std::fs::create_dir_all(install_dir.join("camofox")).unwrap();
    std::fs::write(
        install_dir.join("camofox/server.js"),
        b"setInterval(()=>{},1000)",
    )
    .unwrap();
    let options = StartOptions {
        node: PathBuf::from("node"),
        install_dir,
        data_dir: tmp.0.join("data"),
        proxy: None,
        startup: Duration::from_secs(2),
    };
    let error = ResearchBrowser::start(&options).await.unwrap_err();
    assert!(error.contains("healthy"), "{error}");
}
