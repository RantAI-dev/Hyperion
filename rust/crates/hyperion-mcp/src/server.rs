//! The MCP server: the tool table over the backend, with the caller's key forwarded.
//!
//! rmcp puts the HTTP request's headers into the tool handler's request context, which is where
//! the caller's `Authorization` comes from in the streamable HTTP transport; a transport with no
//! headers (stdio) passes none and the backend sends its own key.

use rmcp::RoleServer;
use rmcp::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, Implementation, ListToolsResult, ServerCapabilities,
    ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use serde_json::Value;

use crate::backend::Backend;
use crate::call::dispatch;
use crate::tools::tools;

/// The handler holds the backend; every session gets a clone of it.
pub struct McpServer<B> {
    backend: B,
}

impl<B: Backend> McpServer<B> {
    /// A server that runs every tool against `backend`.
    #[must_use]
    pub fn new(backend: B) -> Self {
        Self { backend }
    }
}

impl<B: Backend> ServerHandler for McpServer<B> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("hyperion", env!("CARGO_PKG_VERSION")))
    }

    async fn list_tools(
        &self,
        _request: Option<rmcp::model::PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, rmcp::ErrorData> {
        Ok(ListToolsResult {
            tools: tools(),
            ..ListToolsResult::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, rmcp::ErrorData> {
        let auth = context
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| {
                parts
                    .headers
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            });
        let arguments = request
            .arguments
            .map(Value::Object)
            .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
        let result = dispatch(&self.backend, &request.name, arguments, auth.as_deref()).await;
        Ok(result.into())
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tools().into_iter().find(|tool| tool.name == name)
    }
}
