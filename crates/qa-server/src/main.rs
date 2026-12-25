//! The `qa` command.

use std::process::ExitCode;

use clap::Parser;
use qa_server::cli::{Cli, Command, run, version};

#[tokio::main]
async fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Version => version().await,
        Command::Run(args) => run(*args).await,
        Command::Setup | Command::Doctor(_) | Command::LintDoc(_) | Command::Serve(_) => {
            eprintln!("qa: this command is not wired in yet");
            ExitCode::from(2)
        }
    }
}
