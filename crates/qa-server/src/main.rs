//! The `qa` command.

use std::process::ExitCode;

use clap::Parser;
use qa_server::cli::{Cli, Command, run, version};
use qa_server::commands;

#[tokio::main]
async fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Version => version().await,
        Command::Setup => commands::setup().await,
        Command::Doctor(args) => commands::doctor(args).await,
        Command::LintDoc(args) => commands::lint(&args),
        Command::Run(args) => run(*args).await,
        Command::Serve(args) => commands::serve_api(args).await,
    }
}
