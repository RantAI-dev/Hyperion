//! The background worker: claims jobs from Postgres, runs one handler per kind, and does the
//! scheduled monitor and retention work. It never serves HTTP and never imports `hyperion-api`.
//!
//! See `docs/architecture.md` and `docs/configuration.md`.
pub mod alerts;
pub mod config;
pub mod error;
pub mod events;
pub mod give_up;
pub mod gzip;
pub mod handlers;
pub mod job_loop;
pub mod judges;
pub mod observer;
pub mod payloads;
pub mod prices;
pub mod schedule;
pub mod secrets;
pub mod targets;
pub mod worker;

pub use config::{ALL_KINDS, ConfigError, WorkerConfig};
pub use error::{JobError, WorkerError};
pub use job_loop::{run, run_until, shutdown_signal};
pub use worker::Worker;
