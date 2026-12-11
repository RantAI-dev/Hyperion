//! SCIM discovery: `ServiceProviderConfig`, `ResourceTypes` and `Schemas`. What is not implemented
//! is advertised as unsupported: bulk, sort, `/Me`, password change and ETags.

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use serde_json::{Value, json};

use crate::state::AppState;

use super::{
    GROUP_SCHEMA, LIST_SCHEMA, RESOURCE_TYPE_SCHEMA, SCHEMA_SCHEMA, SERVICE_PROVIDER_CONFIG_SCHEMA,
    ScimAccess, ScimJson, USER_SCHEMA, method_not_allowed, resource_location,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/scim/v2/ServiceProviderConfig",
            get(service_provider_config).fallback(method_not_allowed),
        )
        .route(
            "/scim/v2/ResourceTypes",
            get(resource_types).fallback(method_not_allowed),
        )
        .route(
            "/scim/v2/Schemas",
            get(schemas).fallback(method_not_allowed),
        )
}

async fn service_provider_config(_access: ScimAccess) -> ScimJson<Value> {
    ScimJson(json!({
        "schemas": [SERVICE_PROVIDER_CONFIG_SCHEMA],
        "documentationUri": "https://github.com/RantAI-dev/Hyperion/blob/main/docs/scim.md",
        "patch": {"supported": true},
        "bulk": {"supported": false, "maxOperations": 0, "maxPayloadSize": 0},
        "filter": {"supported": true, "maxResults": 200},
        "changePassword": {"supported": false},
        "sort": {"supported": false},
        "etag": {"supported": false},
        "authenticationSchemes": [{
            "type": "oauthbearertoken",
            "name": "OAuth Bearer Token",
            "description": "An org SCIM token created in Hyperion.",
            "specUri": "https://www.rfc-editor.org/rfc/rfc6750",
            "primary": true
        }]
    }))
}

async fn resource_types(State(state): State<AppState>, _access: ScimAccess) -> ScimJson<Value> {
    let user_location = resource_location(&state, "ResourceTypes", "User");
    let group_location = resource_location(&state, "ResourceTypes", "Group");
    ScimJson(json!({
        "schemas": [LIST_SCHEMA],
        "totalResults": 2,
        "Resources": [
            {
                "schemas": [RESOURCE_TYPE_SCHEMA],
                "id": "User",
                "name": "User",
                "endpoint": "/Users",
                "description": "A person in the organisation.",
                "schema": USER_SCHEMA,
                "meta": {"resourceType": "ResourceType", "location": user_location}
            },
            {
                "schemas": [RESOURCE_TYPE_SCHEMA],
                "id": "Group",
                "name": "Group",
                "endpoint": "/Groups",
                "description": "A group whose members get the role mapped in Hyperion.",
                "schema": GROUP_SCHEMA,
                "meta": {"resourceType": "ResourceType", "location": group_location}
            }
        ]
    }))
}

async fn schemas(State(state): State<AppState>, _access: ScimAccess) -> ScimJson<Value> {
    let user_location = resource_location(&state, "Schemas", "User");
    let group_location = resource_location(&state, "Schemas", "Group");
    ScimJson(json!({
        "schemas": [LIST_SCHEMA],
        "totalResults": 2,
        "Resources": [
            {
                "schemas": [SCHEMA_SCHEMA],
                "id": USER_SCHEMA,
                "name": "User",
                "description": "A person provisioned by the identity provider.",
                "attributes": [
                    {"name": "userName", "type": "string", "multiValued": false, "required": true,
                     "caseExact": false, "mutability": "readWrite", "returned": "default",
                     "uniqueness": "server"},
                    {"name": "name", "type": "complex", "multiValued": false, "required": false,
                     "mutability": "readWrite", "returned": "default", "uniqueness": "none",
                     "subAttributes": [
                        {"name": "formatted", "type": "string", "multiValued": false, "required": false,
                         "caseExact": false, "mutability": "readWrite", "returned": "default", "uniqueness": "none"},
                        {"name": "givenName", "type": "string", "multiValued": false, "required": false,
                         "caseExact": false, "mutability": "readWrite", "returned": "default", "uniqueness": "none"},
                        {"name": "familyName", "type": "string", "multiValued": false, "required": false,
                         "caseExact": false, "mutability": "readWrite", "returned": "default", "uniqueness": "none"}
                     ]},
                    {"name": "displayName", "type": "string", "multiValued": false, "required": false,
                     "caseExact": false, "mutability": "readWrite", "returned": "default", "uniqueness": "none"},
                    {"name": "externalId", "type": "string", "multiValued": false, "required": false,
                     "caseExact": true, "mutability": "readWrite", "returned": "default", "uniqueness": "none"},
                    {"name": "active", "type": "boolean", "multiValued": false, "required": false,
                     "mutability": "readWrite", "returned": "default", "uniqueness": "none"},
                    {"name": "emails", "type": "complex", "multiValued": true, "required": false,
                     "mutability": "readWrite", "returned": "default", "uniqueness": "none",
                     "subAttributes": [
                        {"name": "value", "type": "string", "multiValued": false, "required": false,
                         "caseExact": false, "mutability": "readWrite", "returned": "default", "uniqueness": "none"},
                        {"name": "primary", "type": "boolean", "multiValued": false, "required": false,
                         "mutability": "readWrite", "returned": "default", "uniqueness": "none"}
                     ]},
                    {"name": "groups", "type": "complex", "multiValued": true, "required": false,
                     "mutability": "readOnly", "returned": "default", "uniqueness": "none",
                     "subAttributes": [
                        {"name": "value", "type": "string", "multiValued": false, "required": false,
                         "caseExact": true, "mutability": "readOnly", "returned": "default", "uniqueness": "none"},
                        {"name": "display", "type": "string", "multiValued": false, "required": false,
                         "caseExact": false, "mutability": "readOnly", "returned": "default", "uniqueness": "none"}
                     ]}
                ],
                "meta": {"resourceType": "Schema", "location": user_location}
            },
            {
                "schemas": [SCHEMA_SCHEMA],
                "id": GROUP_SCHEMA,
                "name": "Group",
                "description": "A group of people and the role it grants.",
                "attributes": [
                    {"name": "displayName", "type": "string", "multiValued": false, "required": true,
                     "caseExact": false, "mutability": "readWrite", "returned": "default",
                     "uniqueness": "server"},
                    {"name": "externalId", "type": "string", "multiValued": false, "required": false,
                     "caseExact": true, "mutability": "readWrite", "returned": "default", "uniqueness": "none"},
                    {"name": "members", "type": "complex", "multiValued": true, "required": false,
                     "mutability": "readWrite", "returned": "default", "uniqueness": "none",
                     "subAttributes": [
                        {"name": "value", "type": "string", "multiValued": false, "required": false,
                         "caseExact": true, "mutability": "readWrite", "returned": "default", "uniqueness": "none"},
                        {"name": "display", "type": "string", "multiValued": false, "required": false,
                         "caseExact": false, "mutability": "readOnly", "returned": "default", "uniqueness": "none"},
                        {"name": "type", "type": "string", "multiValued": false, "required": false,
                         "caseExact": false, "mutability": "readOnly", "returned": "default", "uniqueness": "none"}
                     ]}
                ],
                "meta": {"resourceType": "Schema", "location": group_location}
            }
        ]
    }))
}
