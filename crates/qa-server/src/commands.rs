//! `qa lint-doc`, `qa setup`, `qa doctor` and `qa serve`: the command-line side of the modules
//! that do the work.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use qa_agents::AgentServiceEndpoints;
use qa_core::config::QaConfig;

use crate::cli::{AgentMode, DoctorArgs, LintArgs, ServeArgs, load_env, overrides};
use crate::doctor::{DoctorOptions, run_doctor};
use crate::lint::lint_doc;
use crate::pipeline::{RunOptions, Transport};
use crate::serve::{ServeConfig, load_token, serve};
use crate::service::LiveRuns;
use crate::setup::{SetupOptions, run_setup};

/// `qa lint-doc`: 0 if the document is fine, 2 if it has problems.
#[must_use]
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
pub async fn setup() -> ExitCode {
    let options = SetupOptions::from_env();
    match run_setup(&options, &mut std::io::stdout()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qa: setup failed: {error}");
            ExitCode::from(2)
        }
    }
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
        cache_dir: setup.cache_dir,
        playwright_dir: setup.playwright_dir,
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
    let report = run_doctor(&options).await;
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
