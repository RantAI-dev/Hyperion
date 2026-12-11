//! Online evaluation sampling/filters and judge calibration.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "tests"
)]

mod support;

use hyperion_db::models::library::{CalibrationItem, Judge};
use hyperion_db::models::run::ScoreRecord;
use support::Fixture;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn online_evaluation_scores_once_per_matching_evaluator_and_is_deterministic() {
    let fixture = Fixture::new().await;
    let trace = fixture
        .trace("4bf92f3577b34da6a3ce929d0e0e4736", "refund approved", None)
        .await;
    let matching = fixture
        .online_evaluator(
            serde_json::json!({"type": "contains", "value": "refund"}),
            1.0,
            serde_json::json!({}),
        )
        .await;
    fixture
        .online_evaluator(
            serde_json::json!({"type": "contains", "value": "refund"}),
            1.0,
            serde_json::json!({"targetKey": "another-agent"}),
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"traceRowId": trace}),
            None,
        )
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let scores = sqlx::query_as::<_, ScoreRecord>("select * from scores order by id")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        scores.len(),
        1,
        "one matching evaluator, one score, even after a retry"
    );
    assert_eq!(scores[0].online_evaluator_id, Some(matching));
    assert_eq!(scores[0].source, "rule");
    assert_eq!(
        scores[0].trace_id.as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
    fixture.drop().await;
}

#[tokio::test]
async fn an_http_code_scorer_scores_online_with_source_code() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/score"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"score": 0.6})))
        .expect(1)
        .mount(&server)
        .await;
    let trace = fixture
        .trace("c0ffee00c0ffee00c0ffee00c0ffee00", "refund approved", None)
        .await;
    fixture
        .online_evaluator(
            serde_json::json!({"type": "http", "url": format!("{}/score", server.uri())}),
            1.0,
            serde_json::json!({}),
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"traceRowId": trace}),
            None,
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let scores = sqlx::query_as::<_, ScoreRecord>("select * from scores order by id")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].source, "code");
    assert_eq!(scores[0].metric, "http");
    assert!((scores[0].value - 0.6).abs() < 1e-9);
    assert!(scores[0].is_passed);
    server.verify().await;
    fixture.drop().await;
}

#[tokio::test]
async fn a_half_sample_makes_the_same_decision_every_time() {
    let fixture = Fixture::new().await;
    let trace = fixture
        .trace("aaaa0000bbbb0000cccc0000dddd0000", "yes", None)
        .await;
    fixture
        .online_evaluator(
            serde_json::json!({"type": "contains", "value": "yes"}),
            0.5,
            serde_json::json!({}),
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"traceRowId": trace}),
            None,
        )
        .await;
    let job = fixture.claim().await;
    fixture.process(&job).await.unwrap();
    let first = scores_for(&fixture, "aaaa0000bbbb0000cccc0000dddd0000").await;
    fixture.process(&job).await.unwrap();
    let second = scores_for(&fixture, "aaaa0000bbbb0000cccc0000dddd0000").await;
    assert_eq!(
        first, second,
        "the hash decision does not change between runs"
    );
    assert!(first == 0 || first == 1);
    fixture.drop().await;
}

async fn scores_for(fixture: &Fixture, trace_id: &str) -> i64 {
    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let count = sqlx::query_scalar::<_, i64>("select count(*) from scores where trace_id = $1")
        .bind(trace_id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    count
}

#[tokio::test]
async fn calibration_stores_agreement_with_the_human_labels() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": "{\"reason\": \"in rubric\", \"score\": 4}"}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        })))
        .mount(&server)
        .await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    let judge_id = fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    let assertion = serde_json::json!({"type": "llm_rubric", "value": "is helpful"});
    for (human, input) in [(1.0, "first"), (0.0, "second")] {
        let id = Uuid::now_v7();
        let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
        sqlx::query(
            "insert into judge_calibration_items
               (id, org_id, judge_id, assertion, input, output, context, human_value)
             values ($1, $2, $3, $4, $5, 'an answer', '[]', $6)",
        )
        .bind(id)
        .bind(fixture.org)
        .bind(judge_id)
        .bind(&assertion)
        .bind(input)
        .bind(human)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    fixture
        .enqueue(
            "judge_calibrate",
            serde_json::json!({"judgeId": judge_id}),
            None,
        )
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let judge = sqlx::query_as::<_, Judge>("select * from judges where id = $1")
        .bind(judge_id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let items = sqlx::query_as::<_, CalibrationItem>(
        "select * from judge_calibration_items where judge_id = $1 order by input",
    )
    .bind(judge_id)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let agreement = judge.agreement.unwrap();
    assert_eq!(agreement["n"], 2);
    assert!((agreement["accuracy"].as_f64().unwrap() - 0.5).abs() < 1e-9);
    assert!(agreement["computedAt"].is_string());
    assert!(items.iter().all(|item| item.judge_value == Some(0.75)));
    fixture.drop().await;
}

#[tokio::test]
async fn calibration_agreement_splits_by_template() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": "{\"reason\": \"in rubric\", \"score\": 4}"}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        })))
        .mount(&server)
        .await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    let judge_id = fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    // Two English and two Indonesian examples installed from one template, plus one hand-made
    // item that must count in the overall numbers only.
    let template_assertion = serde_json::json!({
        "type": "template", "template": "register_id", "version": 1, "language": "id"
    });
    let hand_assertion = serde_json::json!({"type": "llm_rubric", "value": "is helpful"});
    type ItemTemplate = Option<(&'static str, &'static str, i32)>;
    let items: [(f64, &str, ItemTemplate); 5] = [
        (1.0, "en-first", Some(("register_id", "en", 0))),
        (0.0, "en-second", Some(("register_id", "en", 1))),
        (1.0, "id-first", Some(("register_id", "id", 2))),
        (0.0, "id-second", Some(("register_id", "id", 3))),
        (1.0, "hand", None),
    ];
    for (human, input, template) in items {
        let id = Uuid::now_v7();
        let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
        let assertion = if template.is_some() {
            &template_assertion
        } else {
            &hand_assertion
        };
        sqlx::query(
            "insert into judge_calibration_items
               (id, org_id, judge_id, assertion, input, output, context, human_value,
                template_key, template_version, language, ordinal)
             values ($1, $2, $3, $4, $5, 'an answer', '[]', $6, $7, $8, $9, $10)",
        )
        .bind(id)
        .bind(fixture.org)
        .bind(judge_id)
        .bind(assertion)
        .bind(input)
        .bind(human)
        .bind(template.map(|(key, _, _)| key))
        .bind(template.map(|_| 1))
        .bind(template.map(|(_, language, _)| language))
        .bind(template.map(|(_, _, ordinal)| ordinal))
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    fixture
        .enqueue(
            "judge_calibrate",
            serde_json::json!({"judgeId": judge_id}),
            None,
        )
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let judge = sqlx::query_as::<_, Judge>("select * from judges where id = $1")
        .bind(judge_id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let agreement = judge.agreement.unwrap();
    assert_eq!(agreement["n"], 5);
    let entry = &agreement["byTemplate"]["register_id@1"];
    assert_eq!(entry["n"], 4);
    assert_eq!(entry["byLanguage"]["en"]["n"], 2);
    assert_eq!(entry["byLanguage"]["id"]["n"], 2);
    fixture.drop().await;
}

#[tokio::test]
async fn one_bad_item_never_fails_the_calibrate_job() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": "{\"reason\": \"in rubric\", \"score\": 4}"}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        })))
        .mount(&server)
        .await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    let judge_id = fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    // One good hand-made item and one whose template reference does not resolve: the bad ref used
    // to fail the whole job as `broken`, scoring nothing at all.
    let assertions: [(f64, &str, serde_json::Value); 2] = [
        (
            1.0,
            "good",
            serde_json::json!({"type": "llm_rubric", "value": "is helpful"}),
        ),
        (
            0.0,
            "bad",
            serde_json::json!({"type": "template", "template": "nope"}),
        ),
    ];
    for (human, input, assertion) in assertions {
        let id = Uuid::now_v7();
        let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
        sqlx::query(
            "insert into judge_calibration_items
               (id, org_id, judge_id, assertion, input, output, context, human_value)
             values ($1, $2, $3, $4, $5, 'an answer', '[]', $6)",
        )
        .bind(id)
        .bind(fixture.org)
        .bind(judge_id)
        .bind(&assertion)
        .bind(input)
        .bind(human)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    fixture
        .enqueue(
            "judge_calibrate",
            serde_json::json!({"judgeId": judge_id}),
            None,
        )
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let judge = sqlx::query_as::<_, Judge>("select * from judges where id = $1")
        .bind(judge_id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let items = sqlx::query_as::<_, CalibrationItem>(
        "select * from judge_calibration_items where judge_id = $1 order by input",
    )
    .bind(judge_id)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let agreement = judge.agreement.unwrap();
    assert_eq!(agreement["n"], 1, "the failed item never enters agreement");
    let bad = items.iter().find(|item| item.input == "bad").unwrap();
    assert_eq!(bad.judge_value, None, "the bad item has no score");
    assert!(
        bad.judge_reason
            .as_deref()
            .is_some_and(|reason| !reason.is_empty()),
        "the bad item carries its own error"
    );
    let good = items.iter().find(|item| item.input == "good").unwrap();
    assert_eq!(good.judge_value, Some(0.75));
    fixture.drop().await;
}

#[tokio::test]
async fn an_unpriced_judge_records_an_unknown_score_cost() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": "unpriced-model",
            "choices": [{"message": {"content": "{\"reason\": \"in rubric\", \"score\": 4}"}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        })))
        .mount(&server)
        .await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    fixture
        .judge(
            &format!("{}/v1", server.uri()),
            "unpriced-model",
            "JUDGE_KEY",
        )
        .await;
    let trace = fixture
        .trace("aaaa5555bbbb6666cccc7777dddd8888", "a refund", None)
        .await;
    fixture
        .online_evaluator(
            serde_json::json!({"type": "llm_rubric", "value": "is helpful"}),
            1.0,
            serde_json::json!({}),
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"traceRowId": trace}),
            None,
        )
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let scores = sqlx::query_as::<_, ScoreRecord>("select * from scores order by id")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].source, "judge");
    assert_eq!(
        scores[0].cost_micro_usd, None,
        "a model with no price row costs an unknown amount, not nothing"
    );
    fixture.drop().await;
}

#[tokio::test]
async fn a_judged_online_score_records_what_the_judge_call_cost() {
    let fixture = Fixture::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": "{\"reason\": \"in rubric\", \"score\": 4}"}}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        })))
        .mount(&server)
        .await;
    fixture.put_secret("JUDGE_KEY", "sk-test").await;
    fixture
        .judge(&format!("{}/v1", server.uri()), "gpt-4o-mini", "JUDGE_KEY")
        .await;
    let trace = fixture
        .trace("aaaa1111bbbb2222cccc3333dddd4444", "a refund", None)
        .await;
    fixture
        .online_evaluator(
            serde_json::json!({"type": "llm_rubric", "value": "is helpful"}),
            1.0,
            serde_json::json!({}),
        )
        .await;
    fixture
        .enqueue(
            "online_eval",
            serde_json::json!({"traceRowId": trace}),
            None,
        )
        .await;
    let job = fixture.claim().await;

    fixture.process(&job).await.unwrap();

    let mut tx = fixture.db().tenant(fixture.org).await.unwrap();
    let scores = sqlx::query_as::<_, ScoreRecord>("select * from scores order by id")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].source, "judge");
    assert!(scores[0].judge_id.is_some());
    assert!(
        scores[0].cost_micro_usd.is_some_and(|cost| cost > 0),
        "the judge call's cost lands on the score"
    );
    fixture.drop().await;
}
