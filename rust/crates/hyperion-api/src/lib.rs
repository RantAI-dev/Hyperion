//! The HTTP server: REST `/v1`, OTLP/HTTP ingest, auth and embed tokens. See docs/architecture.md.
//!
//! One module per concern: `config` parses the environment once, `server` builds the router and
//! runs it, `auth` resolves a request to a `Caller`, `access` resolves what that caller may reach,
//! `resources` holds one module per resource group. `docs/configuration.md` lists every variable.

pub mod access;
pub mod api_error;
pub mod auth;
pub mod client_ip;
pub mod config;
pub mod crypto;
pub mod error;
pub mod error_codes;
pub mod extract;
pub mod playground_limit;
pub mod resources;
pub mod server;
pub mod state;
pub mod views;

pub use config::{ApiConfig, ConfigError};
pub use server::{ApiStartError, bind, router, serve, serve_router, serve_until};
pub use state::AppState;
