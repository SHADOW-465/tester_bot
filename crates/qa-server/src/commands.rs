//! `qa lint-doc`, `qa setup`, `qa doctor` and `qa serve`: the command-line side of the modules
//! that do the work.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use qa_agents::AgentServiceEndpoints;
use qa_core::config::QaConfig;

use crate::app::{AppOptions, run_app};
use crate::cli::{
    AgentMode, AppArgs, DoctorArgs, LintArgs, ServeArgs, SetupArgs, load_env, overrides,
};
use crate::doctor::{Check, DoctorOptions, Level, run_doctor};
use crate::lint::lint_doc;
use crate::pipeline::{RunOptions, Transport};
use crate::research;
use crate::serve::{ServeConfig, load_token, serve};
use crate::service::LiveRuns;
use crate::setup::{SetupOptions, has_wanted_chromium, run_setup, wanted_shell};

/// `qa lint-doc`: 0 if the document is fine, 2 if it has problems.
pub fn lint(args: &LintArgs) -> ExitCode {
    let output = lint_doc(&args.file);
    if output.ok {
        println!("{}", output.text);
        ExitCode::SUCCESS
    } else {
        eprintln!("{}", output.text);
        ExitCode::from(2)
    }
}

/// `qa setup`.
pub async fn setup(args: SetupArgs) -> ExitCode {
    let options = SetupOptions::from_env();
    if let Err(error) = run_setup(&options, &mut std::io::stdout()).await {
        eprintln!("qa: setup failed: {error}");
        return ExitCode::from(2);
    }
    research_setup(args.research_zip.as_deref(), &options.cache_dir)
}

/// Where to look for the research ZIP: beside the install folder, in it, and in the current folder.
fn research_dirs() -> Vec<std::path::PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf));
    let mut dirs: Vec<std::path::PathBuf> = exe_dir
        .iter()
        .flat_map(|dir| {
            [
                Some(dir.clone()),
                dir.parent().map(std::path::Path::to_path_buf),
            ]
        })
        .flatten()
        .collect();
    dirs.push(std::path::PathBuf::from("."));
    dirs
}

/// The research step of `qa setup`: a missing ZIP is a WARN, never a failure.
fn research_setup(zip: Option<&std::path::Path>, cache_dir: &std::path::Path) -> ExitCode {
    let Some(zip) = research::find_zip(zip, &research_dirs()) else {
        println!(
            "WARN  research browser: no qa-research-*-win-x64.zip found, so web research is off. Download it from the same release and run `qa setup --research-zip <file>`"
        );
        return ExitCode::SUCCESS;
    };
    match research::install(&zip, cache_dir) {
        Ok((installed, research::InstallOutcome::AlreadyThere)) => {
            println!(
                "research browser: {} already installed and intact",
                installed.manifest.folder_name()
            );
            ExitCode::SUCCESS
        }
        Ok((installed, research::InstallOutcome::Installed)) => {
            println!(
                "research browser: installed {} (every file checked)",
                installed.manifest.folder_name()
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("qa: setup failed: research browser: {error}");
            ExitCode::from(2)
        }
    }
}

/// The research line for `qa doctor`: OK, WARN (not installed) or FAIL (a file does not match).
fn research_check_line(cache_dir: &std::path::Path) -> Check {
    let name = "research browser".to_owned();
    match research::installed(cache_dir) {
        None => Check {
            name,
            level: Level::Warn,
            detail: "not installed, so web research is off (run `qa setup` with the research ZIP)"
                .to_owned(),
        },
        Some(installed) => match research::verify(&installed) {
            Ok(()) => Check {
                name,
                level: Level::Ok,
                detail: format!(
                    "{} in {}",
                    installed.manifest.folder_name(),
                    installed.dir.display()
                ),
            },
            Err(why) => Check {
                name,
                level: Level::Fail,
                detail: why,
            },
        },
    }
}

/// `qa research-check`: start it, wait for the health check, stop it.
pub async fn research_check() -> ExitCode {
    let setup = SetupOptions::from_env();
    let Some(installed) = research::installed(&setup.cache_dir) else {
        eprintln!("qa: the research browser is not installed");
        return ExitCode::from(2);
    };
    let node = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("node.exe")))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from("node"));
    let options = research::StartOptions {
        node,
        install_dir: installed.dir,
        data_dir: setup.cache_dir.join("camoufox-data"),
        proxy: None,
        startup: Duration::from_secs(60),
    };
    match research::ResearchBrowser::start(&options).await {
        Ok(mut browser) => {
            println!("research browser is healthy at {}", browser.base_url);
            // Healthy only means the Node server is up; a page proves Camoufox itself starts
            let page = browser
                .read_page(
                    &format!("{}/health", browser.base_url),
                    Duration::from_secs(120),
                )
                .await;
            browser.stop().await;
            println!("research browser stopped");
            match page {
                Ok(text) if text.contains("browserRunning") => {
                    println!("research browser opened a page");
                    ExitCode::SUCCESS
                }
                Ok(_) => {
                    eprintln!("qa: the research browser's page had no content");
                    ExitCode::from(2)
                }
                Err(message) => {
                    eprintln!("qa: {message}");
                    ExitCode::from(2)
                }
            }
        }
        Err(message) => {
            eprintln!("qa: {message}");
            ExitCode::from(2)
        }
    }
}

/// `qa app`.
pub async fn app(args: AppArgs) -> ExitCode {
    match app_inner(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("qa: {message}");
            ExitCode::from(2)
        }
    }
}

async fn app_inner(args: AppArgs) -> Result<(), String> {
    let setup = SetupOptions::from_env();
    let out = args.out.unwrap_or_else(|| setup.cache_dir.join("runs"));
    let config = args.config.or_else(|| {
        [
            std::path::PathBuf::from("qa.toml"),
            setup.cache_dir.join("qa.toml"),
        ]
        .into_iter()
        .find(|p| p.is_file())
    });
    let mut template = RunOptions::new(String::new());
    template.env = load_env(args.env_file.as_deref())?;
    // Without a qa.toml there are no agents to build, so only the built-in checks can run.
    template.no_ai = config.is_none();
    template.config = config;
    template.sidecar.browser = args.browser_path.or(template.sidecar.browser);
    let runs = Arc::new(LiveRuns::new(template, out, args.max_concurrent));
    let options = AppOptions {
        port: args.port,
        token: args
            .no_window
            .then(|| std::env::var("QA_API_TOKEN").ok())
            .flatten()
            .filter(|token| token.chars().count() >= 16),
        window: !args.no_window,
        profile: setup.cache_dir.join("app-profile"),
    };
    run_app(runs, options, |addr| {
        println!("qa app is serving http://{addr}/ (close the window or press Ctrl+C to stop)");
    })
    .await
    .map_err(|error| error.to_string())
}

/// `qa doctor`: 2 if anything fails.
pub async fn doctor(args: DoctorArgs) -> ExitCode {
    let env = match load_env(args.env_file.as_deref()) {
        Ok(env) => env,
        Err(message) => {
            eprintln!("qa: {message}");
            return ExitCode::from(2);
        }
    };
    let config = match std::fs::read_to_string(&args.config) {
        Err(_) => None,
        Ok(text) => match QaConfig::parse(&text) {
            Ok(config) => Some(config),
            Err(error) => {
                eprintln!("qa: {}: {error}", args.config.display());
                return ExitCode::from(2);
            }
        },
    };
    let setup = SetupOptions::from_env();
    let options = DoctorOptions {
        out_dir: args.out,
        cache_dir: setup.cache_dir.clone(),
        playwright_dir: setup.playwright_dir.clone(),
        browser_path: args.browser_path,
        config,
        overrides: overrides(
            args.functional_model,
            args.security_model,
            args.report_model,
        ),
        env,
        no_ai: args.no_ai,
    };
    let mut report = run_doctor(&options).await;
    report.checks.push(research_check_line(&options.cache_dir));
    // A Chromium from another Playwright version passes the check above but cannot run our checks
    if options.browser_path.is_none()
        && !has_wanted_chromium(&setup)
        && let Some(folder) = wanted_shell(&setup.playwright_cli)
    {
        report.checks.push(Check {
            name: "chromium revision".to_owned(),
            level: Level::Fail,
            detail: format!(
                "{folder} is missing from {}. Run `qa setup`",
                options.playwright_dir.display()
            ),
        });
    }
    println!("{}", report.render());
    if report.has_failures() {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

/// `qa serve`.
pub async fn serve_api(args: ServeArgs) -> ExitCode {
    match serve_inner(args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("qa: {message}");
            ExitCode::from(2)
        }
    }
}

async fn serve_inner(args: ServeArgs) -> Result<(), String> {
    let token = load_token(&|name| std::env::var(name).ok(), args.token_file.as_deref())
        .map_err(|error| error.to_string())?;
    let mut template = RunOptions::new(String::new());
    template.env = load_env(args.env_file.as_deref())?;
    template.config = Some(args.config);
    template.no_ai = args.no_ai;
    template.rules_dir = args.rules_dir;
    template.roles_dir = args.roles_dir;
    template.sidecar.browser = args.browser_path.or(template.sidecar.browser);
    template.transport = match args.mode {
        AgentMode::InProcess => Transport::InProcess,
        AgentMode::Microservices => Transport::Microservices(AgentServiceEndpoints {
            functional_url: args.functional_url,
            security_url: args.security_url,
            report_url: args.report_url,
        }),
    };
    let runs = Arc::new(LiveRuns::new(template, args.out, args.max_concurrent));
    let config = ServeConfig {
        addr: args.addr,
        token,
        requests_per_minute: args.rate_limit,
        request_timeout: Duration::from_secs(30),
    };
    serve(
        runs,
        config,
        |addr| println!("qa is listening on http://{addr} (Ctrl+C to stop)"),
        async {
            let _ = tokio::signal::ctrl_c().await;
        },
    )
    .await
    .map_err(|error| error.to_string())
}
