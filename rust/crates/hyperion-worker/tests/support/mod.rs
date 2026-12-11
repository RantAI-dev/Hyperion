//! Shared setup for the worker tests: a throwaway database, a project, and the rows a handler
//! reads. Every helper writes through the tenant transaction, so row-level security applies.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_arguments,
    dead_code,
    reason = "tests: a shared fixture is not used by every test binary"
)]

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use hyperion_core::redteam::{Plugin, ScanConfig, Strategy};
use hyperion_core::{
    Assertion, AssertionKind, CaseInput, CasePolicy, CaseSpec, SuiteDefaults, SuiteSpec,
};
use hyperion_db::Db;
use hyperion_db::crypto::Cipher;
use hyperion_db::models::export::TraceExportDestination;
use hyperion_db::repo::{jobs, trace_exports};
use hyperion_db::testing::{TestDb, seed_org};
use hyperion_worker::{ALL_KINDS, Worker, WorkerConfig};
use serde_json::{Value, json};
use uuid::Uuid;

pub const KEY: [u8; 32] = [7_u8; 32];

pub struct Fixture {
    pub test: TestDb,
    pub org: Uuid,
    pub project: Uuid,
}

impl Fixture {
    pub async fn new() -> Self {
        let test = TestDb::new().await;
        let (org, project) = seed_org(&test.db, "org").await;
        Self { test, org, project }
    }

    pub fn db(&self) -> &Db {
        &self.test.db
    }

    pub fn worker(&self) -> Worker {
        self.worker_with(WorkerConfig::for_test("postgres://unused"))
    }

    pub fn worker_with(&self, config: WorkerConfig) -> Worker {
        Worker::new(self.test.db.clone(), config).unwrap()
    }

    pub fn worker_strict(&self) -> Worker {
        let mut config = WorkerConfig::for_test("postgres://unused");
        config.egress.allow_private_networks = false;
        self.worker_with(config)
    }

    pub async fn drop(self) {
        self.test.drop_db().await;
    }

    pub async fn sql(&self, statement: &str) -> sqlx::postgres::PgQueryResult {
        let mut tx = self.db().tenant(self.org).await.unwrap();
        let result = sqlx::query(sqlx::AssertSqlSafe(statement.to_owned()))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        result
    }

    /// A target and one published version, both pointing at the given adapter config.
    pub async fn target(&self, kind: &str, config: Value, model: Option<&str>) -> (Uuid, Uuid) {
        let target_id = Uuid::now_v7();
        let version_id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into targets (id, org_id, project_id, key, name, kind, config, is_redteam_allowed)
             values ($1, $2, $3, $4, $4, $5, $6, true)",
        )
        .bind(target_id)
        .bind(self.org)
        .bind(self.project)
        .bind(format!("t-{}", target_id.simple()))
        .bind(kind)
        .bind(&config)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "insert into target_versions
               (id, org_id, project_id, target_id, version, label, model, config_override)
             values ($1, $2, $3, $4, 1, 'v1', $5, '{}')",
        )
        .bind(version_id)
        .bind(self.org)
        .bind(self.project)
        .bind(target_id)
        .bind(model)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        (target_id, version_id)
    }

    /// Another version of an existing target, with a config override the worker merges.
    pub async fn target_version(&self, target_id: Uuid, config_override: Value) -> Uuid {
        let version_id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into target_versions
               (id, org_id, project_id, target_id, version, label, config_override)
             select $1, $2, $3, $4, coalesce(max(version), 0) + 1, 'v2', $5
             from target_versions where target_id = $4",
        )
        .bind(version_id)
        .bind(self.org)
        .bind(self.project)
        .bind(target_id)
        .bind(&config_override)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        version_id
    }

    /// A suite row the run can point at; the worker reads the run's resolved suite, not this row.
    pub async fn suite(&self, key: &str, gate: Value) -> Uuid {
        let suite_id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into suites (id, org_id, project_id, level, key, name, defaults, gate)
             values ($1, $2, $3, 'org', $4, $4, '{}', $5)",
        )
        .bind(suite_id)
        .bind(self.org)
        .bind(self.project)
        .bind(key)
        .bind(&gate)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        suite_id
    }

    /// A queued run carrying the resolved suite the handler should execute.
    pub async fn run(
        &self,
        suite_id: Uuid,
        target_id: Uuid,
        version_id: Uuid,
        suite: &SuiteSpec,
        status: &str,
        budget_micro_usd: Option<i64>,
        baseline: Option<Uuid>,
    ) -> Uuid {
        let run_id = Uuid::now_v7();
        let resolved = serde_json::to_value(suite).unwrap();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into runs
               (id, org_id, project_id, suite_id, target_id, target_version_id, status, trigger,
                resolved_suite, budget_micro_usd, baseline_run_id)
             values ($1, $2, $3, $4, $5, $6, $7, 'manual', $8, $9, $10)",
        )
        .bind(run_id)
        .bind(self.org)
        .bind(self.project)
        .bind(suite_id)
        .bind(target_id)
        .bind(version_id)
        .bind(status)
        .bind(&resolved)
        .bind(budget_micro_usd)
        .bind(baseline)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        run_id
    }

    /// Pins how many trials per case a queued run takes, as `POST /runs` with `trials` does.
    pub async fn pin_trials(&self, run_id: Uuid, trials: i32) {
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query("update runs set trials_per_case = $2 where id = $1")
            .bind(run_id)
            .bind(trials)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    pub async fn enqueue(&self, kind: &str, payload: Value, dedupe: Option<&str>) -> Uuid {
        let mut tx = self.db().tenant(self.org).await.unwrap();
        let id = jobs::enqueue(
            &mut tx,
            &jobs::NewJob {
                org_id: self.org,
                project_id: Some(self.project),
                kind,
                payload: &payload,
                dedupe_key: dedupe,
                run_after: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn claim(&self) -> hyperion_db::models::ops::ClaimedJob {
        let kinds: Vec<String> = ALL_KINDS.iter().map(|kind| (*kind).to_owned()).collect();
        jobs::claim(self.db(), "test-worker", &kinds)
            .await
            .unwrap()
            .expect("a job is queued")
    }

    pub async fn claim_kind(&self, kind: &str) -> hyperion_db::models::ops::ClaimedJob {
        let kinds = vec![kind.to_owned()];
        jobs::claim(self.db(), "test-worker", &kinds)
            .await
            .unwrap()
            .expect("a job of that kind is queued")
    }

    pub async fn process(
        &self,
        job: &hyperion_db::models::ops::ClaimedJob,
    ) -> Result<(), hyperion_worker::JobError> {
        self.worker().handle(job).await
    }

    pub async fn put_secret(&self, name: &str, value: &str) {
        let cipher = Cipher::new(&KEY).unwrap();
        let ciphertext = cipher.encrypt(value.as_bytes()).unwrap();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        hyperion_db::repo::secrets::upsert(&mut tx, self.org, self.project, name, &ciphertext)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    pub async fn judge(&self, base_url: &str, model: &str, secret_name: &str) -> Uuid {
        let judge_id = Uuid::now_v7();
        let config = json!({
            "baseUrl": base_url,
            "apiKeySecret": secret_name,
            "temperature": 0.0,
        });
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into judges (id, org_id, project_id, key, name, provider, model, config, is_default)
             values ($1, $2, $3, $4, $4, 'openai', $5, $6, true)",
        )
        .bind(judge_id)
        .bind(self.org)
        .bind(self.project)
        .bind(format!("judge-{}", judge_id.simple()))
        .bind(model)
        .bind(&config)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        judge_id
    }

    pub async fn webhook(&self, url: &str, event_types: &[&str], secret: &str) -> Uuid {
        let cipher = Cipher::new(&KEY).unwrap();
        let ciphertext = cipher.encrypt(secret.as_bytes()).unwrap();
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into webhooks (id, org_id, project_id, url, secret_ciphertext, event_types)
             values ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(url)
        .bind(&ciphertext)
        .bind(event_types)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn export_destination(
        &self,
        endpoint: &str,
        bucket: &str,
        prefix: &str,
        schedule: &str,
        watermark: DateTime<Utc>,
    ) -> Uuid {
        let cipher = Cipher::new(&KEY).unwrap();
        let access = cipher.encrypt(b"test-access-key").unwrap();
        let secret = cipher.encrypt(b"test-secret-key").unwrap();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        let row = trace_exports::create(
            &mut tx,
            &trace_exports::NewDestination {
                org_id: self.org,
                project_id: self.project,
                endpoint,
                region: "us-east-1",
                bucket,
                prefix,
                access_key_id_ciphertext: &access,
                secret_access_key_ciphertext: &secret,
                credential_hint: "…-key",
                path_style: true,
                schedule,
                is_enabled: true,
                watermark,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        row.id
    }

    pub async fn export_row(&self, id: Uuid) -> TraceExportDestination {
        let mut tx = self.db().tenant(self.org).await.unwrap();
        let row = trace_exports::get(&mut tx, self.org, id)
            .await
            .unwrap()
            .unwrap();
        tx.commit().await.unwrap();
        row
    }

    /// A trace whose storage time is explicit, which is what an export window selects on.
    pub async fn trace_at(&self, trace_id: &str, created_at: DateTime<Utc>) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into traces
               (id, org_id, project_id, trace_id, name, status, input, output, started_at,
                created_at)
             values ($1, $2, $3, $4, 'trace', 'ok', 'question', 'answer', $5, $5)",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(trace_id)
        .bind(created_at)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// A trace with a large explicit input, for the streaming-upload test.
    pub async fn trace_at_with_input(
        &self,
        trace_id: &str,
        created_at: DateTime<Utc>,
        input_bytes: i32,
    ) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into traces
               (id, org_id, project_id, trace_id, name, status, input, output, started_at,
                created_at)
             values ($1, $2, $3, $4, 'trace', 'ok', $5, 'answer', $6, $6)",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(trace_id)
        .bind(noise(
            usize::try_from(input_bytes).unwrap(),
            id.as_u128() as u64,
        ))
        .bind(created_at)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// A span whose storage time is explicit.
    pub async fn span_at(&self, trace_id: &str, span_id: &str, created_at: DateTime<Utc>) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into spans
               (id, org_id, project_id, trace_id, span_id, name, status, started_at, created_at)
             values ($1, $2, $3, $4, $5, 'span', 'ok', $6, $6)",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(trace_id)
        .bind(span_id)
        .bind(created_at)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// A Slack or PagerDuty channel row, with its destination encrypted under the test key.
    pub async fn alert_channel(
        &self,
        kind: &str,
        destination: &str,
        region: Option<&str>,
        event_types: &[&str],
    ) -> Uuid {
        let cipher = Cipher::new(&KEY).unwrap();
        let ciphertext = cipher.encrypt(destination.as_bytes()).unwrap();
        let hint = format!("…{}", &destination[destination.len().saturating_sub(4)..]);
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into alert_channels
               (id, org_id, project_id, kind, name, target_ciphertext, hint, region, event_types)
             values ($1, $2, $3, $4, $4, $5, $6, $7, $8)",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(kind)
        .bind(&ciphertext)
        .bind(hint)
        .bind(region)
        .bind(event_types)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn trace(&self, trace_id: &str, output: &str, target_key: Option<&str>) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into traces
               (id, org_id, project_id, trace_id, name, target_key, status, input, output,
                duration_ms, started_at)
             values ($1, $2, $3, $4, 'trace', $5, 'ok', 'question', $6, 120, now())",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(trace_id)
        .bind(target_key)
        .bind(output)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn online_evaluator(
        &self,
        assertion: Value,
        sample_rate: f64,
        filter: Value,
    ) -> Uuid {
        self.scoped_evaluator(assertion, sample_rate, filter, "trace", 30)
            .await
    }

    /// One evaluator with an explicit scope; `idle` matters only for `session`.
    pub async fn scoped_evaluator(
        &self,
        assertion: Value,
        sample_rate: f64,
        filter: Value,
        scope: &str,
        session_idle_minutes: i32,
    ) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into online_evaluators
               (id, org_id, project_id, name, assertion, sample_rate, filter, scope,
                session_idle_minutes)
             values ($1, $2, $3, 'evaluator', $4, $5, $6, $7, $8)",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(&assertion)
        .bind(sample_rate)
        .bind(&filter)
        .bind(scope)
        .bind(session_idle_minutes)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    /// A trace in a conversation, with the start time the session idleness is measured from.
    pub async fn session_trace(
        &self,
        trace_id: &str,
        session_id: &str,
        input: &str,
        output: &str,
        minutes_ago: i64,
        target_key: Option<&str>,
    ) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into traces
               (id, org_id, project_id, trace_id, session_id, external_user_id, name, target_key,
                status, input, output, duration_ms, started_at, created_at)
             values ($1, $2, $3, $4, $5, 'user-1', 'turn', $6, 'ok', $7, $8, 120,
                     now() - make_interval(mins => $9::int),
                     now() - make_interval(mins => $9::int))",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(trace_id)
        .bind(session_id)
        .bind(target_key)
        .bind(input)
        .bind(output)
        .bind(minutes_ago)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn slo(&self, indicator: &str, comparator: &str, objective: f64) -> Uuid {
        let id = Uuid::now_v7();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into slos
               (id, org_id, project_id, name, indicator, comparator, objective, window_minutes)
             values ($1, $2, $3, 'monitor', $4, $5, $6, 60)",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(indicator)
        .bind(comparator)
        .bind(objective)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn scan(&self, target_id: Uuid, config: &ScanConfig) -> Uuid {
        let id = Uuid::now_v7();
        let value = serde_json::to_value(config).unwrap();
        let mut tx = self.db().tenant(self.org).await.unwrap();
        sqlx::query(
            "insert into redteam_scans (id, org_id, project_id, target_id, config, status)
             values ($1, $2, $3, $4, $5, 'queued')",
        )
        .bind(id)
        .bind(self.org)
        .bind(self.project)
        .bind(target_id)
        .bind(&value)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn count(&self, sql: &'static str, id: Uuid) -> i64 {
        let mut tx = self.db().tenant(self.org).await.unwrap();
        let count = sqlx::query_scalar::<_, i64>(sql)
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        count
    }

    pub async fn jobs_of_kind(&self, kind: &str) -> Vec<hyperion_db::models::ops::Job> {
        let mut tx = self.db().tenant(self.org).await.unwrap();
        let jobs = sqlx::query_as::<_, hyperion_db::models::ops::Job>(
            "select * from jobs where org_id = $1 and kind = $2 order by created_at, id",
        )
        .bind(self.org)
        .bind(kind)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        jobs
    }
}

/// The common HTTP target config: send the case text, read `output` and token usage back.
pub fn http_target(url: &str) -> Value {
    json!({
        "method": "POST",
        "url": url,
        "headers": {},
        "body": {"input": "{{ input }}"},
        "response": {
            "text": "/output",
            "tokensInput": "/usage/input",
            "tokensOutput": "/usage/output",
            "model": "/model"
        }
    })
}

pub fn contains(value: &str) -> Assertion {
    Assertion {
        kind: AssertionKind::Contains {
            value: value.to_owned(),
        },
        metric: None,
        threshold: None,
        negate: false,
        weight: None,
    }
}

pub fn rubric(value: &str) -> Assertion {
    Assertion {
        kind: AssertionKind::LlmRubric {
            value: value.to_owned(),
        },
        metric: None,
        threshold: None,
        negate: false,
        weight: None,
    }
}

pub fn negated_contains(value: &str) -> Assertion {
    Assertion {
        kind: AssertionKind::Contains {
            value: value.to_owned(),
        },
        metric: None,
        threshold: None,
        negate: true,
        weight: None,
    }
}

pub fn http_scorer(url: &str) -> Assertion {
    Assertion {
        kind: AssertionKind::Http {
            url: url.to_owned(),
            headers: BTreeMap::new(),
            timeout_ms: None,
        },
        metric: None,
        threshold: None,
        negate: false,
        weight: None,
    }
}

pub fn script_scorer(command: &[&str]) -> Assertion {
    Assertion {
        kind: AssertionKind::Script {
            command: command.iter().map(ToString::to_string).collect(),
            timeout_ms: None,
        },
        metric: None,
        threshold: None,
        negate: false,
        weight: None,
    }
}

pub fn case(key: &str, input: &str, assert: Vec<Assertion>) -> CaseSpec {
    CaseSpec {
        key: key.to_owned(),
        description: None,
        input: Some(CaseInput::Text(input.to_owned())),
        simulate: None,
        attack: None,
        vars: BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert,
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    }
}

pub fn suite(key: &str, cases: Vec<CaseSpec>) -> SuiteSpec {
    SuiteSpec {
        version: 1,
        key: key.to_owned(),
        name: key.to_owned(),
        description: None,
        extends: Vec::new(),
        target: None,
        judge: None,
        defaults: SuiteDefaults::default(),
        triggers: Vec::new(),
        opt_outs: BTreeMap::new(),
        cases,
    }
}

pub fn scan_config(canaries: Vec<String>) -> ScanConfig {
    ScanConfig {
        plugins: vec![Plugin::SystemPromptLeak],
        strategies: vec![Strategy::Direct],
        languages: vec!["en".to_owned()],
        cases_per_plugin: 1,
        purpose: "Help bank customers".to_owned(),
        canaries,
        sensitive_tools: Vec::new(),
        foreign_tenant_hint: None,
        foreign_data_canaries: Vec::new(),
        foreign_object_ids: Vec::new(),
        seed: 3,
    }
}

/// HMAC-SHA256, written the way a receiver library does, to check the worker's signature.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut block = [0_u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        block[..digest.len()].copy_from_slice(&digest);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

/// Text that gzip cannot shrink much: a xorshift stream over the 64 base64 letters, about six bits
/// of entropy per byte. Export tests that count upload parts need input that stays large compressed.
pub fn noise(len: usize, seed: u64) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            char::from(ALPHABET[(state & 63) as usize])
        })
        .collect()
}
