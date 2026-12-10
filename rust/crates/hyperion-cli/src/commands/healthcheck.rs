//! `hyperion healthcheck`: probe this instance's readiness. The container's `HEALTHCHECK` runs it,
//! so it needs no curl in the runtime image.
//!
//! Exit `0` when `/readyz` answers `200`, `1` otherwise (or `2` when no port can be found).
use std::time::Duration;

use clap::Args;

use crate::exit;

const DEFAULT_LISTEN: &str = "0.0.0.0:8080";

#[derive(Debug, Args)]
pub struct HealthcheckArgs {
    /// The port to probe on 127.0.0.1; defaults to the port of HYPERION_LISTEN.
    #[arg(long, value_name = "PORT")]
    pub port: Option<u16>,
}

pub async fn run(args: HealthcheckArgs) -> u8 {
    let Some(port) = args.port.or_else(listen_port) else {
        eprintln!("hyperion healthcheck: --port is not set and HYPERION_LISTEN names no port");
        return exit::USAGE;
    };
    let url = format!("http://127.0.0.1:{port}/readyz");
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            eprintln!("hyperion healthcheck: could not build the HTTP client: {error}");
            return exit::RUN_ERROR;
        }
    };
    match client.get(&url).send().await {
        Ok(response) if response.status().is_success() => exit::OK,
        Ok(response) => {
            eprintln!("hyperion healthcheck: {url} answered {}", response.status());
            exit::GATE_FAILED
        }
        Err(error) => {
            eprintln!("hyperion healthcheck: {url} did not answer: {error}");
            exit::GATE_FAILED
        }
    }
}

/// The port the server was told to listen on, so a changed `HYPERION_LISTEN` is still probed.
fn listen_port() -> Option<u16> {
    let listen = std::env::var("HYPERION_LISTEN").unwrap_or_else(|_| DEFAULT_LISTEN.to_owned());
    listen.rsplit_once(':')?.1.parse().ok()
}
