//! `hyperion mcp`: serve the tool table over stdio, calling the server at `--url`.
//!
//! The key comes from `HYPERION_API_KEY`, never from a flag, so it cannot land in shell history
//! or a process list. Standard output is the MCP stream, so logs go to stderr.
use clap::Args;

use crate::{exit, logging};

#[derive(Debug, Args)]
pub struct McpArgs {
    /// The Hyperion server to talk to, such as `http://localhost:8080`.
    #[arg(long)]
    pub url: String,
}

pub async fn run(args: McpArgs) -> u8 {
    logging::init_stderr();
    match start(&args).await {
        Ok(()) => exit::OK,
        Err(error) => {
            eprintln!("hyperion mcp: {error}");
            error.exit_code()
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum McpError {
    #[error("HYPERION_API_KEY is not set")]
    MissingKey,
    #[error("{0}")]
    Serve(#[from] hyperion_mcp::StdioError),
}

impl McpError {
    /// `2` for a missing key, `3` for anything that failed at runtime.
    const fn exit_code(&self) -> u8 {
        match self {
            Self::MissingKey => exit::USAGE,
            Self::Serve(_) => exit::RUN_ERROR,
        }
    }
}

async fn start(args: &McpArgs) -> Result<(), McpError> {
    let key = std::env::var("HYPERION_API_KEY").map_err(|_| McpError::MissingKey)?;
    let backend = hyperion_mcp::HttpBackend::new(args.url.clone(), key);
    hyperion_mcp::serve_stdio(backend).await?;
    Ok(())
}
