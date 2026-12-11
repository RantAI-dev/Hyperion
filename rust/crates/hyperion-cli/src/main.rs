//! The `hyperion` binary. Local commands (`eval`, `gate`, `import`, `suite`) need no server;
//! `migrate`, `serve`, `worker` and `healthcheck` run one. `serve --with-worker` is the whole
//! product in one process.
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use hyperion_cli::commands;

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
    /// Serve the tool table over stdio, calling a server at `--url`.
    Mcp(commands::mcp::McpArgs),
    /// Apply the database migrations and exit.
    Migrate,
    /// Serve the API, and the worker beside it with `--with-worker`.
    Serve(commands::serve::ServeArgs),
    /// Run only the background worker.
    Worker,
    /// Probe the local readiness route; the container's health check runs this.
    Healthcheck(commands::healthcheck::HealthcheckArgs),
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
        Command::Migrate => commands::migrate::run().await,
        Command::Mcp(args) => commands::mcp::run(args).await,
        Command::Serve(args) => commands::serve::run(args).await,
        Command::Worker => commands::worker::run().await,
        Command::Healthcheck(args) => commands::healthcheck::run(args).await,
    };
    ExitCode::from(code)
}
