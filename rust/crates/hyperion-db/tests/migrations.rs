//! Migration 0002 checks the references its triggers will guard: a database that already holds a
//! cross-tenant row must fail with an error naming the table and column, and must not record the
//! migration as applied. A platform parent stays legal.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use hyperion_db::DbError;
use hyperion_db::testing::UnmigratedDb;
use sqlx::PgPool;
use uuid::Uuid;

/// The two orgs and one row of each kind the migration has to check.
struct Fixture {
    org_a: Uuid,
    org_b: Uuid,
    project_b: Uuid,
    target_b: Uuid,
    suite_a: Uuid,
    suite_b: Uuid,
    case_a: Uuid,
    case_b: Uuid,
}

/// One trigger-guarded reference, with the name the migration is expected to print.
#[derive(Clone, Copy, Debug)]
enum Violation {
    SuiteParent,
    CaseSuite,
    OptOutSuite,
    OptOutCase,
    RunSuite,
    FeedbackCase,
    ScanSuite,
}

impl Violation {
    const ALL: [Self; 7] = [
        Self::SuiteParent,
        Self::CaseSuite,
        Self::OptOutSuite,
        Self::OptOutCase,
        Self::RunSuite,
        Self::FeedbackCase,
        Self::ScanSuite,
    ];

    fn expected(self) -> &'static str {
        match self {
            Self::SuiteParent => "suites.parent_suite_id",
            Self::CaseSuite => "cases.suite_id",
            Self::OptOutSuite => "case_opt_outs.suite_id",
            Self::OptOutCase => "case_opt_outs.case_id",
            Self::RunSuite => "runs.suite_id",
            Self::FeedbackCase => "feedback.case_id",
            Self::ScanSuite => "redteam_scans.suite_id",
        }
    }
}

/// Inserts orgs A and B, a project and target in B, and a suite and case in each org.
async fn seed(pool: &PgPool) -> Fixture {
    let fixture = Fixture {
        org_a: Uuid::now_v7(),
        org_b: Uuid::now_v7(),
        project_b: Uuid::now_v7(),
        target_b: Uuid::now_v7(),
        suite_a: Uuid::now_v7(),
        suite_b: Uuid::now_v7(),
        case_a: Uuid::now_v7(),
        case_b: Uuid::now_v7(),
    };

    sqlx::query("insert into orgs (id, slug, name) values ($1, 'org-a', 'A'), ($2, 'org-b', 'B')")
        .bind(fixture.org_a)
        .bind(fixture.org_b)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("insert into projects (id, org_id, slug, name) values ($1, $2, 'p', 'B')")
        .bind(fixture.project_b)
        .bind(fixture.org_b)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "insert into targets (id, org_id, project_id, key, name, kind)
         values ($1, $2, $3, 'bot', 'Bot', 'http')",
    )
    .bind(fixture.target_b)
    .bind(fixture.org_b)
    .bind(fixture.project_b)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into suites (id, org_id, level, key, name) values
           ($1, $2, 'org', 'a-suite', 'A'),
           ($3, $4, 'org', 'b-suite', 'B')",
    )
    .bind(fixture.suite_a)
    .bind(fixture.org_a)
    .bind(fixture.suite_b)
    .bind(fixture.org_b)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into cases (id, org_id, suite_id, key, spec) values
           ($1, $2, $3, 'a-case', '{}'),
           ($4, $5, $6, 'b-case', '{}')",
    )
    .bind(fixture.case_a)
    .bind(fixture.org_a)
    .bind(fixture.suite_a)
    .bind(fixture.case_b)
    .bind(fixture.org_b)
    .bind(fixture.suite_b)
    .execute(pool)
    .await
    .unwrap();

    fixture
}

/// Writes one row in org B that points at org A's parent.
async fn plant(pool: &PgPool, violation: Violation, fixture: &Fixture) {
    let id = Uuid::now_v7();
    match violation {
        Violation::SuiteParent => {
            sqlx::query(
                "insert into suites (id, org_id, level, key, name, parent_suite_id)
                 values ($1, $2, 'org', 'bad-parent', 'Bad', $3)",
            )
            .bind(id)
            .bind(fixture.org_b)
            .bind(fixture.suite_a)
            .execute(pool)
            .await
            .unwrap();
        }
        Violation::CaseSuite => {
            sqlx::query(
                "insert into cases (id, org_id, suite_id, key, spec)
                 values ($1, $2, $3, 'bad-suite', '{}')",
            )
            .bind(id)
            .bind(fixture.org_b)
            .bind(fixture.suite_a)
            .execute(pool)
            .await
            .unwrap();
        }
        Violation::OptOutSuite | Violation::OptOutCase => {
            let (suite_id, case_id) = match violation {
                Violation::OptOutSuite => (fixture.suite_a, fixture.case_b),
                _ => (fixture.suite_b, fixture.case_a),
            };
            sqlx::query(
                "insert into case_opt_outs (id, org_id, suite_id, case_id, reason)
                 values ($1, $2, $3, $4, 'legacy')",
            )
            .bind(id)
            .bind(fixture.org_b)
            .bind(suite_id)
            .bind(case_id)
            .execute(pool)
            .await
            .unwrap();
        }
        Violation::RunSuite => {
            sqlx::query(
                "insert into runs
                   (id, org_id, project_id, suite_id, target_id, status, trigger, resolved_suite)
                 values ($1, $2, $3, $4, $5, 'queued', 'manual', '{}')",
            )
            .bind(id)
            .bind(fixture.org_b)
            .bind(fixture.project_b)
            .bind(fixture.suite_a)
            .bind(fixture.target_b)
            .execute(pool)
            .await
            .unwrap();
        }
        Violation::FeedbackCase => {
            sqlx::query(
                "insert into feedback (id, org_id, project_id, trace_id, value, case_id)
                 values ($1, $2, $3, 'trace-1', 1, $4)",
            )
            .bind(id)
            .bind(fixture.org_b)
            .bind(fixture.project_b)
            .bind(fixture.case_a)
            .execute(pool)
            .await
            .unwrap();
        }
        Violation::ScanSuite => {
            sqlx::query(
                "insert into redteam_scans
                   (id, org_id, project_id, target_id, config, status, suite_id)
                 values ($1, $2, $3, $4, '{}', 'queued', $5)",
            )
            .bind(id)
            .bind(fixture.org_b)
            .bind(fixture.project_b)
            .bind(fixture.target_b)
            .bind(fixture.suite_a)
            .execute(pool)
            .await
            .unwrap();
        }
    }
}

/// The error plus every cause, which is where the raised table and column live.
fn describe(error: &DbError) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    text
}

#[tokio::test]
async fn a_cross_tenant_row_stops_migration_0002_and_names_its_column() {
    for violation in Violation::ALL {
        let test = UnmigratedDb::new().await;
        test.migrate_to(1).await.unwrap();
        let fixture = seed(&test.pool).await;
        plant(&test.pool, violation, &fixture).await;

        let error = test.migrate_to(2).await.unwrap_err();
        let message = describe(&error);
        assert!(
            message.contains(violation.expected()),
            "{violation:?} was not named in: {message}"
        );

        let applied: i64 =
            sqlx::query_scalar("select count(*) from _sqlx_migrations where version = 2")
                .fetch_one(&test.pool)
                .await
                .unwrap();
        assert_eq!(applied, 0, "0002 was recorded despite failing");

        test.drop_db().await;
    }
}

#[tokio::test]
async fn a_platform_parent_is_still_legal() {
    let test = UnmigratedDb::new().await;
    test.migrate_to(1).await.unwrap();
    let fixture = seed(&test.pool).await;

    let platform_suite = Uuid::now_v7();
    let platform_case = Uuid::now_v7();
    sqlx::query(
        "insert into suites (id, org_id, level, key, name, is_auto_attached)
         values ($1, null, 'platform', 'platform', 'Platform', true)",
    )
    .bind(platform_suite)
    .execute(&test.pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into suites (id, org_id, level, key, name, parent_suite_id)
         values ($1, $2, 'org', 'extended', 'Extended', $3)",
    )
    .bind(Uuid::now_v7())
    .bind(fixture.org_a)
    .bind(platform_suite)
    .execute(&test.pool)
    .await
    .unwrap();
    sqlx::query(
        "insert into cases (id, org_id, suite_id, key, spec) values
           ($1, $2, $3, 'tenant-case', '{}'),
           ($4, null, $3, 'platform-case', '{}')",
    )
    .bind(Uuid::now_v7())
    .bind(fixture.org_b)
    .bind(platform_suite)
    .bind(platform_case)
    .execute(&test.pool)
    .await
    .unwrap();

    test.migrate_to(2).await.unwrap();
    let applied: i64 =
        sqlx::query_scalar("select count(*) from _sqlx_migrations where version = 2")
            .fetch_one(&test.pool)
            .await
            .unwrap();
    assert_eq!(applied, 1);

    test.drop_db().await;
}

/// 0006 creates a unique index on online scores. A database that already wrote the same metric
/// twice for one evaluator and trace must not make the migration fail: it keeps the earliest row,
/// then the index exists and the duplicates are gone.
#[tokio::test]
async fn migration_0006_deduplicates_online_scores_before_the_unique_index() {
    let test = UnmigratedDb::new().await;
    test.migrate_to(2).await.unwrap();
    let fixture = seed(&test.pool).await;
    let evaluator = Uuid::now_v7();
    let earliest = Uuid::now_v7();
    let latest = Uuid::now_v7();
    for (id, created_at) in [(earliest, "now() - interval '1 hour'"), (latest, "now()")] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "insert into scores
               (id, org_id, project_id, trace_id, metric, value, is_passed, source,
                online_evaluator_id, created_at)
             values ($1, $2, $3, 'trace-one', 'quality', 0.5, true, 'rule', $4, {created_at})"
        )))
        .bind(id)
        .bind(fixture.org_b)
        .bind(fixture.project_b)
        .bind(evaluator)
        .execute(&test.pool)
        .await
        .unwrap();
    }

    test.migrate_to(6).await.unwrap();

    let kept: Vec<Uuid> = sqlx::query_scalar("select id from scores where trace_id = 'trace-one'")
        .fetch_all(&test.pool)
        .await
        .unwrap();
    assert_eq!(kept, vec![earliest], "the earliest row survives the dedupe");
    let index: i64 = sqlx::query_scalar(
        "select count(*) from pg_indexes
         where indexname = 'uq_scores_online_evaluator_trace_metric'",
    )
    .fetch_one(&test.pool)
    .await
    .unwrap();
    assert_eq!(index, 1, "0006 created its unique index");

    test.drop_db().await;
}
