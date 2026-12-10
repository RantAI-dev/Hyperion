//! Postgres access for Hyperion: connection with row-level security, the repositories the server
//! and worker use, the job queue, and a test harness that gives every test its own database.
//!
//! See docs/architecture.md for why there are two pools and what the tenant transaction promises.

pub mod crypto;
pub mod error;
pub mod models;
pub mod page;
pub mod pool;
pub mod repo;
pub mod tenant;
#[cfg(feature = "testing")]
pub mod testing;
pub mod time;

pub use error::DbError;
pub use page::{Page, PageRequest};
pub use pool::Db;
pub use tenant::Tx;
