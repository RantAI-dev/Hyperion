//! The end-user API: aggregates over a window, prefix search, sort and cursor paging, and the
//! pinned-target filter an embed token carries.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]

mod common;

use axum::http::StatusCode;
use chrono::{TimeDelta, Utc};
use common::{Auth, TestApp, id_of};
use hyperion_api::auth::embed::EmbedClaims;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::Value;
use uuid::Uuid;

struct Row<'a> {
    trace_id: &'a str,
    user: Option<&'a str>,
    session: Option<&'a str>,
    days_ago: i64,
    status: &'a str,
    cost: Option<i64>,
    target_key: Option<&'a str>,
}

async fn insert(app: &TestApp, org_id: &str, project_id: &str, row: &Row<'_>) -> Uuid {
    let id = Uuid::now_v7();
    let mut tx = app.tenant(org_id).await;
    sqlx::query(
        "insert into traces
           (id, org_id, project_id, trace_id, session_id, external_user_id, name, target_key,
            status, input, output, tokens_input, tokens_output, cost_micro_usd, started_at)
         values ($1, $2, $3, $4, $5, $6, 'trace', $7, $8, 'question', 'answer',
                 10, 20, $9, now() - make_interval(days => $10::int))",
    )
    .bind(id)
    .bind(Uuid::parse_str(org_id).unwrap())
    .bind(Uuid::parse_str(project_id).unwrap())
    .bind(row.trace_id)
    .bind(row.session)
    .bind(row.user)
    .bind(row.target_key)
    .bind(row.status)
    .bind(row.cost)
    .bind(row.days_ago)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id
}

async fn setup() -> (TestApp, String, String, String) {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    insert(
        &app,
        &org_id,
        &project_id,
        &Row {
            trace_id: "a1",
            user: Some("user-a"),
            session: Some("s-a"),
            days_ago: 1,
            status: "error",
            cost: Some(100),
            target_key: None,
        },
    )
    .await;
    insert(
        &app,
        &org_id,
        &project_id,
        &Row {
            trace_id: "a2",
            user: Some("user-a"),
            session: Some("s-a"),
            days_ago: 0,
            status: "ok",
            cost: None,
            target_key: None,
        },
    )
    .await;
    insert(
        &app,
        &org_id,
        &project_id,
        &Row {
            trace_id: "b1",
            user: Some("user-b"),
            session: Some("s-b"),
            days_ago: 2,
            status: "ok",
            cost: Some(50),
            target_key: None,
        },
    )
    .await;
    insert(
        &app,
        &org_id,
        &project_id,
        &Row {
            trace_id: "anon",
            user: None,
            session: Some("s-anon"),
            days_ago: 0,
            status: "ok",
            cost: Some(999),
            target_key: None,
        },
    )
    .await;

    let mut tx = app.tenant(&org_id).await;
    for (value, comment) in [(1, "good"), (-1, "bad")] {
        sqlx::query(
            "insert into feedback (id, org_id, project_id, trace_id, value, comment)
             values ($1, $2, $3, 'a1', $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(Uuid::parse_str(&org_id).unwrap())
        .bind(Uuid::parse_str(&project_id).unwrap())
        .bind(value)
        .bind(comment)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "insert into scores
           (id, org_id, project_id, trace_id, metric, value, is_passed, source)
         values ($1, $2, $3, 'a1', 'contains', 1.0, true, 'rule')",
    )
    .bind(Uuid::now_v7())
    .bind(Uuid::parse_str(&org_id).unwrap())
    .bind(Uuid::parse_str(&project_id).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (app, cookie, org_id, project_id)
}

fn user<'a>(body: &'a Value, id: &str) -> &'a Value {
    body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["externalUserId"] == id)
        .unwrap_or_else(|| panic!("no user {id} in {body}"))
}

#[tokio::test]
async fn the_users_list_aggregates_a_window_and_a_user_detail_adds_sessions() {
    let (app, cookie, org_id, project_id) = setup().await;
    let path = format!("/v1/projects/{project_id}/users");
    let listed = app.get(&path, Auth::Cookie(&cookie)).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let body = listed.json();
    let data = body["data"].as_array().unwrap();
    assert_eq!(
        data.len(),
        2,
        "a trace without an external user is not a user"
    );

    let a = user(&body, "user-a");
    assert_eq!(a["traceCount"], 2);
    assert_eq!(a["sessionCount"], 1);
    assert_eq!(a["errorCount"], 1);
    assert_eq!(a["costMicroUsd"], 100);
    assert_eq!(
        a["isCostPartial"], true,
        "an unpriced trace makes the total a lower bound"
    );
    assert_eq!(a["tokensInput"], 20);
    assert_eq!(a["tokensOutput"], 40);
    assert_eq!(a["feedback"]["positive"], 1);
    assert_eq!(a["feedback"]["negative"], 1);
    assert_eq!(a["scores"]["count"], 1);
    assert_eq!(a["scores"]["passed"], 1);
    assert!(a["firstSeenAt"].is_string());
    assert!(a["lastSeenAt"].is_string());

    let detail = app
        .get(
            &format!("/v1/projects/{project_id}/users/user-a"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let detail = detail.json();
    assert_eq!(detail["traceCount"], 2);
    let sessions = detail["recentSessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["sessionId"], "s-a");
    assert_eq!(sessions[0]["traceCount"], 2);
    assert!(sessions[0]["scoreSummary"].is_null());

    let unknown = app
        .get(
            &format!("/v1/projects/{project_id}/users/nobody"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    assert_eq!(unknown.code(), "not_found");
    let _ = org_id;
    app.shutdown().await;
}

#[tokio::test]
async fn the_users_window_defaults_to_thirty_days_and_caps_at_ninety() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    insert(
        &app,
        &org_id,
        &project_id,
        &Row {
            trace_id: "ancient",
            user: Some("old-user"),
            session: Some("s-old"),
            days_ago: 40,
            status: "ok",
            cost: Some(1),
            target_key: None,
        },
    )
    .await;
    let path = format!("/v1/projects/{project_id}/users");

    let default_window = app.get(&path, Auth::Cookie(&cookie)).await;
    assert_eq!(
        default_window.status,
        StatusCode::OK,
        "{}",
        default_window.body
    );
    assert_eq!(
        default_window.json()["data"].as_array().unwrap().len(),
        0,
        "forty days ago is outside the default thirty"
    );

    let wide = (Utc::now() - TimeDelta::try_days(41).unwrap())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let included = app
        .get(&format!("{path}?from={wide}"), Auth::Cookie(&cookie))
        .await;
    assert_eq!(included.status, StatusCode::OK, "{}", included.body);
    assert_eq!(included.json()["data"].as_array().unwrap().len(), 1);

    let too_wide = (Utc::now() - TimeDelta::try_days(91).unwrap())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let refused = app
        .get(&format!("{path}?from={too_wide}"), Auth::Cookie(&cookie))
        .await;
    refused.assert_invalid_fields(&["from"]);

    let after = (Utc::now() + TimeDelta::try_days(1).unwrap())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let backwards = app
        .get(
            &format!("{path}?from={after}&to=2026-01-01T00:00:00.000Z"),
            Auth::Cookie(&cookie),
        )
        .await;
    backwards.assert_invalid_fields(&["from"]);

    let known = app
        .get(
            &format!("/v1/projects/{project_id}/users/old-user"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(known.status, StatusCode::OK, "{}", known.body);
    let known = known.json();
    assert_eq!(known["traceCount"], 0);
    assert!(known["firstSeenAt"].is_null());
    assert!(known["lastSeenAt"].is_null());
    assert!(known["costMicroUsd"].is_null());
    app.shutdown().await;
}

#[tokio::test]
async fn users_search_by_prefix_sort_and_page_with_a_stable_cursor() {
    let (app, cookie, _org_id, project_id) = setup().await;
    let path = format!("/v1/projects/{project_id}/users");

    let prefixed = app
        .get(&format!("{path}?q=user-a"), Auth::Cookie(&cookie))
        .await;
    assert_eq!(prefixed.status, StatusCode::OK, "{}", prefixed.body);
    let prefixed = prefixed.json();
    assert_eq!(prefixed["data"].as_array().unwrap().len(), 1);
    assert_eq!(prefixed["data"][0]["externalUserId"], "user-a");

    let first = app
        .get(&format!("{path}?sort=cost&limit=1"), Auth::Cookie(&cookie))
        .await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    let first = first.json();
    assert_eq!(first["data"][0]["externalUserId"], "user-a");
    let cursor = first["nextCursor"].as_str().unwrap().to_owned();

    let second = app
        .get(
            &format!("{path}?sort=cost&limit=1&cursor={cursor}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    let second = second.json();
    assert_eq!(second["data"][0]["externalUserId"], "user-b");
    assert!(second["nextCursor"].is_null());

    let wrong_sort = app
        .get(
            &format!("{path}?sort=traces&limit=1&cursor={cursor}"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(wrong_sort.status, StatusCode::BAD_REQUEST);
    wrong_sort.assert_invalid_fields(&["cursor"]);

    let other_prefix = app
        .get(
            &format!("{path}?sort=cost&limit=1&q=user-a&cursor={cursor}"),
            Auth::Cookie(&cookie),
        )
        .await;
    other_prefix.assert_invalid_fields(&["cursor"]);
    let other_window = app
        .get(
            &format!(
                "{path}?sort=cost&limit=1&from={}&cursor={cursor}",
                (Utc::now() - TimeDelta::try_days(10).unwrap())
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            ),
            Auth::Cookie(&cookie),
        )
        .await;
    other_window.assert_invalid_fields(&["cursor"]);

    let forged = hex::encode(
        serde_json::to_vec(&serde_json::json!([
            "last_seen",
            "not-a-number",
            "user-a",
            "deadbeef"
        ]))
        .unwrap(),
    );
    let forged = app
        .get(
            &format!("{path}?limit=1&cursor={forged}"),
            Auth::Cookie(&cookie),
        )
        .await;
    forged.assert_invalid_fields(&["cursor"]);

    let bad_sort = app
        .get(&format!("{path}?sort=vibes"), Auth::Cookie(&cookie))
        .await;
    bad_sort.assert_invalid_fields(&["sort"]);
    app.shutdown().await;
}

#[tokio::test]
async fn a_user_id_with_a_slash_unicode_and_512_characters_round_trips() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let mut id = String::from("a/b ünïcode ");
    id.push_str(&"x".repeat(512 - id.chars().count()));
    assert_eq!(id.chars().count(), 512);
    insert(
        &app,
        &org_id,
        &project_id,
        &Row {
            trace_id: "long-user",
            user: Some(&id),
            session: Some("s-long"),
            days_ago: 1,
            status: "ok",
            cost: Some(10),
            target_key: None,
        },
    )
    .await;

    fn encode_path(value: &str) -> String {
        value
            .bytes()
            .map(|byte| {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                    (byte as char).to_string()
                } else {
                    format!("%{byte:02X}")
                }
            })
            .collect()
    }
    let reply = app
        .get(
            &format!("/v1/projects/{project_id}/users/{}", encode_path(&id)),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    assert_eq!(reply.json()["externalUserId"], id);
    app.shutdown().await;
}

fn sign(key_id: Uuid, secret: &str, claims: &EmbedClaims) -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(key_id.to_string());
    let key = EncodingKey::from_secret(secret.as_bytes()).unwrap();
    jsonwebtoken::encode(&header, claims, &key).unwrap()
}

#[tokio::test]
async fn an_embed_token_pinned_to_a_target_sees_only_that_targets_users() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_a = app.create_target(&cookie, &project_id, "agent-a").await;
    app.create_target(&cookie, &project_id, "agent-b").await;
    insert(
        &app,
        &org_id,
        &project_id,
        &Row {
            trace_id: "ta",
            user: Some("user-a"),
            session: Some("s-a"),
            days_ago: 1,
            status: "ok",
            cost: Some(10),
            target_key: Some("agent-a"),
        },
    )
    .await;
    insert(
        &app,
        &org_id,
        &project_id,
        &Row {
            trace_id: "tb",
            user: Some("user-b"),
            session: Some("s-b"),
            days_ago: 1,
            status: "ok",
            cost: Some(20),
            target_key: Some("agent-b"),
        },
    )
    .await;

    let created = app
        .post(
            &format!("/v1/orgs/{org_id}/embed-keys"),
            serde_json::json!({"name": "host"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let key_id = Uuid::parse_str(&id_of(&created.json(), "/embedKey/id")).unwrap();
    let secret = created.json()["secret"].as_str().unwrap().to_owned();
    let now = Utc::now().timestamp();
    let token = sign(
        key_id,
        &secret,
        &EmbedClaims {
            iss: key_id.to_string(),
            org: Uuid::parse_str(&org_id).unwrap(),
            project: Uuid::parse_str(&project_id).unwrap(),
            target: Some(Uuid::parse_str(&target_a).unwrap()),
            views: vec!["trace".to_owned()],
            permissions: vec!["read".to_owned()],
            sub: None,
            iat: now,
            exp: now + 600,
        },
    );

    let listed = app
        .get(
            &format!("/v1/projects/{project_id}/users"),
            Auth::Bearer(&token),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let body = listed.json();
    assert_eq!(body["data"].as_array().unwrap().len(), 1);
    assert_eq!(body["data"][0]["externalUserId"], "user-a");

    let hidden = app
        .get(
            &format!("/v1/projects/{project_id}/users/user-b"),
            Auth::Bearer(&token),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    app.shutdown().await;
}

#[tokio::test]
async fn the_trace_list_filters_by_one_users_id() {
    // The user page links to "this user's traces"; the list must hold exactly theirs.
    let (app, cookie, _org_id, project_id) = setup().await;
    let listed = app
        .get(
            &format!("/v1/projects/{project_id}/traces?externalUserId=user-a"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let body = listed.json();
    let mut ids: Vec<&str> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["traceId"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["a1", "a2"]);

    let nobody = app
        .get(
            &format!("/v1/projects/{project_id}/traces?externalUserId=user-z"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(nobody.json()["data"].as_array().unwrap().len(), 0);
    app.shutdown().await;
}
