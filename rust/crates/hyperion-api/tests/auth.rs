#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]
//! Sign-up, sign-in, sign-out, the session cookie, CSRF and the login throttle.
mod common;

use axum::http::{Method, StatusCode, header};
use common::{Auth, TestApp};
use serde_json::json;

#[tokio::test]
async fn signup_login_me_and_logout() {
    let app = TestApp::new().await;

    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    assert_eq!(body["user"]["email"], "owner@example.com");
    assert_eq!(body["user"]["isInstanceAdmin"], true);
    assert_eq!(body["org"]["name"], "Acme");

    let me = app.get("/v1/me", Auth::Cookie(&cookie)).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json()["user"]["email"], "owner@example.com");
    assert_eq!(me.json()["orgs"][0]["role"], "owner");

    let logged_in = app
        .login("owner@example.com", "correct horse battery staple")
        .await;
    assert_eq!(logged_in.status, StatusCode::OK);
    assert_eq!(logged_in.json()["user"]["email"], "owner@example.com");
    let cookie = common::cookie_of(&logged_in);

    let logout = app
        .post("/v1/auth/logout", json!({}), Auth::Cookie(&cookie))
        .await;
    assert_eq!(logout.status, StatusCode::NO_CONTENT);
    let cleared = logout.header(header::SET_COOKIE).unwrap();
    assert!(cleared.contains("hyperion_session=") && cleared.contains("Max-Age=0"));

    let me = app.get("/v1/me", Auth::Cookie(&cookie)).await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
    assert_eq!(me.code(), "unauthenticated");
    assert_eq!(me.header(header::WWW_AUTHENTICATE), Some("Bearer"));

    app.shutdown().await;
}

#[tokio::test]
async fn a_wrong_password_is_401_and_says_nothing_about_the_account() {
    let app = TestApp::new().await;
    let _ = app.signup("owner@example.com", "Acme").await;

    let wrong = app
        .login("owner@example.com", "not the right password")
        .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong.code(), "unauthenticated");

    let unknown = app.login("nobody@example.com", "whatever password").await;
    assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
    assert_eq!(unknown.code(), "unauthenticated");

    app.shutdown().await;
}

#[tokio::test]
async fn ten_failures_block_the_email_for_fifteen_minutes() {
    let app = TestApp::new().await;
    let _ = app.signup("owner@example.com", "Acme").await;

    for attempt in 0..10 {
        let reply = app.login("owner@example.com", "wrong password").await;
        assert_eq!(
            reply.status,
            StatusCode::UNAUTHORIZED,
            "failure {attempt} was not a 401"
        );
    }
    let blocked = app
        .login("owner@example.com", "correct horse battery staple")
        .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(blocked.code(), "rate_limited");
    assert!(blocked.header(header::RETRY_AFTER).is_some());

    app.shutdown().await;
}

#[tokio::test]
async fn fifty_failures_from_one_client_block_it_whatever_the_email() {
    let app = TestApp::with_trust_proxy().await;
    let _ = app.signup("owner@example.com", "Acme").await;
    let client = [("X-Forwarded-For", "203.0.113.7")];

    for attempt in 0..50 {
        let reply = app
            .send_with(
                Method::POST,
                "/v1/auth/login",
                Some(json!({
                    "email": format!("guess-{attempt}@example.com"),
                    "password": "wrong password",
                })),
                Auth::None,
                &client,
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::UNAUTHORIZED,
            "failure {attempt} was not a 401"
        );
    }

    // A fresh email from the same client is still refused, so one client cannot fan out guesses.
    let blocked = app
        .send_with(
            Method::POST,
            "/v1/auth/login",
            Some(json!({"email": "guess-50@example.com", "password": "wrong password"})),
            Auth::None,
            &client,
        )
        .await;
    assert_eq!(blocked.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(blocked.code(), "rate_limited");
    assert!(blocked.header(header::RETRY_AFTER).is_some());

    // Another address is unaffected.
    let other = app
        .send_with(
            Method::POST,
            "/v1/auth/login",
            Some(json!({
                "email": "owner@example.com",
                "password": "correct horse battery staple",
            })),
            Auth::None,
            &[("X-Forwarded-For", "203.0.113.8")],
        )
        .await;
    assert_eq!(other.status, StatusCode::OK, "{}", other.body);

    app.shutdown().await;
}

#[tokio::test]
async fn a_session_mutation_needs_the_csrf_header() {
    let app = TestApp::new().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");

    let without = app
        .send_raw(
            Method::POST,
            "/v1/orgs",
            Some(json!({"name": "Second"}).to_string()),
            Auth::Cookie(&cookie),
            false,
        )
        .await;
    assert_eq!(without.status, StatusCode::FORBIDDEN);
    assert_eq!(without.code(), "permission_denied");

    let with = app
        .send_raw(
            Method::POST,
            "/v1/orgs",
            Some(json!({"name": "Second"}).to_string()),
            Auth::Cookie(&cookie),
            true,
        )
        .await;
    assert_eq!(with.status, StatusCode::CREATED, "{}", with.body);

    // A GET needs no header.
    let project = app
        .get(
            &format!("/v1/orgs/{org_id}/projects"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(project.status, StatusCode::OK);

    app.shutdown().await;
}

#[tokio::test]
async fn signup_is_closed_unless_open_signup_is_set() {
    let app = TestApp::with_open_signup(false).await;

    let first = app.signup("owner@example.com", "Acme").await;
    assert_eq!(first.1["user"]["email"], "owner@example.com");
    let second = app
        .post(
            "/v1/auth/signup",
            json!({
                "email": "other@example.com",
                "name": "Other",
                "password": "correct horse battery staple",
                "orgName": "Other",
            }),
            Auth::None,
        )
        .await;
    assert_eq!(second.status, StatusCode::FORBIDDEN);
    assert_eq!(second.code(), "permission_denied");

    app.shutdown().await;
}
