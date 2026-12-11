#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! OpenID Connect sign-in: the wiremock identity provider, the callback, account resolution and
//! the require-SSO rule. Every failure ends at `/login?ssoError=<registry code>`.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::{Method, StatusCode, header};
use common::{Auth, Reply, TestApp, cookie_of};
use hyperion_api::auth::password;
use hyperion_db::repo::{memberships, users};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use serde_json::{Value, json};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const KEY_DER: &[u8] = include_bytes!("fixtures/sso_test_key.der");
const JWKS: &str = include_str!("fixtures/sso_jwks.json");
const CLIENT_ID: &str = "hyperion-test";
const CLIENT_SECRET: &str = "top-secret-value";

/// A wiremock identity provider: discovery, a JWKS that may rotate, and a token endpoint that
/// answers with whatever ID token the test signed.
struct Idp {
    server: MockServer,
    token: Arc<Mutex<Option<String>>>,
    jwks_hits: Arc<AtomicUsize>,
    token_body: Arc<Mutex<Option<String>>>,
}

impl Idp {
    async fn start() -> Self {
        Self::with_jwks(vec![jwks("test-key")]).await
    }

    async fn with_jwks(jwks_bodies: Vec<Value>) -> Self {
        let server = MockServer::start().await;
        let issuer = server.uri();
        let discovery = json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/authorize"),
            "token_endpoint": format!("{issuer}/token"),
            "jwks_uri": format!("{issuer}/jwks"),
            "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"],
        });
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(discovery))
            .mount(&server)
            .await;

        let hits = Arc::new(AtomicUsize::new(0));
        let bodies = jwks_bodies;
        let counter = hits.clone();
        Mock::given(method("GET"))
            .and(path("/jwks"))
            .respond_with(move |_: &Request| {
                let index = counter.fetch_add(1, Ordering::SeqCst);
                let body = bodies
                    .get(index)
                    .or_else(|| bodies.last())
                    .cloned()
                    .unwrap_or(Value::Null);
                ResponseTemplate::new(200).set_body_json(body)
            })
            .mount(&server)
            .await;

        let token = Arc::new(Mutex::new(None));
        let seen = Arc::new(Mutex::new(None));
        let responder = token.clone();
        let recorder = seen.clone();
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(move |request: &Request| {
                if let Ok(mut last) = recorder.lock() {
                    *last = Some(String::from_utf8_lossy(&request.body).into_owned());
                }
                let id_token = responder.lock().ok().and_then(|guard| guard.clone());
                match id_token {
                    Some(id_token) => ResponseTemplate::new(200)
                        .set_body_json(json!({"id_token": id_token, "token_type": "Bearer"})),
                    None => {
                        ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"}))
                    }
                }
            })
            .mount(&server)
            .await;

        Self {
            server,
            token,
            jwks_hits: hits,
            token_body: seen,
        }
    }

    fn issuer(&self) -> String {
        self.server.uri()
    }

    fn sign(&self, nonce: &str, email: &str, subject: &str) -> String {
        self.sign_with(nonce, email, subject, "test-key")
    }

    fn sign_with(&self, nonce: &str, email: &str, subject: &str, kid: &str) -> String {
        let claims = json!({
            "iss": self.issuer(),
            "aud": CLIENT_ID,
            "sub": subject,
            "iat": chrono::Utc::now().timestamp(),
            "exp": chrono::Utc::now().timestamp() + 300,
            "nonce": nonce,
            "email": email,
            "email_verified": true,
            "name": "SSO Person",
        });
        sign_claims(claims, kid)
    }

    fn set_token(&self, token: String) {
        *self.token.lock().unwrap() = Some(token);
    }

    fn jwks_hits(&self) -> usize {
        self.jwks_hits.load(Ordering::SeqCst)
    }

    fn last_token_body(&self) -> String {
        self.token_body.lock().unwrap().clone().unwrap_or_default()
    }
}

fn jwks(kid: &str) -> Value {
    let fixture: Value = serde_json::from_str(JWKS).unwrap();
    let mut key = fixture["keys"][0].clone();
    key["kid"] = Value::String(kid.to_owned());
    json!({"keys": [key]})
}

fn sign_claims(claims: Value, kid: &str) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.to_owned());
    let key = EncodingKey::from_rsa_der(KEY_DER);
    jsonwebtoken::encode(&header, &claims, &key).unwrap()
}

/// An unsigned JWT with `alg: none`, which this server must refuse.
fn unsigned(claims: &Value) -> String {
    let header = json!({"alg": "none", "typ": "JWT"});
    let encode = |value: &Value| {
        base64::Engine::encode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            value.to_string().as_bytes(),
        )
    };
    format!("{}.{}.", encode(&header), encode(claims))
}

struct Flow {
    state: String,
    nonce: String,
    /// The `Cookie` header the browser that started the flow sends back to the callback.
    browser: String,
}

fn started(reply: &Reply) -> Flow {
    assert_eq!(
        reply.status,
        StatusCode::FOUND,
        "start failed: {}",
        reply.body
    );
    let location = reply.header(header::LOCATION).unwrap().to_owned();
    let browser = reply
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("hyperion_sso_state="))
        .and_then(|value| value.split(';').next())
        .unwrap()
        .to_owned();
    Flow {
        state: query_param(&location, "state"),
        nonce: query_param(&location, "nonce"),
        browser,
    }
}

fn query_param(location: &str, name: &str) -> String {
    let query = location
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    for pair in query.split('&') {
        if let Some((key, value)) = pair.split_once('=')
            && key == name
        {
            return value.to_owned();
        }
    }
    panic!("no {name} in {location}");
}

/// Connects an org to the mock provider.
async fn connect(app: &TestApp, cookie: &str, org_id: &str, idp: &Idp, extra: Value) -> Reply {
    let mut body = json!({
        "issuer": idp.issuer(),
        "clientId": CLIENT_ID,
        "clientSecret": CLIENT_SECRET,
        "defaultRole": "member",
        "isRequired": false,
        "isEnabled": true,
    });
    if let (Some(base), Some(overrides)) = (body.as_object_mut(), extra.as_object()) {
        for (key, value) in overrides {
            base.insert(key.clone(), value.clone());
        }
    }
    app.put(
        &format!("/v1/orgs/{org_id}/sso"),
        body,
        Auth::Cookie(cookie),
    )
    .await
}

async fn begin(app: &TestApp, slug: &str, return_to: Option<&str>) -> Flow {
    let path = match return_to {
        Some(return_to) => format!(
            "/v1/auth/sso/{slug}/start?returnTo={}",
            hyperion_api::auth::oidc::percent_encode(return_to)
        ),
        None => format!("/v1/auth/sso/{slug}/start"),
    };
    let reply = app.get(&path, Auth::None).await;
    started(&reply)
}

/// The provider's redirect back, from the browser that started `flow`.
async fn callback(app: &TestApp, code: &str, flow: &Flow) -> Reply {
    callback_from(app, code, &flow.state, Some(&flow.browser)).await
}

async fn callback_from(app: &TestApp, code: &str, state: &str, cookie: Option<&str>) -> Reply {
    let path = format!("/v1/auth/sso/callback?code={code}&state={state}");
    let extra: Vec<(&str, &str)> = cookie
        .map(|cookie| ("cookie", cookie))
        .into_iter()
        .collect();
    app.send_with(Method::GET, &path, None, Auth::None, &extra)
        .await
}

/// One complete sign-in: start, sign an ID token with the flow's nonce, call the callback.
async fn sign_in(
    app: &TestApp,
    idp: &Idp,
    slug: &str,
    email: &str,
    subject: &str,
    return_to: Option<&str>,
) -> Reply {
    let flow = begin(app, slug, return_to).await;
    idp.set_token(idp.sign(&flow.nonce, email, subject));
    callback(app, "auth-code", &flow).await
}

fn assert_redirected_to_login(reply: &Reply, code: &str) {
    assert_eq!(reply.status, StatusCode::FOUND, "body: {}", reply.body);
    assert_eq!(
        reply.header(header::LOCATION),
        Some(format!("/login?ssoError={code}").as_str())
    );
    assert!(!sets_session(reply), "a failed sign-in sets no session");
}

fn sets_session(reply: &Reply) -> bool {
    reply
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .any(|value| value.starts_with("hyperion_session="))
}

async fn row_counts(app: &TestApp, org_id: &str) -> (i64, i64) {
    let mut tx = app.tenant(org_id).await;
    let users = sqlx::query_scalar::<_, i64>("select count(*) from users")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let identities = sqlx::query_scalar::<_, i64>("select count(*) from sso_identities")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    (users, identities)
}

async fn add_member_with_password(app: &TestApp, org_id: &str, email: &str) {
    let org_id = Uuid::parse_str(org_id).unwrap();
    let hash = password::hash("correct horse battery staple").unwrap();
    let mut tx = app.db.db.system().await.unwrap();
    let user = users::create(&mut tx, email, "Member", &hash)
        .await
        .unwrap();
    memberships::add(&mut tx, org_id, user.id, "member")
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn sso_creates_the_user_membership_and_session() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();

    let saved = connect(&app, &cookie, &org_id, &idp, json!({})).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.body);
    assert_eq!(saved.json()["issuer"], idp.issuer());
    assert_eq!(saved.json()["clientId"], CLIENT_ID);
    assert_eq!(
        saved.json()["redirectUri"],
        "http://localhost:8080/v1/auth/sso/callback"
    );
    assert_eq!(
        saved.json()["signInUrl"],
        format!("http://localhost:8080/v1/auth/sso/{slug}/start")
    );

    let reply = sign_in(
        &app,
        &idp,
        &slug,
        "newcomer@example.com",
        "idp-subject-1",
        Some("/p/abc"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FOUND, "{}", reply.body);
    assert_eq!(reply.header(header::LOCATION), Some("/p/abc"));
    let session = cookie_of(&reply);

    let me = app.get("/v1/me", Auth::Cookie(&session)).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json()["user"]["email"], "newcomer@example.com");
    assert_eq!(me.json()["user"]["name"], "SSO Person");
    assert_eq!(me.json()["orgs"][0]["org"]["id"], org_id);
    assert_eq!(me.json()["orgs"][0]["role"], "member");

    // The account has no password: only the identity provider may sign it in.
    let password_login = app
        .login("newcomer@example.com", "correct horse battery staple")
        .await;
    assert_eq!(password_login.status, StatusCode::UNAUTHORIZED);
    assert_eq!(row_counts(&app, &org_id).await, (2, 1));

    let token_body = idp.last_token_body();
    assert!(token_body.contains("grant_type=authorization_code"));
    assert!(token_body.contains("code_verifier="), "{token_body}");
    assert!(
        token_body
            .contains("redirect_uri=http%3A%2F%2Flocalhost%3A8080%2Fv1%2Fauth%2Fsso%2Fcallback")
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_second_sign_in_reuses_the_identity_and_the_cached_jwks() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    let first = sign_in(&app, &idp, &slug, "newcomer@example.com", "subject-1", None).await;
    assert_eq!(first.status, StatusCode::FOUND);
    assert_eq!(first.header(header::LOCATION), Some("/"));
    let hits_after_first = idp.jwks_hits();
    let (users_after, identities_after) = row_counts(&app, &org_id).await;
    assert_eq!((users_after, identities_after), (2, 1));

    let second = sign_in(&app, &idp, &slug, "newcomer@example.com", "subject-1", None).await;
    assert_eq!(second.status, StatusCode::FOUND);
    assert_eq!(second.header(header::LOCATION), Some("/"));
    assert_eq!(
        row_counts(&app, &org_id).await,
        (users_after, identities_after),
        "the second sign-in linked nothing new"
    );
    assert_eq!(
        idp.jwks_hits(),
        hits_after_first,
        "the JWKS is cached between sign-ins"
    );
    let session = cookie_of(&second);
    assert_eq!(
        app.get("/v1/me", Auth::Cookie(&session)).await.status,
        StatusCode::OK
    );

    app.shutdown().await;
}

#[tokio::test]
async fn an_existing_member_is_linked_by_email() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let owner_id = common::id_of(&body, "/user/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    let reply = sign_in(
        &app,
        &idp,
        &slug,
        "owner@example.com",
        "owner-subject",
        None,
    )
    .await;
    assert_eq!(reply.status, StatusCode::FOUND, "{}", reply.body);
    let session = cookie_of(&reply);
    let me = app.get("/v1/me", Auth::Cookie(&session)).await;
    assert_eq!(me.json()["user"]["id"], owner_id, "the member is reused");
    assert_eq!(row_counts(&app, &org_id).await, (1, 1));
    app.shutdown().await;
}

#[tokio::test]
async fn an_email_outside_the_org_is_refused_and_never_linked() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;
    // Someone who is a member of another org, not this one.
    let _outsider = app.signup("outsider@example.com", "Other").await;

    let reply = sign_in(
        &app,
        &idp,
        &slug,
        "outsider@example.com",
        "outsider-subject",
        None,
    )
    .await;
    assert_redirected_to_login(&reply, "sso_account_conflict");
    assert_eq!(
        row_counts(&app, &org_id).await,
        (2, 0),
        "no identity is linked across orgs"
    );
    app.shutdown().await;
}

#[tokio::test]
async fn an_id_token_with_a_wrong_nonce_is_refused() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    let flow = begin(&app, &slug, None).await;
    idp.set_token(idp.sign("some-other-nonce", "newcomer@example.com", "subject-1"));
    let reply = callback(&app, "code", &flow).await;
    assert_redirected_to_login(&reply, "sso_failed");
    app.shutdown().await;
}

#[tokio::test]
async fn an_id_token_with_another_audience_or_issuer_is_refused() {
    for (field, value) in [
        ("aud", Value::String("some-other-client".into())),
        ("iss", Value::String("https://other-idp.example.com".into())),
        ("email_verified", Value::Bool(false)),
        ("exp", Value::from(chrono::Utc::now().timestamp() - 120)),
    ] {
        let app = TestApp::with_sso().await;
        let idp = Idp::start().await;
        let (cookie, body) = app.signup("owner@example.com", "Acme").await;
        let org_id = common::id_of(&body, "/org/id");
        let slug = body["org"]["slug"].as_str().unwrap().to_owned();
        connect(&app, &cookie, &org_id, &idp, json!({})).await;

        let flow = begin(&app, &slug, None).await;
        let mut claims = json!({
            "iss": idp.issuer(),
            "aud": CLIENT_ID,
            "sub": "subject-1",
            "iat": chrono::Utc::now().timestamp(),
            "exp": chrono::Utc::now().timestamp() + 300,
            "nonce": flow.nonce,
            "email": "newcomer@example.com",
            "email_verified": true,
        });
        claims[field] = value;
        idp.set_token(sign_claims(claims, "test-key"));
        let reply = callback(&app, "code", &flow).await;
        assert_redirected_to_login(&reply, "sso_failed");
        assert_eq!(row_counts(&app, &org_id).await.1, 0, "{field} was accepted");
        app.shutdown().await;
    }
}

#[tokio::test]
async fn an_unsigned_token_is_refused() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    for algorithm in ["none", "HS256"] {
        let flow = begin(&app, &slug, None).await;
        let claims = json!({
            "iss": idp.issuer(),
            "aud": CLIENT_ID,
            "sub": "subject-1",
            "iat": chrono::Utc::now().timestamp(),
            "exp": chrono::Utc::now().timestamp() + 300,
            "nonce": flow.nonce,
            "email": "newcomer@example.com",
            "email_verified": true,
        });
        let token = if algorithm == "none" {
            unsigned(&claims)
        } else {
            let key = EncodingKey::from_secret(b"a shared secret the provider might use").unwrap();
            jsonwebtoken::encode(&Header::new(Algorithm::HS256), &claims, &key).unwrap()
        };
        idp.set_token(token);
        let reply = callback(&app, "code", &flow).await;
        assert_redirected_to_login(&reply, "sso_failed");
        assert_eq!(
            row_counts(&app, &org_id).await.1,
            0,
            "{algorithm} was accepted"
        );
    }
    app.shutdown().await;
}

#[tokio::test]
async fn an_unknown_kid_is_refetched_once() {
    let rotated = jwks("rotated-key");
    let app = TestApp::with_sso().await;
    let idp = Idp::with_jwks(vec![rotated, jwks("test-key")]).await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    let reply = sign_in(&app, &idp, &slug, "newcomer@example.com", "subject-1", None).await;
    assert_eq!(reply.status, StatusCode::FOUND, "{}", reply.body);
    assert_eq!(idp.jwks_hits(), 2, "one refetch after an unknown kid");
    app.shutdown().await;
}

#[tokio::test]
async fn a_replayed_state_is_refused() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    let flow = begin(&app, &slug, None).await;
    idp.set_token(idp.sign(&flow.nonce, "newcomer@example.com", "subject-1"));
    let first = callback(&app, "code", &flow).await;
    assert_eq!(first.status, StatusCode::FOUND);
    assert!(first.header(header::SET_COOKIE).is_some());

    let replay = callback(&app, "code", &flow).await;
    assert_redirected_to_login(&replay, "sso_failed");
    assert_eq!(row_counts(&app, &org_id).await, (2, 1));
    app.shutdown().await;
}

#[tokio::test]
async fn an_expired_attempt_is_refused() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    let flow = begin(&app, &slug, None).await;
    let mut tx = app.tenant(&org_id).await;
    sqlx::query("update sso_login_attempts set expires_at = now() - interval '1 minute'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    idp.set_token(idp.sign(&flow.nonce, "newcomer@example.com", "subject-1"));
    let reply = callback(&app, "code", &flow).await;
    assert_redirected_to_login(&reply, "sso_failed");
    app.shutdown().await;
}

#[tokio::test]
async fn an_identity_provider_error_callback_is_refused() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    let flow = begin(&app, &slug, None).await;
    let reply = app
        .send_with(
            Method::GET,
            &format!(
                "/v1/auth/sso/callback?error=access_denied&error_description=user%20said%20no&state={}",
                flow.state
            ),
            None,
            Auth::None,
            &[("cookie", flow.browser.as_str())],
        )
        .await;
    assert_redirected_to_login(&reply, "sso_failed");
    app.shutdown().await;
}

#[tokio::test]
async fn a_return_to_another_origin_is_replaced_by_the_home_page() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    let reply = sign_in(
        &app,
        &idp,
        &slug,
        "newcomer@example.com",
        "subject-1",
        Some("https://evil.example/steal"),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FOUND);
    assert_eq!(reply.header(header::LOCATION), Some("/"));
    app.shutdown().await;
}

#[tokio::test]
async fn require_sso_refuses_a_member_and_allows_the_owner() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    add_member_with_password(&app, &org_id, "member@example.com").await;
    let saved = connect(&app, &cookie, &org_id, &idp, json!({"isRequired": true})).await;
    assert_eq!(saved.status, StatusCode::CREATED, "{}", saved.body);
    assert_eq!(saved.json()["isRequired"], true);

    let member = app
        .login("member@example.com", "correct horse battery staple")
        .await;
    assert_eq!(member.status, StatusCode::FORBIDDEN);
    assert_eq!(member.code(), "sso_required");

    let owner = app
        .login("owner@example.com", "correct horse battery staple")
        .await;
    assert_eq!(
        owner.status,
        StatusCode::OK,
        "the owner keeps the break glass"
    );

    // A member who is in another org too is not refused.
    add_member_with_password(&app, &org_id, "second@example.com").await;
    let other_org = {
        let reply = app
            .post(
                "/v1/orgs",
                json!({"name": "Another"}),
                Auth::Cookie(&cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED);
        common::id_of(&reply.json(), "/id")
    };
    let mut tx = app.db.db.system().await.unwrap();
    let user = users::by_email(&mut tx, "second@example.com")
        .await
        .unwrap()
        .unwrap();
    memberships::add(
        &mut tx,
        Uuid::parse_str(&other_org).unwrap(),
        user.id,
        "member",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let two_orgs = app
        .login("second@example.com", "correct horse battery staple")
        .await;
    assert_eq!(two_orgs.status, StatusCode::OK);

    app.shutdown().await;
}

#[tokio::test]
async fn a_member_cannot_read_or_change_the_connection() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (owner_cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    add_member_with_password(&app, &org_id, "member@example.com").await;
    let member_cookie = cookie_of(
        &app.login("member@example.com", "correct horse battery staple")
            .await,
    );
    connect(&app, &owner_cookie, &org_id, &idp, json!({})).await;

    let read = app
        .get(
            &format!("/v1/orgs/{org_id}/sso"),
            Auth::Cookie(&member_cookie),
        )
        .await;
    assert_eq!(read.status, StatusCode::FORBIDDEN);
    assert_eq!(read.code(), "permission_denied");

    let write = connect(&app, &member_cookie, &org_id, &idp, json!({})).await;
    assert_eq!(write.status, StatusCode::FORBIDDEN);

    let api_key = app
        .create_org_api_key(&owner_cookie, &org_id, &["admin"])
        .await;
    let by_key = app
        .get(&format!("/v1/orgs/{org_id}/sso"), Auth::Bearer(&api_key))
        .await;
    assert_eq!(
        by_key.status,
        StatusCode::FORBIDDEN,
        "a key is not an admin person"
    );

    let (_other_cookie, other) = app.signup("stranger@example.com", "Other").await;
    let other_cookie = {
        let reply = app
            .login("stranger@example.com", "correct horse battery staple")
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        cookie_of(&reply)
    };
    assert_ne!(other["org"]["id"], org_id);
    let stranger = app
        .get(
            &format!("/v1/orgs/{org_id}/sso"),
            Auth::Cookie(&other_cookie),
        )
        .await;
    assert_eq!(stranger.status, StatusCode::NOT_FOUND);

    app.shutdown().await;
}

#[tokio::test]
async fn the_client_secret_never_appears_in_a_response_or_an_audit_event() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    let saved = connect(&app, &cookie, &org_id, &idp, json!({})).await;
    assert!(!saved.body.contains(CLIENT_SECRET));
    let read = app
        .get(&format!("/v1/orgs/{org_id}/sso"), Auth::Cookie(&cookie))
        .await;
    assert!(!read.body.contains(CLIENT_SECRET));

    sign_in(&app, &idp, &slug, "newcomer@example.com", "subject-1", None).await;
    let audit = app
        .get(
            &format!("/v1/orgs/{org_id}/audit-events"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(audit.status, StatusCode::OK);
    assert!(!audit.body.contains(CLIENT_SECRET));
    assert!(audit.body.contains("sso.updated"));
    assert!(audit.body.contains("sso.signed_in"));

    let mut tx = app.tenant(&org_id).await;
    let sealed =
        sqlx::query_scalar::<_, Vec<u8>>("select client_secret_ciphertext from sso_connections")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    tx.commit().await.unwrap();
    assert!(
        !String::from_utf8_lossy(&sealed).contains(CLIENT_SECRET),
        "the column holds ciphertext"
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_connection_that_cannot_be_discovered_is_rejected_at_the_issuer() {
    let app = TestApp::with_sso().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let reply = app
        .put(
            &format!("/v1/orgs/{org_id}/sso"),
            json!({
                "issuer": "http://127.0.0.1:1/nowhere",
                "clientId": CLIENT_ID,
                "clientSecret": CLIENT_SECRET,
                "defaultRole": "member",
                "isRequired": false,
                "isEnabled": true,
            }),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert_eq!(reply.code(), "invalid_request");
    reply.assert_invalid_fields(&["/issuer"]);
    assert!(!reply.body.contains(CLIENT_SECRET));

    let read = app
        .get(&format!("/v1/orgs/{org_id}/sso"), Auth::Cookie(&cookie))
        .await;
    assert_eq!(read.status, StatusCode::NOT_FOUND);
    app.shutdown().await;
}

#[tokio::test]
async fn auth_methods_report_what_the_sign_in_page_shows() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();

    let before = app
        .get(&format!("/v1/auth/methods?org={slug}"), Auth::None)
        .await;
    assert_eq!(before.status, StatusCode::OK);
    assert_eq!(before.json(), json!({"password": true, "sso": false}));

    connect(&app, &cookie, &org_id, &idp, json!({})).await;
    let after = app
        .get(&format!("/v1/auth/methods?org={slug}"), Auth::None)
        .await;
    assert_eq!(after.json(), json!({"password": true, "sso": true}));

    connect(&app, &cookie, &org_id, &idp, json!({"isRequired": true})).await;
    let required = app
        .get(&format!("/v1/auth/methods?org={slug}"), Auth::None)
        .await;
    assert_eq!(required.json(), json!({"password": false, "sso": true}));

    let unknown = app
        .get("/v1/auth/methods?org=nobody-here", Auth::None)
        .await;
    assert_eq!(unknown.json(), json!({"password": true, "sso": false}));

    let missing = app.get("/v1/auth/methods", Auth::None).await;
    assert_eq!(missing.status, StatusCode::BAD_REQUEST);

    app.shutdown().await;
}

#[tokio::test]
async fn a_disabled_connection_cannot_be_started() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({"isEnabled": false})).await;

    let reply = app
        .get(&format!("/v1/auth/sso/{slug}/start"), Auth::None)
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert_eq!(reply.code(), "not_found");
    app.shutdown().await;
}

#[tokio::test]
async fn a_callback_from_another_browser_is_refused() {
    let app = TestApp::with_sso().await;
    let idp = Idp::start().await;
    let (cookie, body) = app.signup("owner@example.com", "Acme").await;
    let org_id = common::id_of(&body, "/org/id");
    let slug = body["org"]["slug"].as_str().unwrap().to_owned();
    connect(&app, &cookie, &org_id, &idp, json!({})).await;

    // Someone starts a sign-in as themselves and hands the callback URL to another browser.
    let attacker = begin(&app, &slug, None).await;
    idp.set_token(idp.sign(&attacker.nonce, "owner@example.com", "subject-1"));
    let other = begin(&app, &slug, None).await;
    for cookie in [None, Some(other.browser.as_str())] {
        let reply = callback_from(&app, "code", &attacker.state, cookie).await;
        assert_redirected_to_login(&reply, "sso_failed");
    }

    // The browser that started it still completes, so the refusal did not spend the attempt.
    let reply = callback(&app, "code", &attacker).await;
    assert_eq!(reply.status, StatusCode::FOUND, "{}", reply.body);
    app.shutdown().await;
}
