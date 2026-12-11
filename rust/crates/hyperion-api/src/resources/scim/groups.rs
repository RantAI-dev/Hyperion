//! `/scim/v2/Groups`: the group and its members. The role a group grants is set by an org admin
//! through `PUT /v1/orgs/{orgId}/scim/groups/{id}`, not through the SCIM resource.

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use hyperion_db::models::scim::{ScimGroup, ScimUserRecord};
use hyperion_db::repo::scim;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::state::AppState;

use super::error::{ScimError, ScimResult};
use super::filter;
use super::patch::{self, MemberPath, PatchKind, PatchRequest};
use super::{
    GROUP_SCHEMA, ScimAccess, ScimBody, ScimJson, ScimListQuery, ScimMeta, ScimQuery, audit_write,
    list_response, method_not_allowed, page, resource_location,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/scim/v2/Groups",
            get(list_groups)
                .post(create_group)
                .fallback(method_not_allowed),
        )
        .route(
            "/scim/v2/Groups/{id}",
            get(get_group)
                .put(replace_group)
                .patch(patch_group)
                .delete(delete_group)
                .fallback(method_not_allowed),
        )
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct GroupInput {
    schemas: Vec<String>,
    id: Option<String>,
    external_id: Option<String>,
    display_name: Option<String>,
    members: Vec<MemberInput>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MemberInput {
    value: Option<String>,
    display: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScimGroupResource {
    schemas: [&'static str; 1],
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    external_id: Option<String>,
    display_name: String,
    members: Vec<ScimMember>,
    meta: ScimMeta,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScimMember {
    value: String,
    display: String,
    #[serde(rename = "type")]
    kind: &'static str,
}

async fn resource(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    group: &ScimGroup,
) -> ScimResult<ScimGroupResource> {
    let members = scim::group_members(conn, group.org_id, group.id).await?;
    let id = group.id.to_string();
    Ok(ScimGroupResource {
        schemas: [GROUP_SCHEMA],
        id: id.clone(),
        external_id: group.external_id.clone(),
        display_name: group.display_name.clone(),
        members: members
            .into_iter()
            .map(|member| ScimMember {
                value: member.scim_user_id.to_string(),
                display: member.user_name,
                kind: "User",
            })
            .collect(),
        meta: ScimMeta {
            resource_type: "Group",
            created: group.created_at,
            last_modified: group.updated_at,
            location: resource_location(state, "Groups", &id),
        },
    })
}

fn parse_id(raw: &str) -> ScimResult<Uuid> {
    Uuid::parse_str(raw).map_err(|_| ScimError::not_found())
}

fn display_name(input: &GroupInput) -> ScimResult<String> {
    input
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.chars().count() <= 200)
        .map(str::to_owned)
        .ok_or_else(|| ScimError::invalid_value("displayName is 1 to 200 characters."))
}

fn clean(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn member_values(input: &GroupInput) -> ScimResult<Vec<String>> {
    let mut values = Vec::with_capacity(input.members.len());
    for member in &input.members {
        match member.value.as_deref().map(str::trim) {
            Some(value) if !value.is_empty() => values.push(value.to_owned()),
            _ => return Err(ScimError::invalid_value("A member needs a value.")),
        }
    }
    Ok(values)
}

/// Resolves SCIM user ids to Hyperion user ids, removing duplicates.
async fn resolve_members(
    conn: &mut sqlx::PgConnection,
    org_id: Uuid,
    values: &[String],
) -> ScimResult<Vec<Uuid>> {
    let mut users = Vec::with_capacity(values.len());
    for value in values {
        let id = Uuid::parse_str(value)
            .map_err(|_| ScimError::invalid_value("A member value is not a user id."))?;
        let record: ScimUserRecord = scim::get_user(conn, org_id, id).await?.ok_or_else(|| {
            ScimError::invalid_value("A member is not a user of this organisation.")
        })?;
        if !users.contains(&record.user_id) {
            users.push(record.user_id);
        }
    }
    Ok(users)
}

async fn recompute(
    conn: &mut sqlx::PgConnection,
    org_id: Uuid,
    old: &[Uuid],
    new: &[Uuid],
) -> ScimResult<()> {
    let mut affected = old.to_vec();
    for user_id in new {
        if !affected.contains(user_id) {
            affected.push(*user_id);
        }
    }
    for user_id in affected {
        scim::recompute_role(conn, org_id, user_id).await?;
    }
    Ok(())
}

async fn list_groups(
    State(state): State<AppState>,
    access: ScimAccess,
    ScimQuery(query): ScimQuery<ScimListQuery>,
) -> ScimResult<ScimJson<super::ScimListResponse<ScimGroupResource>>> {
    let mut filter = scim::ScimGroupFilter::default();
    if let Some(raw) = query.filter.as_deref() {
        let (attribute, value) = filter::parse_eq(raw)?;
        match attribute.as_str() {
            "displayname" => filter.display_name = Some(value),
            "externalid" => filter.external_id = Some(value),
            "id" => filter.id = Some(value),
            _ => {
                return Err(ScimError::invalid_filter(
                    "Filter by displayName, externalId or id.",
                ));
            }
        }
    }
    let page = page(&query);
    let mut tx = state.db().tenant(access.org_id).await?;
    let (rows, total) =
        scim::list_groups(&mut tx, access.org_id, &filter, page.offset, page.limit).await?;
    let mut resources = Vec::with_capacity(rows.len());
    for row in &rows {
        resources.push(resource(&state, &mut tx, row).await?);
    }
    tx.commit().await?;
    Ok(ScimJson(list_response(total, page, resources)))
}

async fn get_group(
    State(state): State<AppState>,
    access: ScimAccess,
    Path(id): Path<String>,
) -> ScimResult<ScimJson<ScimGroupResource>> {
    let id = parse_id(&id)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let group = scim::get_group(&mut tx, access.org_id, id)
        .await?
        .ok_or_else(ScimError::not_found)?;
    let view = resource(&state, &mut tx, &group).await?;
    tx.commit().await?;
    Ok(ScimJson(view))
}

async fn create_group(
    State(state): State<AppState>,
    access: ScimAccess,
    ScimBody(input): ScimBody<GroupInput>,
) -> ScimResult<(StatusCode, ScimJson<ScimGroupResource>)> {
    let name = display_name(&input)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let group = scim::create_group(
        &mut tx,
        access.org_id,
        clean(input.external_id.as_deref()).as_deref(),
        &name,
    )
    .await?;
    let members = resolve_members(&mut tx, access.org_id, &member_values(&input)?).await?;
    scim::add_group_members(&mut tx, access.org_id, group.id, &members).await?;
    recompute(&mut tx, access.org_id, &[], &members).await?;
    let group = scim::get_group(&mut tx, access.org_id, group.id)
        .await?
        .ok_or_else(ScimError::internal)?;
    let view = resource(&state, &mut tx, &group).await?;
    tx.commit().await?;
    audit_write(
        &state,
        access,
        "scim.group.created",
        "scim_group",
        &group.id.to_string(),
        serde_json::json!({"displayName": group.display_name, "memberCount": members.len()}),
    )
    .await;
    Ok((StatusCode::CREATED, ScimJson(view)))
}

async fn replace_group(
    State(state): State<AppState>,
    access: ScimAccess,
    Path(id): Path<String>,
    ScimBody(input): ScimBody<GroupInput>,
) -> ScimResult<ScimJson<ScimGroupResource>> {
    let id = parse_id(&id)?;
    let name = display_name(&input)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let group = scim::lock_group(&mut tx, access.org_id, id)
        .await?
        .ok_or_else(ScimError::not_found)?;
    let old = scim::group_user_ids(&mut tx, access.org_id, group.id).await?;
    let members = resolve_members(&mut tx, access.org_id, &member_values(&input)?).await?;
    let group = scim::update_group(
        &mut tx,
        access.org_id,
        group.id,
        clean(input.external_id.as_deref()).as_deref(),
        &name,
    )
    .await?;
    scim::replace_group_members(&mut tx, access.org_id, group.id, &members).await?;
    recompute(&mut tx, access.org_id, &old, &members).await?;
    let view = resource(&state, &mut tx, &group).await?;
    tx.commit().await?;
    audit_write(
        &state,
        access,
        "scim.group.updated",
        "scim_group",
        &group.id.to_string(),
        serde_json::json!({"displayName": group.display_name, "memberCount": members.len()}),
    )
    .await;
    Ok(ScimJson(view))
}

async fn patch_group(
    State(state): State<AppState>,
    access: ScimAccess,
    Path(id): Path<String>,
    ScimBody(request): ScimBody<PatchRequest>,
) -> ScimResult<ScimJson<ScimGroupResource>> {
    let id = parse_id(&id)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let group = scim::lock_group(&mut tx, access.org_id, id)
        .await?
        .ok_or_else(ScimError::not_found)?;
    let old = scim::group_user_ids(&mut tx, access.org_id, group.id).await?;
    let mut display_name = group.display_name.clone();
    let mut external_id = group.external_id.clone();
    let mut members = old.clone();
    for operation in &request.operations {
        let kind = operation.kind()?;
        if let Some(path) = operation.path.as_deref() {
            if let Some(member_path) = patch::member_path(path)? {
                apply_member_operation(
                    &mut tx,
                    access.org_id,
                    &mut members,
                    kind,
                    member_path,
                    operation.value.as_ref(),
                )
                .await?;
                continue;
            }
            let normalized = patch::normalize_path(path);
            match normalized.to_ascii_lowercase().as_str() {
                "displayname" => {
                    display_name =
                        patch::string_value(operation.value.as_ref().unwrap_or(&Value::Null))
                            .filter(|value| !value.is_empty() && value.chars().count() <= 200)
                            .ok_or_else(|| {
                                ScimError::invalid_value("displayName is 1 to 200 characters.")
                            })?;
                }
                "externalid" => {
                    external_id = if kind == PatchKind::Remove {
                        None
                    } else {
                        patch::optional_string(operation.value.as_ref().unwrap_or(&Value::Null))
                            .ok_or_else(|| {
                                ScimError::invalid_value("externalId is a string or null.")
                            })?
                            .filter(|value| !value.is_empty())
                    };
                }
                "id" | "meta" | "schemas" => {}
                _ => {
                    return Err(ScimError::invalid_path(
                        "The path names no group attribute.",
                    ));
                }
            }
            continue;
        }
        let Some(value) = operation.value.as_ref() else {
            return Err(ScimError::invalid_value(
                "An operation without a path carries a value object.",
            ));
        };
        let Some(object) = value.as_object() else {
            return Err(ScimError::invalid_value(
                "An operation without a path carries a value object.",
            ));
        };
        for (key, value) in object {
            match key.to_ascii_lowercase().as_str() {
                "displayname" => {
                    display_name = patch::string_value(value)
                        .filter(|value| !value.is_empty() && value.chars().count() <= 200)
                        .ok_or_else(|| {
                            ScimError::invalid_value("displayName is 1 to 200 characters.")
                        })?;
                }
                "externalid" => {
                    external_id = patch::optional_string(value)
                        .ok_or_else(|| ScimError::invalid_value("externalId is a string or null."))?
                        .filter(|value| !value.is_empty());
                }
                "members" => {
                    let values = patch::member_values(value)?;
                    let resolved = resolve_members(&mut tx, access.org_id, &values).await?;
                    match kind {
                        PatchKind::Add => {
                            for user_id in resolved {
                                if !members.contains(&user_id) {
                                    members.push(user_id);
                                }
                            }
                        }
                        PatchKind::Replace => members = resolved,
                        PatchKind::Remove => members.retain(|id| !resolved.contains(id)),
                    }
                }
                "schemas" | "id" | "meta" => {}
                _ => {
                    return Err(ScimError::invalid_path(
                        "The value names no group attribute.",
                    ));
                }
            }
        }
    }
    let group = scim::update_group(
        &mut tx,
        access.org_id,
        group.id,
        external_id.as_deref(),
        &display_name,
    )
    .await?;
    scim::replace_group_members(&mut tx, access.org_id, group.id, &members).await?;
    recompute(&mut tx, access.org_id, &old, &members).await?;
    let view = resource(&state, &mut tx, &group).await?;
    tx.commit().await?;
    audit_write(
        &state,
        access,
        "scim.group.updated",
        "scim_group",
        &group.id.to_string(),
        serde_json::json!({"displayName": group.display_name, "memberCount": members.len()}),
    )
    .await;
    Ok(ScimJson(view))
}

async fn apply_member_operation(
    conn: &mut sqlx::PgConnection,
    org_id: Uuid,
    members: &mut Vec<Uuid>,
    kind: PatchKind,
    path: MemberPath,
    value: Option<&Value>,
) -> ScimResult<()> {
    match path {
        MemberPath::All => match kind {
            PatchKind::Remove => members.clear(),
            PatchKind::Replace => {
                let values = patch::member_values(value.unwrap_or(&Value::Null))?;
                *members = resolve_members(conn, org_id, &values).await?;
            }
            PatchKind::Add => {
                let values = patch::member_values(value.unwrap_or(&Value::Null))?;
                for user_id in resolve_members(conn, org_id, &values).await? {
                    if !members.contains(&user_id) {
                        members.push(user_id);
                    }
                }
            }
        },
        MemberPath::One(value) => {
            let resolved = resolve_members(conn, org_id, &[value]).await?;
            match kind {
                PatchKind::Remove => {
                    members.retain(|id| !resolved.contains(id));
                }
                PatchKind::Add | PatchKind::Replace => {
                    for user_id in resolved {
                        if !members.contains(&user_id) {
                            members.push(user_id);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

async fn delete_group(
    State(state): State<AppState>,
    access: ScimAccess,
    Path(id): Path<String>,
) -> ScimResult<StatusCode> {
    let id = parse_id(&id)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let group = scim::lock_group(&mut tx, access.org_id, id)
        .await?
        .ok_or_else(ScimError::not_found)?;
    let old = scim::group_user_ids(&mut tx, access.org_id, group.id).await?;
    scim::delete_group(&mut tx, access.org_id, group.id).await?;
    recompute(&mut tx, access.org_id, &old, &[]).await?;
    tx.commit().await?;
    audit_write(
        &state,
        access,
        "scim.group.deleted",
        "scim_group",
        &group.id.to_string(),
        serde_json::json!({"displayName": group.display_name}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
