#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! Instance administration: the price table is readable and replaceable only by an instance admin.

mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp, id_of};
use serde_json::json;

#[tokio::test]
async fn only_an_instance_admin_may_read_or_replace_the_price_table() {
    let app = TestApp::new().await;
    let (admin_cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    assert_eq!(signup["user"]["isInstanceAdmin"], true);

    let path = "/v1/admin/model-prices";
    let listed = app.get(path, Auth::Cookie(&admin_cookie)).await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 10);
    assert!(listed.json()["nextCursor"].is_null());

    // A second person is a member, not an instance admin.
    let (member_cookie, _) = app.signup("other@example.com", "Other").await;
    let refused = app.get(path, Auth::Cookie(&member_cookie)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    assert_eq!(refused.code(), "permission_denied");

    // An API key is never an instance admin, even with the admin scope.
    let project_id = app.create_project(&admin_cookie, &org_id, "Support").await;
    let key = app
        .create_api_key(&admin_cookie, &project_id, &["admin"])
        .await;
    let refused = app.get(path, Auth::Bearer(&key)).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);

    let negative = app
        .put(
            path,
            json!({"prices": [{
                "provider": "openai",
                "modelPrefix": "gpt-5-mini",
                "inputMicroUsdPerMtok": -1,
                "outputMicroUsdPerMtok": 0
            }]}),
            Auth::Cookie(&admin_cookie),
        )
        .await;
    assert_eq!(
        negative.status,
        StatusCode::BAD_REQUEST,
        "{}",
        negative.body
    );
    assert_eq!(negative.code(), "invalid_request");
    assert_eq!(negative.json()["error"]["errors"][0]["field"], "/prices/0");

    // A repeated provider and prefix is refused at the field, not left to the unique index.
    let repeated = app
        .put(
            path,
            json!({"prices": [
                {"provider": "openai", "modelPrefix": "gpt-5", "inputMicroUsdPerMtok": 1, "outputMicroUsdPerMtok": 1},
                {"provider": "openai", "modelPrefix": " gpt-5 ", "inputMicroUsdPerMtok": 2, "outputMicroUsdPerMtok": 2}
            ]}),
            Auth::Cookie(&admin_cookie),
        )
        .await;
    assert_eq!(
        repeated.status,
        StatusCode::BAD_REQUEST,
        "{}",
        repeated.body
    );
    assert_eq!(
        repeated.json()["error"]["errors"][0]["field"],
        "/prices/1/modelPrefix"
    );

    let replaced = app
        .put(
            path,
            json!({"prices": [
                {
                    "provider": "openai",
                    "modelPrefix": "gpt-5-mini",
                    "inputMicroUsdPerMtok": 250_000,
                    "outputMicroUsdPerMtok": 2_000_000
                },
                {
                    "provider": "anthropic",
                    "modelPrefix": "claude-sonnet-4",
                    "inputMicroUsdPerMtok": 3_000_000,
                    "outputMicroUsdPerMtok": 15_000_000
                }
            ]}),
            Auth::Cookie(&admin_cookie),
        )
        .await;
    assert_eq!(replaced.status, StatusCode::OK, "{}", replaced.body);
    let rows = replaced.json()["data"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .any(|row| row["modelPrefix"] == "gpt-5-mini" && row["provider"] == "openai"),
        "{rows:?}"
    );

    // The table now holds those two rows, and the change is in the org's audit log.
    let listed = app.get(path, Auth::Cookie(&admin_cookie)).await;
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 2);
    let events = app
        .get(
            &format!("/v1/orgs/{org_id}/audit-events"),
            Auth::Cookie(&admin_cookie),
        )
        .await;
    let events_body = events.json();
    let actions: Vec<&str> = events_body["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["action"].as_str())
        .collect();
    assert!(actions.contains(&"model_prices.replaced"), "{actions:?}");

    app.shutdown().await;
}
