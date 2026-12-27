//! The Camoufox research browser that ships beside the release (docs/specs/camoufox-release.md).
//!
//! `install` unpacks `qa-research-*-win-x64.zip` into `%LOCALAPPDATA%\qa\camoufox\<version>\`
//! with no network, checking every file against `research.json`. `installed` and `verify` read
//! it back for `qa doctor`, and [`ResearchBrowser`] starts and stops the local camofox-browser server.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The manifest's name inside the ZIP and inside the installed folder.
pub const MANIFEST: &str = "research.json";
/// The largest single file we will unpack (Camoufox's biggest file is far below this).
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// `research.json`: what the ZIP holds and the SHA-256 of every file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    /// The camofox-browser version.
    pub camofox_version: String,
    /// The Camoufox version.
    pub camoufox_version: String,
    /// The unpacked size, for a future free-space check.
    #[serde(default)]
    pub unpacked_bytes: u64,
    /// Every file except `research.json` itself.
    pub files: Vec<ManifestFile>,
}

/// One file in the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ManifestFile {
    /// The path inside the ZIP, with forward slashes.
    pub path: String,
    /// Its SHA-256 in lowercase hex.
    pub sha256: String,
}

impl Manifest {
    /// The folder name this version unpacks into, kept short for Windows' 260-character limit.
    #[must_use]
    pub fn folder_name(&self) -> String {
        format!("{}-{}", self.camofox_version, self.camoufox_version)
    }
}

/// An installed research browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// `...\qa\camoufox\<version>`.
    pub dir: PathBuf,
    /// Its manifest.
    pub manifest: Manifest,
}

/// How a research install ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOutcome {
    /// Unpacked and checked.
    Installed,
    /// This version was already there and intact.
    AlreadyThere,
}

/// Why the research browser could not be installed or checked.
#[derive(Debug, thiserror::Error)]
pub enum ResearchError {
    /// A file or folder could not be read or written.
    #[error("{what}: {source}")]
    Io {
        /// What was being done.
        what: String,
        /// The operating system's reason.
        source: io::Error,
    },
    /// The disk filled up while unpacking. Nothing was installed.
    #[error("the disk is full; nothing was installed")]
    DiskFull,
    /// The ZIP is broken, unsafe or does not match its manifest. Nothing was installed.
    #[error("the research ZIP is not safe to use: {0}")]
    BadZip(String),
}

fn io_err(what: impl Into<String>) -> impl FnOnce(io::Error) -> ResearchError {
    let what = what.into();
    move |source| {
        if source.kind() == io::ErrorKind::StorageFull {
            ResearchError::DiskFull
        } else {
            ResearchError::Io { what, source }
        }
    }
}

fn hex<'a>(bytes: impl Iterator<Item = &'a u8>) -> String {
    use std::fmt::Write as _;
    bytes.fold(String::with_capacity(64), |mut text, byte| {
        let _ = write!(text, "{byte:02x}"); // writing to a String can't fail
        text
    })
}

/// SHA-256 of a file, read in pieces so a 1 GB file never sits in memory.
fn file_sha256(path: &Path) -> io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(hasher.finalize().iter()))
}

/// Where the research browser lives under the cache folder.
#[must_use]
pub fn research_root(cache_dir: &Path) -> PathBuf {
    cache_dir.join("camoufox")
}

/// Finds the research ZIP: `explicit` if given, else the newest `qa-research-*-win-x64.zip` in
/// any of `dirs`.
#[must_use]
pub fn find_zip(explicit: Option<&Path>, dirs: &[PathBuf]) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return path.is_file().then(|| path.to_path_buf());
    }
    let mut found: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten().map(|e| e.path()))
        .filter(|path| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            path.is_file() && name.starts_with("qa-research-") && name.ends_with("-win-x64.zip")
        })
        .collect();
    found.sort();
    found.pop()
}

/// The SHA-256 that `checksums.txt` (`<hash>  <file name>` lines) gives for `zip`, if listed.
fn listed_hash(checksums: &Path, zip: &Path) -> Option<String> {
    let name = zip.file_name()?.to_string_lossy().into_owned();
    std::fs::read_to_string(checksums)
        .ok()?
        .lines()
        .find_map(|line| {
            let (hash, file) = line.split_once(char::is_whitespace)?;
            (file.trim().trim_start_matches('*') == name).then(|| hash.trim().to_ascii_lowercase())
        })
}

/// The manifest inside an installed or being-installed folder.
fn read_manifest(dir: &Path) -> Option<Manifest> {
    serde_json::from_slice(&std::fs::read(dir.join(MANIFEST)).ok()?).ok()
}

/// The installed research browser, if any (newest folder that has a manifest). Reads no file
/// contents; use [`verify`] for that.
#[must_use]
pub fn installed(cache_dir: &Path) -> Option<Installed> {
    let mut found: Vec<Installed> = std::fs::read_dir(research_root(cache_dir))
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| {
            read_manifest(&e.path()).map(|manifest| Installed {
                dir: e.path(),
                manifest,
            })
        })
        .collect();
    found.sort_by(|a, b| a.dir.cmp(&b.dir));
    found.pop()
}

/// Checks every file of an installed browser against its manifest.
///
/// # Errors
/// The first file that is missing or has the wrong SHA-256.
pub fn verify(installed: &Installed) -> Result<(), String> {
    for file in &installed.manifest.files {
        let path = installed.dir.join(&file.path);
        match file_sha256(&path) {
            Ok(actual) if actual == file.sha256.to_ascii_lowercase() => {}
            Ok(_) => return Err(format!("{} does not match research.json", file.path)),
            Err(_) => return Err(format!("{} is missing or unreadable", file.path)),
        }
    }
    Ok(())
}

/// Unpacks the research ZIP into `<cache_dir>\camoufox\<version>\`, no network.
///
/// If `checksums.txt` sits beside the ZIP and lists it, the ZIP's SHA-256 must match. Every file
/// is hashed while it is written and must match `research.json`; an entry that would land
/// outside the folder, a link, or an unlisted file stops the install. The folder is moved into
/// place only after everything matched, and other versions are removed only after that.
///
/// # Errors
/// [`ResearchError::BadZip`] for anything unsafe or mismatched, [`ResearchError::DiskFull`] when
/// the disk fills, [`ResearchError::Io`] for any other file problem. A failure leaves no
/// half-unpacked folder.
pub fn install(
    zip_path: &Path,
    cache_dir: &Path,
) -> Result<(Installed, InstallOutcome), ResearchError> {
    if let Some(want) = zip_path
        .parent()
        .and_then(|dir| listed_hash(&dir.join("checksums.txt"), zip_path))
    {
        let actual = file_sha256(zip_path).map_err(io_err("cannot read the research ZIP"))?;
        if actual != want {
            return Err(ResearchError::BadZip(
                "its SHA-256 does not match checksums.txt".to_owned(),
            ));
        }
    }
    let bad = |error: zip::result::ZipError| ResearchError::BadZip(error.to_string());
    let file = std::fs::File::open(zip_path).map_err(io_err("cannot open the research ZIP"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(bad)?;
    let manifest: Manifest = {
        let mut entry = archive
            .by_name(MANIFEST)
            .map_err(|_| ResearchError::BadZip(format!("{MANIFEST} is missing")))?;
        let mut text = Vec::new();
        entry
            .by_ref()
            .take(16 * 1024 * 1024)
            .read_to_end(&mut text)
            .map_err(io_err("cannot read research.json"))?;
        serde_json::from_slice(&text)
            .map_err(|e| ResearchError::BadZip(format!("{MANIFEST} is not valid: {e}")))?
    };
    let folder = manifest.folder_name();
    if folder.is_empty() || folder.contains(['/', '\\', ':']) || folder.starts_with('.') {
        return Err(ResearchError::BadZip(
            "the version in research.json is not a safe folder name".to_owned(),
        ));
    }
    let root = research_root(cache_dir);
    let target = root.join(&folder);
    if let Some(existing) = installed(cache_dir).filter(|i| i.dir == target)
        && verify(&existing).is_ok()
    {
        return Ok((existing, InstallOutcome::AlreadyThere));
    }
    let temp = root.join(format!(".tmp-{folder}"));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(io_err("cannot create the research folder"))?;
    let result = unpack(&mut archive, &manifest, &temp);
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(error);
    }
    let _ = std::fs::remove_dir_all(&target);
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(io_err("cannot move the research folder into place")(error));
    }
    // The new version is in place, so older ones can go.
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            if entry.path() != target && entry.path().is_dir() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    Ok((
        Installed {
            dir: target,
            manifest,
        },
        InstallOutcome::Installed,
    ))
}

fn unpack(
    archive: &mut zip::ZipArchive<std::fs::File>,
    manifest: &Manifest,
    temp: &Path,
) -> Result<(), ResearchError> {
    let bad = |error: zip::result::ZipError| ResearchError::BadZip(error.to_string());
    let mut wanted: HashMap<&str, &str> = manifest
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(bad)?;
        let raw = entry
            .name()
            .map_or_else(|_| "an entry".to_owned(), std::borrow::Cow::into_owned);
        let Some(relative) = entry.enclosed_name() else {
            return Err(ResearchError::BadZip(format!(
                "{raw} would land outside the folder"
            )));
        };
        if entry.is_symlink() {
            return Err(ResearchError::BadZip(format!("{raw} is a link")));
        }
        let destination = temp.join(&relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&destination).map_err(io_err("cannot create a folder"))?;
            continue;
        }
        let key = relative.to_string_lossy().replace('\\', "/");
        let want = if key == MANIFEST {
            None
        } else {
            Some(wanted.remove(key.as_str()).ok_or_else(|| {
                ResearchError::BadZip(format!("{key} is not listed in {MANIFEST}"))
            })?)
        };
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(io_err("cannot create a folder"))?;
        }
        let mut out = std::fs::File::create(&destination).map_err(io_err("cannot write a file"))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0_u8; 1 << 20];
        let mut total = 0_u64;
        loop {
            let read = entry
                .read(&mut buffer)
                .map_err(io_err("cannot read the ZIP"))?;
            if read == 0 {
                break;
            }
            total += read as u64;
            if total > MAX_FILE_BYTES {
                return Err(ResearchError::BadZip(format!("{key} is too large")));
            }
            hasher.update(&buffer[..read]);
            out.write_all(&buffer[..read])
                .map_err(io_err("cannot write a file"))?;
        }
        if let Some(want) = want
            && hex(hasher.finalize().iter()) != want.to_ascii_lowercase()
        {
            return Err(ResearchError::BadZip(format!(
                "{key} does not match {MANIFEST}"
            )));
        }
    }
    if let Some(missing) = wanted.keys().next() {
        return Err(ResearchError::BadZip(format!(
            "{missing} is listed in {MANIFEST} but not in the ZIP"
        )));
    }
    Ok(())
}

/// How to start the local camofox-browser server.
#[derive(Debug, Clone)]
pub struct StartOptions {
    /// `node.exe`, the one that ships in the main ZIP.
    pub node: PathBuf,
    /// The installed research folder.
    pub install_dir: PathBuf,
    /// Where it may keep profiles, traces and cookies (never beside the program).
    pub data_dir: PathBuf,
    /// The guard's proxy. All of Camoufox's web traffic goes through it.
    pub proxy: Option<SocketAddr>,
    /// How long to wait for the health check.
    pub startup: Duration,
}

/// A running camofox-browser server.
#[derive(Debug)]
pub struct ResearchBrowser {
    child: tokio::process::Child,
    /// `http://127.0.0.1:<port>`.
    pub base_url: String,
}

/// Makes `<home>\AppData\Local\camoufox\camoufox\Cache` a junction to the installed Camoufox, so
/// camofox-browser finds it without copying 1 GB and without symlinks (junctions need no admin rights).
fn link_bundle(home: &Path, bundle: &Path) -> Result<(), String> {
    let cache = home
        .join("AppData")
        .join("Local")
        .join("camoufox")
        .join("camoufox")
        .join("Cache");
    let same = |a: &Path, b: &Path| matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y);
    if same(&cache, bundle) {
        return Ok(());
    }
    if let Some(parent) = cache.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create the research profile folder: {e}"))?;
    }
    // An old junction (an earlier version) is removed without touching what it points at
    let _ = std::fs::remove_dir(&cache);
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&cache)
        .arg(bundle)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("cannot link the research browser: {e}"))?;
    if status.success() && same(&cache, bundle) {
        Ok(())
    } else {
        Err("cannot link the research browser into its profile folder".to_owned())
    }
}

impl ResearchBrowser {
    /// Starts the server on `127.0.0.1` and waits for its health check.
    ///
    /// # Errors
    /// A short message if the server can't start or is not healthy within `startup`. The process
    /// is stopped first.
    pub async fn start(options: &StartOptions) -> Result<Self, String> {
        let port = TcpListener::bind(("127.0.0.1", 0))
            .and_then(|listener| listener.local_addr())
            .map_err(|e| format!("no free port: {e}"))?
            .port();
        let server = options.install_dir.join("camofox").join("server.js");
        for dir in ["profiles", "traces", "cookies"] {
            std::fs::create_dir_all(options.data_dir.join(dir))
                .map_err(|e| format!("cannot create the research data folder: {e}"))?;
        }
        let mut command = tokio::process::Command::new(&options.node);
        command
            .arg(&server)
            .current_dir(options.install_dir.join("camofox"))
            .env("CAMOFOX_PORT", port.to_string())
            // camofox-browser binds every interface unless it is told otherwise
            .env("CAMOFOX_BIND_HOST", "127.0.0.1")
            .env("CAMOFOX_CRASH_REPORT_ENABLED", "false")
            // The default uBlock addon is downloaded from the internet on first launch
            .env("CAMOFOX_DISABLE_DEFAULT_ADDONS", "1")
            .env("CAMOFOX_PROFILE_DIR", options.data_dir.join("profiles"))
            .env("CAMOFOX_TRACES_DIR", options.data_dir.join("traces"))
            .env("CAMOFOX_COOKIES_DIR", options.data_dir.join("cookies"))
            .env_remove("CAMOFOX_API_KEY")
            .env_remove("CAMOUFOX_EXECUTABLE")
            .env_remove("CAMOUFOX_EXECUTABLE_PATH")
            .env_remove("CAMOFOX_EXECUTABLE_PATH")
            .env_remove("PROXY_HOST")
            .env_remove("PROXY_PORT")
            .env_remove("PROXY_USERNAME")
            .env_remove("PROXY_PASSWORD")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let bundle = options.install_dir.join("camoufox");
        if cfg!(windows) && bundle.is_dir() {
            // camofox's own launcher reads the browser from `%USERPROFILE%\AppData\Local\camoufox`.
            // Its "external executable" mode needs symlinks, which a normal Windows user can't make.
            let home = options.data_dir.join("home");
            link_bundle(&home, &bundle)?;
            command
                .env("USERPROFILE", &home)
                .env("LOCALAPPDATA", home.join("AppData").join("Local"));
        }
        if let Some(proxy) = options.proxy {
            let url = format!("http://{proxy}");
            command
                .env("PROXY_HOST", proxy.ip().to_string())
                .env("PROXY_PORT", proxy.port().to_string())
                // Node's own requests (the GeoIP database, IP lookups) go through the guard too
                .env("NODE_USE_ENV_PROXY", "1")
                .env("HTTP_PROXY", &url)
                .env("HTTPS_PROXY", &url)
                .env("NO_PROXY", "127.0.0.1,localhost,::1");
        }
        let child = command
            .spawn()
            .map_err(|e| format!("cannot start the research browser: {e}"))?;
        let mut browser = Self {
            child,
            base_url: format!("http://127.0.0.1:{port}"),
        };
        match browser.wait_healthy(options.startup).await {
            Ok(()) => Ok(browser),
            Err(message) => {
                browser.stop().await;
                Err(message)
            }
        }
    }

    async fn wait_healthy(&mut self, limit: Duration) -> Result<(), String> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|e| e.to_string())?;
        let url = format!("{}/health", self.base_url);
        let started = Instant::now();
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                return Err(format!("the research browser exited early ({status})"));
            }
            if client
                .get(&url)
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                return Ok(());
            }
            if started.elapsed() > limit {
                return Err("the research browser did not become healthy in time".to_owned());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Opens `url` in Camoufox, returns the page's text snapshot, and closes the tab.
    ///
    /// # Errors
    /// A short message if the tab cannot be opened or the page does not load (HTTP 400 or higher).
    pub async fn read_page(&self, url: &str, limit: Duration) -> Result<String, String> {
        const USER: &str = "qa-research";
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(limit)
            .build()
            .map_err(|e| e.to_string())?;
        let body = serde_json::json!({ "userId": USER, "sessionKey": "qa", "url": url });
        let reply = client
            .post(format!("{}/tabs", self.base_url))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| format!("cannot open a tab: {e}"))?;
        let status = reply.status();
        let text = reply.text().await.map_err(|e| e.to_string())?;
        let tab: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let (true, Some(id)) = (status.is_success(), tab["tabId"].as_str()) else {
            return Err(format!("cannot open a tab ({status}): {}", text.trim()));
        };
        if tab["navigationOk"] == false {
            return Err(format!("the page did not load: {}", tab["httpStatus"]));
        }
        let snapshot = client
            .get(format!(
                "{}/tabs/{id}/snapshot?userId={USER}",
                self.base_url
            ))
            .send()
            .await
            .map_err(|e| format!("cannot read the page: {e}"))?
            .text()
            .await
            .map_err(|e| e.to_string());
        let _ = client
            .delete(format!("{}/tabs/{id}?userId={USER}", self.base_url))
            .send()
            .await;
        snapshot
    }

    /// Stops the server and everything it started. `taskkill /T /F` is the fallback.
    pub async fn stop(&mut self) {
        let pid = self.child.id();
        let _ = self.child.kill().await;
        if let Some(pid) = pid {
            let _ = tokio::process::Command::new("taskkill")
                .args(["/T", "/F", "/PID", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .await;
        }
    }
}
