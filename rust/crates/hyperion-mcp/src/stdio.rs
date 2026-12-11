//! The stdio transport: `hyperion mcp --url <base>` runs this, talking to the API over HTTP.
//!
//! Standard output is the MCP stream, so nothing writes to it here: logs configure their own
//! stderr writer in the composition root.

use crate::backend::Backend;
use crate::server::McpServer;

/// Why the server could not start or stopped with an error.
#[derive(Debug, thiserror::Error)]
pub enum StdioError {
    /// The stream could not be opened, or the peer never finished the handshake.
    #[error("the MCP server could not start: {source}")]
    Connect {
        /// What went wrong, for a person reading the log.
        #[source]
        source: Box<rmcp::service::ServerInitializeError>,
    },
    /// The server stopped for a reason other than the client disconnecting.
    #[error("the MCP server stopped: {source}")]
    Serve {
        /// What went wrong, for a person reading the log.
        #[source]
        source: tokio::task::JoinError,
    },
}

/// Serves the tool table on standard input and output until the client disconnects.
pub async fn serve_stdio<B: Backend>(backend: B) -> Result<(), StdioError> {
    let running = rmcp::serve_server(McpServer::new(backend), rmcp::transport::io::stdio_pipes())
        .await
        .map_err(|source| StdioError::Connect {
            source: Box::new(source),
        })?;
    running
        .waiting()
        .await
        .map_err(|source| StdioError::Serve { source })?;
    Ok(())
}
