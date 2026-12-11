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
    /// The app pool opens lazily, so connecting needs no `hyperion_app` role yet: on a fresh
    /// database `serve` and `migrate` connect, then [`Db::migrate`] creates the role before the
    /// first app query. An eager app pool would fail its `SET ROLE` and never reach the migration.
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
            .connect_lazy(database_url)?;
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
/// stop between two migrations and plant a row the next one must reject. Gated with the harness:
/// the workspace gate enables `testing` everywhere, so only a release build would see it unused.
#[cfg(feature = "testing")]
pub(crate) async fn run_migrations_to(pool: &PgPool, version: i64) -> Result<(), DbError> {
    sqlx::migrate!("../../../migrations")
        .run_to(version, pool)
        .await?;
    Ok(())
}

/// `url` with any password replaced by `***`, for logs and `Debug` output.
/// `postgres://app:s3cret@db:5432/hyperion` becomes `postgres://app:***@db:5432/hyperion`.
#[must_use]
pub fn url_without_password(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(authority_end);
    let Some((userinfo, host)) = authority.rsplit_once('@') else {
        return url.to_owned();
    };
    let user = userinfo.split_once(':').map_or(userinfo, |(user, _)| user);
    let hidden = if userinfo.contains(':') { ":***" } else { "" };
    format!("{scheme}://{user}{hidden}@{host}{tail}")
}

#[cfg(test)]
mod url_tests {
    use super::url_without_password;

    #[test]
    fn a_password_never_reaches_a_log() {
        assert_eq!(
            url_without_password("postgres://app:s3cret@db:5432/hyperion?sslmode=require"),
            "postgres://app:***@db:5432/hyperion?sslmode=require"
        );
        assert_eq!(
            url_without_password("postgres://p%40ss:x@y@db/h"),
            "postgres://p%40ss:***@db/h"
        );
        assert_eq!(
            url_without_password("postgres://app@db/h"),
            "postgres://app@db/h"
        );
        assert_eq!(url_without_password("postgres://db/h"), "postgres://db/h");
        assert_eq!(url_without_password("not a url"), "not a url");
    }
}
