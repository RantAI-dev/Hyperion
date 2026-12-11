//! The `hyperion` binary's library half. The binary in `main.rs` only parses the command line;
//! every command lives here so the end-to-end test can drive the same composition `serve
//! --with-worker` uses.
pub mod commands;
pub mod exit;
pub mod filter;
pub mod loader;
pub mod logging;
pub mod progress;
pub mod scorer;
pub mod serve;
