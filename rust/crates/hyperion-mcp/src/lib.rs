//! An MCP server for coding agents: thirty-four tools, each a call to the Hyperion REST API.
//!
//! The crate imports no other workspace crate. A [`Backend`] performs the HTTP call, so every
//! rule — auth, tenancy, scopes, rate limits, validation, audit, error bodies — is the API's.
//! `hyperion-cli` composes the transports (streamable HTTP in the `serve` process and stdio
//! under `hyperion mcp`); this crate only maps tools to requests and results to text.
//!
//! An API error becomes a tool result with `is_error`, never a protocol error, and a tool call
//! never panics: a backend that cannot reach the API says so as a tool result too.
pub mod backend;
pub mod backends;
pub mod call;
pub mod http;
pub mod server;
pub mod stdio;
pub mod tools;

pub use backend::{Backend, BackendError};
pub use backends::{DispatchBackend, HttpBackend};
pub use call::dispatch;
pub use http::streamable_http_service;
pub use server::McpServer;
pub use stdio::{StdioError, serve_stdio};
pub use tools::tools;
