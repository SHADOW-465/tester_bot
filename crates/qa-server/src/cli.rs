//! The `qa` command line.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use qa_core::types::RunMode;
use qa_llm::{EnvSource, ModelOverrides};
use qa_runner::SidecarOptions;

use crate::pipeline::{Cancel, RunOptions, RunResult, run_pipeline};
use crate::store::{REPORT_HTML, RunDir, state_word};

/// Website QA and safety checker for apps you own.
#[derive(Debug, Parser)]
#[command(name = "qa", version, about, propagate_version = true)]
pub struct Cli {
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// The subcommands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Print the tool, Node and Playwright versions.
    Version,
    /// Download the browser and gitleaks, and unpack the research browser if its ZIP is here.
    Setup(SetupArgs),
    /// Check that this machine is ready to run.
    Doctor(DoctorArgs),
    /// Check a `qa-doc.md` without running anything.
    LintDoc(LintArgs),
    /// Check a site and write `report.html`.
    Run(Box<RunArgs>),
    /// Serve the same checks over a small web API.
    Serve(ServeArgs),
    /// Open the desktop window: the same checks, with a page to start them and read reports.
    App(AppArgs),
    /// Start the research browser, wait for its health check and stop it (used by the release test).
    #[command(hide = true)]
    ResearchCheck,
}

/// `qa setup`.
#[derive(Debug, Args)]
pub struct SetupArgs {
    /// The research ZIP (`qa-research-*-win-x64.zip`). Without this, setup looks beside the install
    /// folder and in the current folder.
    #[arg(long)]
    pub research_zip: Option<PathBuf>,
}

/// `qa app`.
#[derive(Debug, Args)]
pub struct AppArgs {
    /// Folder for run output. Default `%LOCALAPPDATA%\qa\runs`.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// `qa.toml`. Without one, runs use the built-in checks only.
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// A file of `KEY=value` lines, read in addition to the environment.
    #[arg(long)]
    pub env_file: Option<PathBuf>,
    /// The port, or 0 for any free one.
    #[arg(long, default_value_t = 0)]
    pub port: u16,
    /// Do not open a window: just serve. Uses `QA_API_TOKEN` as the token if it is set.
    #[arg(long)]
    pub no_window: bool,
    /// Use this Chromium for the checks.
    #[arg(long)]
    pub browser_path: Option<PathBuf>,
    /// The most runs at once.
    #[arg(long, default_value_t = 2)]
    pub max_concurrent: usize,
}

/// `qa doctor`.
#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Folder for run output.
    #[arg(long, default_value = "qa-runs")]
    pub out: PathBuf,
    /// `qa.toml`, to check each agent's model and key.
    #[arg(long, default_value = "qa.toml")]
    pub config: PathBuf,
    /// A file of `KEY=value` lines, read in addition to the environment.
    #[arg(long)]
    pub env_file: Option<PathBuf>,
    /// Skip the AI checks.
    #[arg(long)]
    pub no_ai: bool,
    /// Use this Chromium.
    #[arg(long)]
    pub browser_path: Option<PathBuf>,
    /// Model for the functional agent, as `provider/model` or `model`.
    #[arg(long)]
    pub functional_model: Option<String>,
    /// Model for the security agent.
    #[arg(long)]
    pub security_model: Option<String>,
    /// Model for the report agent.
    #[arg(long)]
    pub report_model: Option<String>,
}

/// `qa lint-doc`.
#[derive(Debug, Args)]
pub struct LintArgs {
    /// The document to check.
    #[arg(default_value = "qa-doc.md")]
    pub file: PathBuf,
}

/// What a run may do to the site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ModeArg {
    /// Any request, to listed hosts.
    Full,
    /// `GET`, `HEAD` and `OPTIONS` only.
    Read,
}

impl From<ModeArg> for RunMode {
    fn from(mode: ModeArg) -> Self {
        match mode {
            ModeArg::Full => Self::Full,
            ModeArg::Read => Self::Read,
        }
    }
}

/// `qa run`.
#[derive(Debug, Args)]
pub struct RunArgs {
    /// The test document.
    #[arg(long, default_value = "qa-doc.md")]
    pub doc: PathBuf,
    /// Check this address instead of the document's `base_url`.
    #[arg(long)]
    pub url: Option<String>,
    /// Folder for run output.
    #[arg(long, default_value = "qa-runs")]
    pub out: PathBuf,
    /// `qa.toml`. Defaults to the one next to the document.
    #[arg(long)]
    pub config: Option<PathBuf>,
    /// A file of `KEY=value` lines (keys, test accounts), read in addition to the environment.
    #[arg(long)]
    pub env_file: Option<PathBuf>,
    /// Skip the AI agents: built-in checks only, and no key needed.
    #[arg(long)]
    pub no_ai: bool,
    /// A folder of rule packs that replace the bundled ones.
    #[arg(long)]
    pub rules_dir: Option<PathBuf>,
    /// A folder of role packs that replace the bundled ones.
    #[arg(long)]
    pub roles_dir: Option<PathBuf>,
    /// Model for the functional agent, as `provider/model` or `model`.
    #[arg(long)]
    pub functional_model: Option<String>,
    /// Model for the security agent.
    #[arg(long)]
    pub security_model: Option<String>,
    /// Model for the report agent.
    #[arg(long)]
    pub report_model: Option<String>,
    /// Use this Chromium instead of Playwright's.
    #[arg(long)]
    pub browser_path: Option<PathBuf>,
    /// Use an installed browser by channel name, such as `msedge`.
    #[arg(long)]
    pub browser_channel: Option<String>,
    /// The ownership code, for a live site: publish the same text at `/.well-known/qa-check.txt`.
    #[arg(long, env = "QA_OWNERSHIP_CODE", hide_env_values = true)]
    pub code: Option<String>,
    /// Overrides the document's mode.
    #[arg(long, value_enum)]
    pub mode: Option<ModeArg>,
    /// More allowed hosts, separated by commas.
    #[arg(long, value_delimiter = ',')]
    pub allow: Vec<String>,
    /// The most pages to crawl.
    #[arg(long, default_value_t = 25)]
    pub max_pages: usize,
    /// The most requests to send.
    #[arg(long, default_value_t = 500)]
    pub max_requests: u32,
    /// The longest the whole run may take.
    #[arg(long, default_value_t = 900)]
    pub max_seconds: u64,
}

/// `qa serve`.
#[derive(Debug, Args)]
pub struct ServeArgs {
    /// Where to listen.
    #[arg(long, default_value = "127.0.0.1:8080")]
    pub addr: std::net::SocketAddr,
    /// A file whose first line is the bearer token. `QA_API_TOKEN` is used if this is not given.
    #[arg(long)]
    pub token_file: Option<PathBuf>,
    /// Folder for run output.
    #[arg(long, default_value = "qa-runs")]
    pub out: PathBuf,
    /// `qa.toml`.
    #[arg(long, default_value = "qa.toml")]
    pub config: PathBuf,
    /// A file of `KEY=value` lines, read in addition to the environment.
    #[arg(long)]
    pub env_file: Option<PathBuf>,
    /// The most runs at once.
    #[arg(long, default_value_t = 2)]
    pub max_concurrent: usize,
    /// Requests per minute allowed from one caller.
    #[arg(long, default_value_t = 30)]
    pub rate_limit: u32,
    /// Where the three agents run.
    #[arg(long, value_enum, default_value = "in-process")]
    pub mode: AgentMode,
    /// The functional agent service, with `--mode microservices`.
    #[arg(long, default_value = "http://127.0.0.1:8081")]
    pub functional_url: String,
    /// The security agent service.
    #[arg(long, default_value = "http://127.0.0.1:8082")]
    pub security_url: String,
    /// The report agent service.
    #[arg(long, default_value = "http://127.0.0.1:8083")]
    pub report_url: String,
    /// Skip the AI agents in every run.
    #[arg(long)]
    pub no_ai: bool,
    /// Replaces the bundled rule packs.
    #[arg(long)]
    pub rules_dir: Option<PathBuf>,
    /// Replaces the bundled role packs.
    #[arg(long)]
    pub roles_dir: Option<PathBuf>,
    /// Use this Chromium.
    #[arg(long)]
    pub browser_path: Option<PathBuf>,
}

/// Where the agents run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AgentMode {
    /// In this process.
    InProcess,
    /// As separate services, over HTTP.
    Microservices,
}

/// The overrides, if any, as the model hub wants them.
#[must_use]
pub fn overrides(
    functional: Option<String>,
    security: Option<String>,
    report: Option<String>,
) -> ModelOverrides {
    ModelOverrides {
        functional,
        security,
        report,
    }
}

/// The environment, plus an env file if one was given.
///
/// # Errors
/// If the env file can't be read or understood. The message never repeats its contents.
pub fn load_env(env_file: Option<&Path>) -> Result<EnvSource, String> {
    match env_file {
        None => Ok(EnvSource::from_process()),
        Some(path) => EnvSource::from_process_and_env_file(path).map_err(|e| e.to_string()),
    }
}

/// `qa version`'s line.
#[must_use]
pub fn format_version(node: Option<&str>, playwright: Option<&str>) -> String {
    format!(
        "qa {} (node {}, playwright {})",
        env!("CARGO_PKG_VERSION"),
        node.unwrap_or("not found"),
        playwright.unwrap_or("not found"),
    )
}

/// Asks Node for its own version and for `playwright-core`'s, as seen from the sidecar's folder.
async fn tool_versions(options: &SidecarOptions) -> (Option<String>, Option<String>) {
    let ask = |args: Vec<String>, dir: Option<PathBuf>| {
        let node = options.node.clone();
        async move {
            let mut command = tokio::process::Command::new(node);
            command.args(args);
            if let Some(dir) = dir {
                command.current_dir(dir);
            }
            let output = command.output().await.ok().filter(|o| o.status.success())?;
            let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            (!text.is_empty()).then_some(text)
        }
    };
    let node = ask(vec!["-p".into(), "process.versions.node".into()], None).await;
    let dir = options.script.parent().map(Path::to_path_buf);
    let playwright = ask(
        vec![
            "-p".into(),
            "require('playwright-core/package.json').version".into(),
        ],
        dir,
    )
    .await;
    (node, playwright)
}

/// `qa version`.
pub async fn version() -> ExitCode {
    let (node, playwright) = tool_versions(&SidecarOptions::from_repo()).await;
    println!("{}", format_version(node.as_deref(), playwright.as_deref()));
    let cache = crate::setup::SetupOptions::from_env().cache_dir;
    if let Some(research) = crate::research::installed(&cache) {
        println!(
            "research browser: camofox-browser {}, Camoufox {}",
            research.manifest.camofox_version, research.manifest.camoufox_version
        );
    }
    ExitCode::SUCCESS
}

/// Turns Ctrl+C into a cancel. A second Ctrl+C quits at once.
fn watch_ctrl_c(cancel: Cancel) {
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_err() {
            return;
        }
        eprintln!("\nStopping... writing a partial report (Ctrl+C again to quit now)");
        cancel.cancel();
        if tokio::signal::ctrl_c().await.is_ok() {
            std::process::exit(130);
        }
    });
}

/// `qa run`.
pub async fn run(args: RunArgs) -> ExitCode {
    match run_inner(args).await {
        Ok(result) => {
            print_summary(&result);
            exit_code(result.exit_code())
        }
        Err(message) => {
            eprintln!("qa: {message}");
            ExitCode::from(2)
        }
    }
}

async fn run_inner(args: RunArgs) -> Result<RunResult, String> {
    let doc = std::fs::read_to_string(&args.doc)
        .map_err(|_| format!("cannot read the document at {}", args.doc.display()))?;
    let project_dir = args
        .doc
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let mut options = RunOptions::new(doc);
    options.env = load_env(args.env_file.as_deref())?;
    options.config = Some(
        args.config
            .clone()
            .unwrap_or_else(|| project_dir.join("qa.toml")),
    );
    options.project_dir = Some(project_dir);
    options.url = args.url;
    options.no_ai = args.no_ai;
    options.rules_dir = args.rules_dir;
    options.roles_dir = args.roles_dir;
    options.overrides = overrides(
        args.functional_model,
        args.security_model,
        args.report_model,
    );
    options.mode = args.mode.map(RunMode::from);
    options.allow = args.allow;
    options.code = args.code;
    options.max_pages = args.max_pages;
    options.max_requests = args.max_requests;
    options.max_seconds = args.max_seconds;
    options.sidecar.browser = args.browser_path.or(options.sidecar.browser);
    options.sidecar.channel = args.browser_channel;

    let dir = RunDir::create(&args.out).map_err(|error| {
        format!(
            "cannot create the run folder in {}: {error}",
            args.out.display()
        )
    })?;
    let cancel = Cancel::new();
    watch_ctrl_c(cancel.clone());
    Ok(run_pipeline(options, dir, cancel).await)
}

fn print_summary(result: &RunResult) {
    let note = result
        .note
        .as_ref()
        .map(|n| format!(": {n}"))
        .unwrap_or_default();
    println!("{}{note}", state_word(result.state).to_uppercase());
    println!("Outcome: {:?}", result.overall);
    let report = result.dir.join(REPORT_HTML);
    println!(
        "Report: {}",
        report.display().to_string().replace('\\', "/")
    );
}

fn exit_code(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(2))
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn c4_5_run_accepts_every_documented_option() {
        let cli = Cli::try_parse_from([
            "qa",
            "run",
            "--url",
            "http://localhost:3000",
            "--doc",
            "d.md",
            "--out",
            "o",
            "--env-file",
            ".env",
            "--no-ai",
            "--rules-dir",
            "r",
            "--roles-dir",
            "s",
            "--functional-model",
            "groq/a",
            "--security-model",
            "b",
            "--report-model",
            "c",
            "--browser-path",
            "chrome.exe",
            "--browser-channel",
            "msedge",
            "--code",
            "qa-1",
            "--mode",
            "read",
            "--allow",
            "a.com,b.com",
            "--max-pages",
            "3",
            "--max-requests",
            "9",
            "--max-seconds",
            "60",
        ])
        .unwrap();
        let Command::Run(args) = cli.command else {
            panic!("not run");
        };
        assert!(args.no_ai);
        assert_eq!(args.mode, Some(ModeArg::Read));
        assert_eq!(args.allow, ["a.com", "b.com"]);
        assert_eq!(
            (args.max_pages, args.max_requests, args.max_seconds),
            (3, 9, 60)
        );
        assert_eq!(args.browser_channel.as_deref(), Some("msedge"));
        assert_eq!(args.functional_model.as_deref(), Some("groq/a"));
    }

    #[test]
    fn c4_6_bad_input_is_a_clear_error_not_a_crash() {
        for args in [
            vec!["qa", "run", "--mode", "sideways"],
            vec!["qa", "run", "--max-pages", "many"],
            vec!["qa", "run", "--nonsense"],
            vec!["qa", "frobnicate"],
            vec!["qa"],
        ] {
            let error = Cli::try_parse_from(&args).unwrap_err();
            assert_eq!(error.exit_code(), 2, "{args:?}");
            assert!(error.to_string().len() > 3, "{args:?}");
        }
    }

    #[test]
    fn defaults_match_the_spec() {
        let Command::Run(args) = Cli::try_parse_from(["qa", "run"]).unwrap().command else {
            panic!("not run");
        };
        assert_eq!(args.doc, PathBuf::from("qa-doc.md"));
        assert_eq!(args.out, PathBuf::from("qa-runs"));
        assert_eq!(
            (args.max_pages, args.max_requests, args.max_seconds),
            (25, 500, 900)
        );
        let Command::Serve(serve) = Cli::try_parse_from(["qa", "serve"]).unwrap().command else {
            panic!("not serve");
        };
        assert_eq!(serve.addr.to_string(), "127.0.0.1:8080");
        assert_eq!((serve.max_concurrent, serve.rate_limit), (2, 30));
    }

    #[test]
    fn c4_1_version_line() {
        let line = format_version(Some("24.13.0"), Some("1.66.1"));
        assert_eq!(
            line,
            format!(
                "qa {} (node 24.13.0, playwright 1.66.1)",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert!(format_version(None, None).contains("node not found, playwright not found"));
    }

    #[test]
    fn exit_codes() {
        assert_eq!(
            format!("{:?}", exit_code(0)),
            format!("{:?}", ExitCode::from(0))
        );
        assert_eq!(
            format!("{:?}", exit_code(3)),
            format!("{:?}", ExitCode::from(3))
        );
    }
}
