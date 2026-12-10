//! Connection setup: an admin pool as the URL's owner for migrations and platform writes, and an
//! app pool that switches every connection to `hyperion_app` so row-level security applies.
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use uuid::Uuid;

use crate::error::DbError;
use crate::tenant::{Tx, begin_system, begin_tenant};

/// The two pools a server or worker holds for the life of the process.
#[derive(Clone)]
pub struct Db {
    app: PgPool,
    admin: PgPool,
}

impl Db {
    /// Connects twice: `admin` as the URL's user; `app` with a `SET ROLE hyperion_app` hook, so
    /// every query the application makes is filtered by the policies in the migration.
    ///
    /// The role must exist; run [`Db::migrate`] first, or use the test harness, which migrates
    /// before it opens the app pool.
    ///
    /// # Errors
    /// A connection failure, or a role the URL's user cannot assume.
    pub async fn connect(database_url: &str, max_connections: u32) -> Result<Self, DbError> {
        let admin = PgPoolOptions::new()
            .max_connections(max_connections)
            .connect(database_url)
            .await?;
        let app = PgPoolOptions::new()
            .max_connections(max_connections)
            .after_connect(|connection, _meta| {
                Box::pin(async move {
                    sqlx::query("set role hyperion_app")
                        .execute(connection)
                        .await?;
                    Ok(())
                })
            })
            .connect(database_url)
            .await?;
        Ok(Self { app, admin })
    }

    /// Applies the forward-only migrations in `migrations/` on the owner connection and answers
    /// the highest version now applied, so `hyperion migrate` can say what it did.
    ///
    /// # Errors
    /// `DbError::Migrate` when a migration fails; the schema is left as the database has it.
    pub async fn migrate(&self) -> Result<i64, DbError> {
        run_migrations(&self.admin).await
    }

    /// True when the app pool answers `select 1`.
    pub async fn ready(&self) -> bool {
        sqlx::query_scalar::<_, i32>("select 1")
            .fetch_one(&self.app)
            .await
            .is_ok()
    }

    /// A transaction that sees one tenant, named `org_id`.
    ///
    /// # Errors
    /// A pool or connection failure.
    pub async fn tenant(&self, org_id: Uuid) -> Result<Tx, DbError> {
        begin_tenant(&self.app, org_id).await
    }

    /// A transaction with no tenant: identity tables and the `security definer` functions only.
    /// Tenant tables answer with no rows here, by design.
    ///
    /// # Errors
    /// A pool or connection failure.
    pub async fn system(&self) -> Result<Tx, DbError> {
        begin_system(&self.app).await
    }

    /// The owner pool: platform suites and cases (`org_id NULL`), migrations and nothing else.
    /// Crate-private so no caller can borrow an RLS-bypassing connection; the platform-suite
    /// functions in `repo::suites` are the only public door.
    #[must_use]
    pub(crate) fn admin_pool(&self) -> &PgPool {
        &self.admin
    }
}

/// Runs the embedded migrations on a given owner pool and answers the highest applied version.
pub(crate) async fn run_migrations(pool: &PgPool) -> Result<i64, DbError> {
    let migrator = sqlx::migrate!("../../../migrations");
    migrator.run(pool).await?;
    Ok(migrator
        .iter()
        .map(|migration| migration.version)
        .max()
        .unwrap_or(0))
}

/// Applies the embedded migrations up to and including `version`; the test harness uses it to
/// stop between two migrations and plant a row the next one must reject.
pub(crate) async fn run_migrations_to(pool: &PgPool, version: i64) -> Result<(), DbError> {
    sqlx::migrate!("../../../migrations")
        .run_to(version, pool)
        .await?;
    Ok(())
}
