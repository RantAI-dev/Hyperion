//! The streamable HTTP transport: `hyperion serve` mounts the returned service at `/v1/mcp`.

use std::sync::Arc;

use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};

use crate::backend::Backend;
use crate::server::McpServer;

/// A streamable HTTP service running the tool table against `backend`, one server per session.
///
/// The body limit is the API's own (`HYPERION_MAX_BODY_BYTES`): the router enforces it too, but
/// naming it here keeps a single number. The allowed-hosts check is off — an instance behind a
/// reverse proxy serves a public hostname, which rmcp's loopback-only default would refuse; the
/// API key is the authentication, as it is on every other route.
#[must_use]
pub fn streamable_http_service<B: Backend>(
    backend: B,
    max_body_bytes: usize,
) -> StreamableHttpService<McpServer<B>, LocalSessionManager> {
    StreamableHttpService::new(
        move || Ok(McpServer::new(backend.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            .disable_allowed_hosts()
            .with_max_request_body_bytes(max_body_bytes),
    )
}
