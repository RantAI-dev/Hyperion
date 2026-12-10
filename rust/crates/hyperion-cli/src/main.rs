//! The `hyperion` binary. This slice covers the local commands; `serve`, `worker` and `migrate`
//! arrive with the server milestone.
mod commands;
mod exit;
mod filter;
mod loader;
mod progress;

use std::process::ExitCode;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "hyperion",
    version,
    about = "Trace, evaluate and gate AI agents.",
    after_help = "Exit codes: 0 passed, 1 gate failed, 2 usage or configuration error, 3 run error."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run a suite locally and report what happened.
    Eval {
        #[command(subcommand)]
        command: EvalCommand,
    },
    /// Re-evaluate a saved run against a gate, offline.
    Gate(commands::gate::GateArgs),
    /// Import a promptfoo or DeepEval test file into a suite.
    Import(commands::import::ImportArgs),
    /// Inspect suite files.
    Suite {
        #[command(subcommand)]
        command: SuiteCommand,
    },
}

#[derive(Debug, Subcommand)]
enum EvalCommand {
    /// Run every case of one or more suites.
    Run(commands::eval::RunArgs),
}

#[derive(Debug, Subcommand)]
enum SuiteCommand {
    /// Parse, validate and resolve suite files.
    Validate(commands::suite::ValidateArgs),
}

#[tokio::main]
async fn main() -> ExitCode {
    let code = match Cli::parse().command {
        Command::Eval {
            command: EvalCommand::Run(args),
        } => commands::eval::run(args).await,
        Command::Gate(args) => commands::gate::run(args),
        Command::Import(args) => commands::import::run(args),
        Command::Suite {
            command: SuiteCommand::Validate(args),
        } => commands::suite::validate(args),
    };
    ExitCode::from(code)
}
