//! Test harness: every test gets its own throwaway database, migrated and ready to use.
//!
//! Enabled by the `testing` feature. `HYPERION_TEST_DATABASE_URL` must be a superuser URL on a
//! server the test may create databases on; `scripts/dev-db.sh` prints one.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test harness"
)]

use std::str::FromStr;

use sqlx::AssertSqlSafe;
use sqlx::ConnectOptions;
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use uuid::Uuid;

use crate::Db;
use crate::error::DbError;
use crate::pool::{run_migrations, run_migrations_to};
use crate::repo::{orgs, projects};

/// The test server URL and a fresh database name; the harnesses share both.
fn base_and_name() -> (PgConnectOptions, String) {
    let url = std::env::var("HYPERION_TEST_DATABASE_URL").expect(
        "HYPERION_TEST_DATABASE_URL must point at a Postgres superuser; run scripts/dev-db.sh",
    );
    let base =
        PgConnectOptions::from_str(&url).expect("HYPERION_TEST_DATABASE_URL is not a Postgres URL");
    (base, format!("hyperion_test_{}", Uuid::now_v7().simple()))
}

/// Creates `name` on the server `base` points at.
async fn create_database(base: &PgConnectOptions, name: &str) {
    let server = base.clone().database("postgres");
    let admin = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(server)
        .await
        .expect("connect to the test server");
    sqlx::query(AssertSqlSafe(format!("create database \"{name}\"")))
        .execute(&admin)
        .await
        .expect("create the test database");
    admin.close().await;
}

/// Drops `name` on the server `base` points at.
async fn drop_database(base: &PgConnectOptions, name: &str) {
    let server = base.clone().database("postgres");
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(server)
        .await
        .expect("connect to the test server to drop");
    sqlx::query(AssertSqlSafe(format!(
        "drop database if exists \"{name}\" with (force)"
    )))
    .execute(&admin)
    .await
    .expect("drop the test database");
    admin.close().await;
}

/// A database created for one test. Call [`TestDb::drop_db`] at the end; nothing else cleans it up.
pub struct TestDb {
    pub db: Db,
    name: String,
    base: PgConnectOptions,
}

impl TestDb {
    /// Creates `hyperion_test_<uuid>`, migrates it and connects the app and admin pools.
    pub async fn new() -> Self {
        let (base, name) = base_and_name();
        create_database(&base, &name).await;

        let options = base.clone().database(&name);
        let setup = PgPoolOptions::new()
            .max_connections(2)
            .connect_with(options.clone())
            .await
            .expect("connect to the new test database");
        run_migrations(&setup)
            .await
            .expect("migrate the test database");
        setup.close().await;

        let db = Db::connect(options.to_url_lossy().as_ref(), 4)
            .await
            .expect("connect the test pools");
        Self { db, name, base }
    }

    /// The URL of this test's database, for a test that starts the binary with only environment
    /// variables.
    #[must_use]
    pub fn url(&self) -> String {
        self.base
            .clone()
            .database(&self.name)
            .to_url_lossy()
            .to_string()
    }

    /// Drops the database, closing whatever pools still point at it.
    pub async fn drop_db(&self) {
        drop_database(&self.base, &self.name).await;
    }
}

/// A database with no migrations applied, for a test that must plant a legacy row after one
/// migration and see the next one refuse it.
pub struct UnmigratedDb {
    name: String,
    base: PgConnectOptions,
    /// The owner connection; no role switch, so row-level security does not hide the planted row.
    pub pool: PgPool,
}

impl UnmigratedDb {
    /// Creates an empty `hyperion_test_<uuid>` and connects an owner pool to it.
    pub async fn new() -> Self {
        let (base, name) = base_and_name();
        create_database(&base, &name).await;
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .connect_with(base.clone().database(&name))
            .await
            .expect("connect to the new test database");
        Self { name, base, pool }
    }

    /// Applies the embedded migrations up to and including `version`.
    ///
    /// # Errors
    /// `DbError::Migrate` when a migration refuses the data already in the database.
    pub async fn migrate_to(&self, version: i64) -> Result<(), DbError> {
        run_migrations_to(&self.pool, version).await
    }

    /// Drops the database.
    pub async fn drop_db(&self) {
        self.pool.close().await;
        drop_database(&self.base, &self.name).await;
    }
}

/// Creates an org and a project in it; the ids most tests start from.
pub async fn seed_org(db: &Db, slug: &str) -> (Uuid, Uuid) {
    let mut tx = db.system().await.expect("open system transaction");
    let org = orgs::create(&mut tx, slug, slug, None)
        .await
        .expect("create the seed org");
    tx.commit().await.expect("commit the seed org");

    let mut tx = db.tenant(org.id).await.expect("open tenant transaction");
    let project = projects::create(
        &mut tx,
        org.id,
        "default",
        "Default",
        None,
        &serde_json::json!({}),
    )
    .await
    .expect("create the seed project");
    tx.commit().await.expect("commit the seed project");
    (org.id, project.id)
}

/// A `DbError::Conflict` carrying the given name, for tests that check the reason.
pub fn is_conflict(error: &DbError, name: &str) -> bool {
    matches!(error, DbError::Conflict(constraint) if constraint == name)
}
