//! `qa setup`: installs Playwright's Chromium and the pinned gitleaks, and never leaves a partial file.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use qa_core::doc::sha256_hex;
use qa_runner::local::{GITLEAKS_SHA256, GITLEAKS_VERSION};
use tokio::io::AsyncWriteExt as _;

/// The largest `gitleaks.exe` we will read out of the zip.
const MAX_EXE_BYTES: u64 = 100 * 1024 * 1024;
/// The largest zip we will download.
const MAX_ZIP_BYTES: u64 = 200 * 1024 * 1024;
const EXE_NAME: &str = "gitleaks.exe";

/// Where and how `qa setup` installs things.
#[derive(Debug, Clone)]
pub struct SetupOptions {
    /// The `node` executable.
    pub node: PathBuf,
    /// `node_modules/playwright-core/cli.js`.
    pub playwright_cli: PathBuf,
    /// Where Chromium goes (`%LOCALAPPDATA%\ms-playwright`). The child gets it as `PLAYWRIGHT_BROWSERS_PATH`.
    pub playwright_dir: PathBuf,
    /// Where `gitleaks.exe` goes (`%LOCALAPPDATA%\qa`).
    pub cache_dir: PathBuf,
    /// The zip to download.
    pub gitleaks_url: String,
    /// The SHA-256 that `gitleaks.exe` inside the zip must have.
    pub gitleaks_exe_sha256: String,
}

impl SetupOptions {
    /// The defaults for this machine: `%LOCALAPPDATA%` (or `~/.cache` elsewhere), `node` from `PATH`,
    /// the pinned gitleaks release, and Playwright's CLI from `QA_PLAYWRIGHT_CLI`, `app/node_modules`
    /// next to the executable, or `./node_modules`.
    #[must_use]
    pub fn from_env() -> Self {
        let base = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
            .unwrap_or_else(|| PathBuf::from("."));
        let relative = Path::new("node_modules")
            .join("playwright-core")
            .join("cli.js");
        let next_to_exe = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("app").join(&relative)))
            .filter(|path| path.is_file());
        let playwright_cli = std::env::var_os("QA_PLAYWRIGHT_CLI")
            .map(PathBuf::from)
            .or(next_to_exe)
            .unwrap_or_else(|| PathBuf::from(".").join(relative));
        let node = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("node.exe")))
            .filter(|path| path.is_file())
            .unwrap_or_else(|| PathBuf::from("node"));
        Self {
            node,
            playwright_cli,
            playwright_dir: base.join("ms-playwright"),
            cache_dir: base.join("qa"),
            gitleaks_url: format!(
                "https://github.com/gitleaks/gitleaks/releases/download/v{GITLEAKS_VERSION}/gitleaks_{GITLEAKS_VERSION}_windows_x64.zip"
            ),
            gitleaks_exe_sha256: GITLEAKS_SHA256.to_owned(),
        }
    }
}

/// Why `qa setup` stopped.
#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    /// A file or folder could not be read or written.
    #[error("{what}: {source}")]
    Io {
        /// What was being done.
        what: String,
        /// The operating system's reason.
        source: io::Error,
    },
    /// Playwright's installer could not run or failed.
    #[error("Playwright's Chromium install failed: {0}")]
    Playwright(String),
    /// The gitleaks zip could not be downloaded.
    #[error("could not download gitleaks: {0}")]
    Download(String),
    /// The zip is broken or unsafe.
    #[error("the gitleaks zip is not safe to use: {0}")]
    BadZip(String),
    /// `gitleaks.exe` is not the pinned release. Nothing was installed.
    #[error(
        "gitleaks.exe does not match the pinned SHA-256 (expected {expected}, got {actual}); nothing was installed"
    )]
    HashMismatch {
        /// The pinned hash.
        expected: String,
        /// The hash of what was downloaded.
        actual: String,
    },
}

fn io_err(what: impl Into<String>) -> impl FnOnce(io::Error) -> SetupError {
    let what = what.into();
    move |source| SetupError::Io { what, source }
}

fn say(out: &mut (dyn Write + Send), line: &str) {
    // A closed output must not stop the install.
    let _ = writeln!(out, "{line}");
}

/// The headless shell folder the bundled Playwright runs (`chromium_headless_shell-<revision>`), read
/// from the `browsers.json` beside its CLI. `None` if that file can't be read.
#[must_use]
pub fn wanted_shell(playwright_cli: &Path) -> Option<String> {
    let text = std::fs::read_to_string(playwright_cli.with_file_name("browsers.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let revision = json["browsers"]
        .as_array()?
        .iter()
        .find(|browser| browser["name"] == "chromium-headless-shell")?["revision"]
        .as_str()?;
    Some(format!("chromium_headless_shell-{revision}"))
}

/// `true` if the Chromium this Playwright needs is installed: its exact revision when `browsers.json`
/// says which, else any Chromium folder. An older Chromium left by another Playwright does not count.
#[must_use]
pub fn has_wanted_chromium(options: &SetupOptions) -> bool {
    match wanted_shell(&options.playwright_cli) {
        Some(folder) => options.playwright_dir.join(folder).is_dir(),
        None => has_chromium(&options.playwright_dir),
    }
}

/// `true` if `dir` holds a `chromium-*` or `chromium_headless_shell-*` folder.
pub(crate) fn has_chromium(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name.starts_with("chromium-") || name.starts_with("chromium_headless_shell-"))
                && entry.path().is_dir()
        })
    })
}

/// Installs Chromium and gitleaks, skipping what is already there. Progress goes to `out`.
///
/// # Errors
/// If the Chromium install fails, the download fails, the zip is unsafe, `gitleaks.exe` does not
/// match its pinned SHA-256, or a file can't be written. No half-downloaded file is left behind,
/// and a good `gitleaks.exe` that was already installed is never touched by a failed run.
pub async fn run_setup(
    options: &SetupOptions,
    out: &mut (dyn Write + Send),
) -> Result<(), SetupError> {
    install_chromium(options, out).await?;
    install_gitleaks(options, out).await
}

async fn install_chromium(
    options: &SetupOptions,
    out: &mut (dyn Write + Send),
) -> Result<(), SetupError> {
    if has_wanted_chromium(options) {
        say(
            out,
            &format!(
                "Chromium: already installed in {}",
                options.playwright_dir.display()
            ),
        );
        return Ok(());
    }
    if !options.playwright_cli.is_file() {
        return Err(SetupError::Playwright(format!(
            "Playwright's CLI was not found at {} (set QA_PLAYWRIGHT_CLI)",
            options.playwright_cli.display()
        )));
    }
    std::fs::create_dir_all(&options.playwright_dir).map_err(io_err(format!(
        "cannot create {}",
        options.playwright_dir.display()
    )))?;
    say(out, "Chromium: installing (this can take a few minutes)...");
    let output = tokio::process::Command::new(&options.node)
        .arg(&options.playwright_cli)
        .args(["install", "chromium"])
        .env("PLAYWRIGHT_BROWSERS_PATH", &options.playwright_dir)
        .output()
        .await
        .map_err(|error| {
            SetupError::Playwright(format!(
                "could not start {}: {error}",
                options.node.display()
            ))
        })?;
    for bytes in [&output.stdout, &output.stderr] {
        let text = String::from_utf8_lossy(bytes);
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            say(out, &format!("  {line}"));
        }
    }
    if !output.status.success() {
        return Err(SetupError::Playwright(match output.status.code() {
            Some(code) => format!("the installer exited with code {code}"),
            None => "the installer was stopped".to_owned(),
        }));
    }
    if !has_wanted_chromium(options) {
        return Err(SetupError::Playwright(format!(
            "the installer finished but {} has no chromium folder",
            options.playwright_dir.display()
        )));
    }
    say(out, "Chromium: installed");
    Ok(())
}

async fn install_gitleaks(
    options: &SetupOptions,
    out: &mut (dyn Write + Send),
) -> Result<(), SetupError> {
    let target = options.cache_dir.join(EXE_NAME);
    let want = options.gitleaks_exe_sha256.trim().to_ascii_lowercase();
    if read_capped(&target).is_some_and(|bytes| sha256_hex(&bytes) == want) {
        say(
            out,
            &format!("gitleaks: already installed ({})", target.display()),
        );
        return Ok(());
    }
    std::fs::create_dir_all(&options.cache_dir).map_err(io_err(format!(
        "cannot create {}",
        options.cache_dir.display()
    )))?;
    let zip_part = options.cache_dir.join("gitleaks.zip.part");
    let exe_part = options.cache_dir.join("gitleaks.exe.part");
    say(out, "gitleaks: downloading...");
    let result = fetch_and_install(options, &want, &zip_part, &exe_part, &target).await;
    // Whatever happened, no partial file stays behind.
    let _ = std::fs::remove_file(&zip_part);
    let _ = std::fs::remove_file(&exe_part);
    result?;
    say(
        out,
        &format!(
            "gitleaks: installed ({}), SHA-256 checked",
            target.display()
        ),
    );
    Ok(())
}

async fn fetch_and_install(
    options: &SetupOptions,
    want: &str,
    zip_part: &Path,
    exe_part: &Path,
    target: &Path,
) -> Result<(), SetupError> {
    download(&options.gitleaks_url, zip_part).await?;
    let exe = extract_exe(zip_part)?;
    let actual = sha256_hex(&exe);
    if actual != want {
        return Err(SetupError::HashMismatch {
            expected: want.to_owned(),
            actual,
        });
    }
    std::fs::write(exe_part, &exe)
        .map_err(io_err(format!("cannot write {}", exe_part.display())))?;
    std::fs::rename(exe_part, target)
        .map_err(io_err(format!("cannot move it to {}", target.display())))
}

/// Reads a file, or `None` if it is missing, unreadable or bigger than [`MAX_EXE_BYTES`].
fn read_capped(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_EXE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_EXE_BYTES).then_some(bytes)
}

async fn download(url: &str, part: &Path) -> Result<(), SetupError> {
    let fail = |error: reqwest::Error| SetupError::Download(error.to_string());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(fail)?;
    let mut response = client.get(url).send().await.map_err(fail)?;
    if !response.status().is_success() {
        return Err(SetupError::Download(format!(
            "the server answered {}",
            response.status()
        )));
    }
    let mut file = tokio::fs::File::create(part)
        .await
        .map_err(io_err(format!("cannot create {}", part.display())))?;
    let mut total = 0_u64;
    while let Some(chunk) = response.chunk().await.map_err(fail)? {
        total += chunk.len() as u64;
        if total > MAX_ZIP_BYTES {
            return Err(SetupError::Download("the file is too big".to_owned()));
        }
        file.write_all(&chunk)
            .await
            .map_err(io_err(format!("cannot write {}", part.display())))?;
    }
    file.flush()
        .await
        .map_err(io_err(format!("cannot write {}", part.display())))
}

/// Reads only `gitleaks.exe` out of the zip. Any entry name with `..` rejects the whole zip.
fn extract_exe(zip_path: &Path) -> Result<Vec<u8>, SetupError> {
    let bad = |error: zip::result::ZipError| SetupError::BadZip(error.to_string());
    let file = std::fs::File::open(zip_path)
        .map_err(io_err(format!("cannot open {}", zip_path.display())))?;
    let mut archive = zip::ZipArchive::new(file).map_err(bad)?;
    let mut exe_index = None;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(bad)?;
        let name = entry.name().map_err(bad)?.replace('\\', "/");
        if name.contains("..") {
            return Err(SetupError::BadZip(format!(
                "entry `{name}` tries to leave its folder"
            )));
        }
        if name == EXE_NAME {
            exe_index = Some(index);
        }
    }
    let index = exe_index.ok_or_else(|| SetupError::BadZip(format!("no {EXE_NAME} inside")))?;
    let entry = archive.by_index(index).map_err(bad)?;
    if entry.size() > MAX_EXE_BYTES {
        return Err(SetupError::BadZip(format!(
            "{EXE_NAME} is bigger than 100 MiB"
        )));
    }
    let mut bytes = Vec::new();
    // The declared size can lie, so the read is capped too.
    entry
        .take(MAX_EXE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_err(format!("cannot unzip {EXE_NAME}")))?;
    if bytes.len() as u64 > MAX_EXE_BYTES {
        return Err(SetupError::BadZip(format!(
            "{EXE_NAME} is bigger than 100 MiB"
        )));
    }
    Ok(bytes)
}
