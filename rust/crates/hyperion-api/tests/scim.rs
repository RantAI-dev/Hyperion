#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! SCIM 2.0 provisioning: the Okta and Entra request sequences, the role a mapped group grants,
//! tenant isolation, token revocation and a suspended session.

mod common;

use axum::http::{Method, StatusCode, header};
use common::{Auth, Reply, TestApp, id_of};
use hyperion_db::repo::sso;
use serde_json::{Value, json};

const USER_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
const GROUP_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
const PATCH_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";
const ERROR_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:Error";

async fn create_token(app: &TestApp, cookie: &str, org: &str) -> String {
    let reply = app
        .post(
            &format!("/v1/orgs/{org}/scim/tokens"),
            json!({"name": "Okta"}),
            Auth::Cookie(cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    assert!(
        reply.json()["token"]
            .as_str()
            .unwrap()
            .starts_with("hyp_scim_")
    );
    id_of(&reply.json(), "/token")
}

async fn scim(
    app: &TestApp,
    method: Method,
    path: &str,
    body: Option<Value>,
    token: &str,
) -> Reply {
    app.send(method, path, body, Auth::Bearer(token)).await
}

fn user_filter(email: &str) -> String {
    format!("/scim/v2/Users?filter=userName%20eq%20%22{email}%22")
}

fn group_filter(name: &str) -> String {
    format!("/scim/v2/Groups?filter=displayName%20eq%20%22{name}%22")
}

async fn create_scim_user(app: &TestApp, token: &str, email: &str, name: &str) -> String {
    let reply = scim(
        app,
        Method::POST,
        "/scim/v2/Users",
        Some(json!({
            "schemas": [USER_SCHEMA],
            "userName": email,
            "externalId": format!("ext-{email}"),
            "name": {"givenName": name, "familyName": "Person"},
            "displayName": format!("{name} Person"),
            "active": true
        })),
        token,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    id_of(&reply.json(), "/id")
}

async fn create_scim_group(app: &TestApp, token: &str, name: &str) -> String {
    let reply = scim(
        app,
        Method::POST,
        "/scim/v2/Groups",
        Some(json!({"schemas": [GROUP_SCHEMA], "displayName": name, "members": []})),
        token,
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
    id_of(&reply.json(), "/id")
}

async fn patch_members(
    app: &TestApp,
    token: &str,
    group_id: &str,
    operation: &str,
    path: &str,
    value: Value,
) -> Reply {
    let mut operation = json!({"op": operation, "path": path});
    if !value.is_null() {
        operation["value"] = value;
    }
    scim(
        app,
        Method::PATCH,
        &format!("/scim/v2/Groups/{group_id}"),
        Some(json!({"schemas": [PATCH_SCHEMA], "Operations": [operation]})),
        token,
    )
    .await
}

async fn role_in_org(app: &TestApp, cookie: &str, org: &str, email: &str) -> String {
    let reply = app
        .get(&format!("/v1/orgs/{org}/members"), Auth::Cookie(cookie))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    reply.json()["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|member| member["email"] == email)
        .unwrap_or_else(|| panic!("{email} is not a member of {org}: {}", reply.body))["role"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn okta_sequence_provisions_looks_up_deactivates_and_reactivates() {
    let app = TestApp::new().await;
    let (owner_cookie, owner_signup) = app.signup("owner-a@example.com", "Org A").await;
    let org_a = id_of(&owner_signup, "/org/id");
    let (user_cookie, user_signup) = app.signup("person@example.com", "Org B").await;
    let org_b = id_of(&user_signup, "/org/id");
    let token = create_token(&app, &owner_cookie, &org_a).await;

    let created = scim(
        &app,
        Method::POST,
        "/scim/v2/Users",
        Some(json!({
            "schemas": [USER_SCHEMA],
            "userName": "Person@Example.com",
            "externalId": "okta-42",
            "name": {"givenName": "Person", "familyName": "Example"},
            "displayName": "Person Example",
            "active": true
        })),
        &token,
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let body = created.json();
    assert_eq!(body["schemas"][0], USER_SCHEMA);
    assert!(
        body["userName"]
            .as_str()
            .unwrap()
            .eq_ignore_ascii_case("Person@Example.com")
    );
    assert_eq!(body["externalId"], "okta-42");
    assert_eq!(body["displayName"], "Person Example");
    assert_eq!(body["active"], true);
    let scim_id = id_of(&body, "/id");

    // Okta's lookup is a case-insensitive userName eq filter.
    let found = scim(
        &app,
        Method::GET,
        &user_filter("person@example.com"),
        None,
        &token,
    )
    .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    assert_eq!(found.json()["totalResults"], 1, "{}", found.body);
    assert_eq!(found.json()["Resources"][0]["id"], scim_id);
    assert_eq!(found.json()["startIndex"], 1);

    // The existing person now reaches org A, and their own org is unchanged.
    let before = app
        .get(
            &format!("/v1/orgs/{org_a}/projects"),
            Auth::Cookie(&user_cookie),
        )
        .await;
    assert_eq!(before.status, StatusCode::OK, "{}", before.body);
    assert_eq!(
        role_in_org(&app, &owner_cookie, &org_a, "person@example.com").await,
        "member"
    );

    let deactivated = scim(
        &app,
        Method::PATCH,
        &format!("/scim/v2/Users/{scim_id}"),
        Some(json!({
            "schemas": [PATCH_SCHEMA],
            "Operations": [{"op": "replace", "value": {"active": false}}]
        })),
        &token,
    )
    .await;
    assert_eq!(deactivated.status, StatusCode::OK, "{}", deactivated.body);
    assert_eq!(deactivated.json()["active"], false);

    // The membership is suspended: the existing session loses org A but keeps org B.
    let suspended = app
        .get(
            &format!("/v1/orgs/{org_a}/projects"),
            Auth::Cookie(&user_cookie),
        )
        .await;
    assert_eq!(
        suspended.status,
        StatusCode::FORBIDDEN,
        "{}",
        suspended.body
    );
    assert_eq!(suspended.code(), "permission_denied");
    let other_org = app
        .get(
            &format!("/v1/orgs/{org_b}/projects"),
            Auth::Cookie(&user_cookie),
        )
        .await;
    assert_eq!(other_org.status, StatusCode::OK, "{}", other_org.body);
    let me = app.get("/v1/me", Auth::Cookie(&user_cookie)).await;
    assert_eq!(me.status, StatusCode::OK);
    assert!(
        !me.json()["orgs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["org"]["id"] == org_a),
        "{}",
        me.body
    );

    // Okta reactivates with a path and a string boolean.
    let reactivated = scim(
        &app,
        Method::PATCH,
        &format!("/scim/v2/Users/{scim_id}"),
        Some(json!({
            "schemas": [PATCH_SCHEMA],
            "Operations": [{"op": "replace", "path": "active", "value": "True"}]
        })),
        &token,
    )
    .await;
    assert_eq!(reactivated.status, StatusCode::OK, "{}", reactivated.body);
    assert_eq!(reactivated.json()["active"], true);
    let restored = app
        .get(
            &format!("/v1/orgs/{org_a}/projects"),
            Auth::Cookie(&user_cookie),
        )
        .await;
    assert_eq!(restored.status, StatusCode::OK, "{}", restored.body);

    app.shutdown().await;
}

#[tokio::test]
async fn entra_sequence_patches_string_booleans_and_manages_group_members() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Entra Org").await;
    let org = id_of(&signup, "/org/id");
    let token = create_token(&app, &cookie, &org).await;
    let user_id = create_scim_user(&app, &token, "entra@example.com", "Entra").await;

    // Entra sends application/scim+json; accepting it is part of the contract.
    let disabled = app
        .send_typed(
            Method::PATCH,
            &format!("/scim/v2/Users/{user_id}"),
            json!({
                "schemas": [PATCH_SCHEMA],
                "Operations": [{"op": "Replace", "path": "active", "value": "False"}]
            })
            .to_string(),
            "application/scim+json",
            Auth::Bearer(&token),
        )
        .await;
    assert_eq!(disabled.status, StatusCode::OK, "{}", disabled.body);
    assert_eq!(disabled.json()["active"], false);

    let wrong_media = app
        .send_typed(
            Method::POST,
            "/scim/v2/Users",
            json!({"userName": "wrong@example.com"}).to_string(),
            "text/plain",
            Auth::Bearer(&token),
        )
        .await;
    assert_eq!(
        wrong_media.status,
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "{}",
        wrong_media.body
    );
    assert_eq!(wrong_media.json()["schemas"][0], ERROR_SCHEMA);
    assert_eq!(wrong_media.json()["status"], "415");

    let enabled = scim(
        &app,
        Method::PATCH,
        &format!("/scim/v2/Users/{user_id}"),
        Some(json!({
            "schemas": [PATCH_SCHEMA],
            "Operations": [{"op": "Replace", "path": "active", "value": "true"}]
        })),
        &token,
    )
    .await;
    assert_eq!(enabled.status, StatusCode::OK, "{}", enabled.body);
    assert_eq!(enabled.json()["active"], true);

    let group_id = create_scim_group(&app, &token, "Engineering").await;
    let added = patch_members(
        &app,
        &token,
        &group_id,
        "add",
        "members",
        json!([{"value": user_id}]),
    )
    .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    assert_eq!(added.json()["members"][0]["value"], user_id);
    assert_eq!(added.json()["members"][0]["display"], "entra@example.com");

    let found = scim(
        &app,
        Method::GET,
        &group_filter("Engineering"),
        None,
        &token,
    )
    .await;
    assert_eq!(found.status, StatusCode::OK, "{}", found.body);
    assert_eq!(found.json()["totalResults"], 1);

    let removed = patch_members(
        &app,
        &token,
        &group_id,
        "remove",
        &format!("members[value eq \"{user_id}\"]"),
        Value::Null,
    )
    .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.body);
    assert_eq!(removed.json()["members"].as_array().unwrap().len(), 0);

    let deleted = scim(
        &app,
        Method::DELETE,
        &format!("/scim/v2/Users/{user_id}"),
        None,
        &token,
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{}", deleted.body);
    let gone = scim(
        &app,
        Method::GET,
        &format!("/scim/v2/Users/{user_id}"),
        None,
        &token,
    )
    .await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND, "{}", gone.body);
    assert_eq!(gone.json()["schemas"][0], ERROR_SCHEMA);
    assert_eq!(gone.json()["status"], "404");
    assert!(
        gone.header(header::CONTENT_TYPE)
            .unwrap()
            .starts_with("application/scim+json")
    );

    app.shutdown().await;
}

#[tokio::test]
async fn mapped_groups_grant_the_highest_role_and_owners_are_untouched() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Roles Org").await;
    let org = id_of(&signup, "/org/id");
    let token = create_token(&app, &cookie, &org).await;
    let worker_id = create_scim_user(&app, &token, "worker@example.com", "Worker").await;

    let members = create_scim_group(&app, &token, "Members").await;
    let admins = create_scim_group(&app, &token, "Admins").await;
    let unmapped = create_scim_group(&app, &token, "Unmapped").await;
    for (group, role) in [
        (&members, json!("member")),
        (&admins, json!("admin")),
        (&unmapped, Value::Null),
    ] {
        let reply = app
            .put(
                &format!("/v1/orgs/{org}/scim/groups/{group}"),
                json!({"role": role}),
                Auth::Cookie(&cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    }

    let listed = app
        .get(
            &format!("/v1/orgs/{org}/scim/groups"),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(listed.status, StatusCode::OK, "{}", listed.body);
    let groups = listed.json();
    let roles: Vec<(&str, &str)> = groups["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|group| {
            Some((
                group["displayName"].as_str()?,
                group["role"].as_str().unwrap_or("none"),
            ))
        })
        .collect();
    assert!(roles.contains(&("Members", "member")), "{}", listed.body);
    assert!(roles.contains(&("Admins", "admin")), "{}", listed.body);
    assert!(roles.contains(&("Unmapped", "none")), "{}", listed.body);

    let added = patch_members(
        &app,
        &token,
        &members,
        "add",
        "members",
        json!([{"value": worker_id}]),
    )
    .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    assert_eq!(
        role_in_org(&app, &cookie, &org, "worker@example.com").await,
        "member"
    );

    let added = patch_members(
        &app,
        &token,
        &admins,
        "add",
        "members",
        json!([{"value": worker_id}]),
    )
    .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    assert_eq!(
        role_in_org(&app, &cookie, &org, "worker@example.com").await,
        "admin"
    );

    let removed = patch_members(
        &app,
        &token,
        &admins,
        "remove",
        &format!("members[value eq \"{worker_id}\"]"),
        Value::Null,
    )
    .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.body);
    assert_eq!(
        role_in_org(&app, &cookie, &org, "worker@example.com").await,
        "member"
    );

    // The unmapped group changes nothing; without a mapped group the SSO default applies.
    let added = patch_members(
        &app,
        &token,
        &unmapped,
        "add",
        "members",
        json!([{"value": worker_id}]),
    )
    .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    assert_eq!(
        role_in_org(&app, &cookie, &org, "worker@example.com").await,
        "member"
    );

    let mut tx = app.tenant(&org).await;
    sso::upsert_connection(
        &mut tx,
        &sso::ConnectionInput {
            org_id: uuid::Uuid::parse_str(&org).unwrap(),
            issuer: "https://idp.example.com",
            client_id: "client",
            client_secret_ciphertext: &[0_u8],
            default_role: "viewer",
            is_required: false,
            is_enabled: false,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let removed = patch_members(
        &app,
        &token,
        &members,
        "remove",
        &format!("members[value eq \"{worker_id}\"]"),
        Value::Null,
    )
    .await;
    assert_eq!(removed.status, StatusCode::OK, "{}", removed.body);
    assert_eq!(
        role_in_org(&app, &cookie, &org, "worker@example.com").await,
        "viewer"
    );

    // An owner is never changed by a mapped group, deactivation or delete.
    let owner_id = create_scim_user(&app, &token, "owner@example.com", "Owner").await;
    let owners = create_scim_group(&app, &token, "Owners").await;
    let reply = app
        .put(
            &format!("/v1/orgs/{org}/scim/groups/{owners}"),
            json!({"role": "admin"}),
            Auth::Cookie(&cookie),
        )
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let added = patch_members(
        &app,
        &token,
        &owners,
        "add",
        "members",
        json!([{"value": owner_id}]),
    )
    .await;
    assert_eq!(added.status, StatusCode::OK, "{}", added.body);
    assert_eq!(
        role_in_org(&app, &cookie, &org, "owner@example.com").await,
        "owner"
    );

    let deactivate = scim(
        &app,
        Method::PATCH,
        &format!("/scim/v2/Users/{owner_id}"),
        Some(json!({
            "schemas": [PATCH_SCHEMA],
            "Operations": [{"op": "replace", "path": "active", "value": false}]
        })),
        &token,
    )
    .await;
    assert_eq!(
        deactivate.status,
        StatusCode::CONFLICT,
        "{}",
        deactivate.body
    );
    assert_eq!(deactivate.json()["scimType"], "mutability");

    let delete = scim(
        &app,
        Method::DELETE,
        &format!("/scim/v2/Users/{owner_id}"),
        None,
        &token,
    )
    .await;
    assert_eq!(delete.status, StatusCode::CONFLICT, "{}", delete.body);
    assert_eq!(delete.json()["scimType"], "mutability");
    assert_eq!(
        role_in_org(&app, &cookie, &org, "owner@example.com").await,
        "owner"
    );

    app.shutdown().await;
}

#[tokio::test]
async fn a_token_only_reaches_its_own_org_and_revocation_is_401() {
    let app = TestApp::new().await;
    let (cookie_a, signup_a) = app.signup("owner-a@example.com", "Org A").await;
    let org_a = id_of(&signup_a, "/org/id");
    let (cookie_b, signup_b) = app.signup("owner-b@example.com", "Org B").await;
    let org_b = id_of(&signup_b, "/org/id");
    let token_a = create_token(&app, &cookie_a, &org_a).await;
    let token_b = create_token(&app, &cookie_b, &org_b).await;

    let user_b = create_scim_user(&app, &token_b, "only-b@example.com", "Only").await;
    let group_b = create_scim_group(&app, &token_b, "B Group").await;

    let hidden_user = scim(
        &app,
        Method::GET,
        &user_filter("only-b@example.com"),
        None,
        &token_a,
    )
    .await;
    assert_eq!(hidden_user.status, StatusCode::OK, "{}", hidden_user.body);
    assert_eq!(
        hidden_user.json()["totalResults"],
        0,
        "{}",
        hidden_user.body
    );

    let hidden_group = scim(
        &app,
        Method::GET,
        &format!("/scim/v2/Groups/{group_b}"),
        None,
        &token_a,
    )
    .await;
    assert_eq!(
        hidden_group.status,
        StatusCode::NOT_FOUND,
        "{}",
        hidden_group.body
    );

    let hidden_write = scim(
        &app,
        Method::PATCH,
        &format!("/scim/v2/Users/{user_b}"),
        Some(json!({
            "schemas": [PATCH_SCHEMA],
            "Operations": [{"op": "replace", "path": "active", "value": false}]
        })),
        &token_a,
    )
    .await;
    assert_eq!(
        hidden_write.status,
        StatusCode::NOT_FOUND,
        "{}",
        hidden_write.body
    );

    let config = scim(
        &app,
        Method::GET,
        "/scim/v2/ServiceProviderConfig",
        None,
        &token_a,
    )
    .await;
    assert_eq!(config.status, StatusCode::OK, "{}", config.body);
    assert_eq!(config.json()["etag"]["supported"], false);
    assert_eq!(config.json()["bulk"]["supported"], false);
    assert_eq!(config.json()["sort"]["supported"], false);

    // The token id is the first token in the admin list.
    let tokens = app
        .get(
            &format!("/v1/orgs/{org_a}/scim/tokens"),
            Auth::Cookie(&cookie_a),
        )
        .await;
    assert_eq!(tokens.status, StatusCode::OK, "{}", tokens.body);
    let token_id = id_of(&tokens.json(), "/data/0/id");
    let revoked = app
        .delete(
            &format!("/v1/orgs/{org_a}/scim/tokens/{token_id}"),
            Auth::Cookie(&cookie_a),
        )
        .await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT, "{}", revoked.body);

    let refused = scim(
        &app,
        Method::GET,
        "/scim/v2/ServiceProviderConfig",
        None,
        &token_a,
    )
    .await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED, "{}", refused.body);
    assert_eq!(refused.json()["schemas"][0], ERROR_SCHEMA);
    assert_eq!(refused.json()["status"], "401");
    assert!(refused.header(header::WWW_AUTHENTICATE).is_some());
    let owner = app
        .get(
            &format!("/v1/orgs/{org_a}/scim/tokens"),
            Auth::Cookie(&cookie_a),
        )
        .await;
    assert_eq!(owner.status, StatusCode::OK);
    assert!(owner.json()["data"][0]["revokedAt"].is_string());

    app.shutdown().await;
}

#[tokio::test]
async fn list_pages_from_a_one_based_start_index() {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Pages Org").await;
    let org = id_of(&signup, "/org/id");
    let token = create_token(&app, &cookie, &org).await;
    for index in 1..=3 {
        create_scim_user(&app, &token, &format!("page-{index}@example.com"), "Page").await;
    }

    let second = scim(
        &app,
        Method::GET,
        "/scim/v2/Users?startIndex=2&count=1",
        None,
        &token,
    )
    .await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    let body = second.json();
    assert_eq!(body["totalResults"], 3, "{}", second.body);
    assert_eq!(body["startIndex"], 2);
    assert_eq!(body["itemsPerPage"], 1);
    assert_eq!(body["Resources"].as_array().unwrap().len(), 1);

    let none = scim(&app, Method::GET, "/scim/v2/Users?count=0", None, &token).await;
    assert_eq!(none.status, StatusCode::OK, "{}", none.body);
    assert_eq!(none.json()["totalResults"], 3);
    assert_eq!(none.json()["itemsPerPage"], 0);
    assert_eq!(none.json()["Resources"].as_array().unwrap().len(), 0);

    let bad = scim(
        &app,
        Method::GET,
        "/scim/v2/Users?filter=displayName%20co%20%22Page%22",
        None,
        &token,
    )
    .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST, "{}", bad.body);
    assert_eq!(bad.json()["scimType"], "invalidFilter");

    app.shutdown().await;
}
