//! `/scim/v2/Users`: a SCIM user is the Hyperion user matched by email plus an org membership,
//! with the SCIM id and external id kept per org. `active: false` suspends the membership and
//! `DELETE` does the same after removing the group mappings.

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use hyperion_db::Tx;
use hyperion_db::models::scim::ScimUserRecord;
use hyperion_db::repo::{memberships, scim, users};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::state::AppState;

use super::error::{ScimError, ScimResult};
use super::filter;
use super::patch::{self, PatchKind, PatchRequest};
use super::{
    ScimAccess, ScimBody, ScimJson, ScimListQuery, ScimMeta, ScimQuery, USER_SCHEMA, audit_write,
    list_response, method_not_allowed, page, resource_location,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/scim/v2/Users",
            get(list_users)
                .post(create_user)
                .fallback(method_not_allowed),
        )
        .route(
            "/scim/v2/Users/{id}",
            get(get_user)
                .put(replace_user)
                .patch(patch_user)
                .delete(delete_user)
                .fallback(method_not_allowed),
        )
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct UserInput {
    schemas: Vec<String>,
    id: Option<String>,
    external_id: Option<String>,
    user_name: Option<String>,
    name: Option<NameInput>,
    display_name: Option<String>,
    active: Option<Value>,
    emails: Vec<EmailInput>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct NameInput {
    formatted: Option<String>,
    given_name: Option<String>,
    family_name: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct EmailInput {
    value: Option<String>,
    primary: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScimUserResource {
    schemas: [&'static str; 1],
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    external_id: Option<String>,
    user_name: String,
    name: ScimName,
    display_name: String,
    active: bool,
    emails: Vec<ScimEmail>,
    groups: Vec<ScimGroupRef>,
    meta: ScimMeta,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScimName {
    formatted: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    given_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    family_name: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScimEmail {
    value: String,
    primary: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScimGroupRef {
    value: String,
    display: String,
}

/// The mutable view of a user that both `PUT` and `PATCH` build before one write.
struct UserChanges {
    user_name: String,
    external_id: Option<String>,
    given_name: Option<String>,
    family_name: Option<String>,
    display_name: String,
    is_active: bool,
    name_provided: bool,
    display_is_explicit: bool,
}

fn clean(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn combine_name(given: Option<&str>, family: Option<&str>) -> Option<String> {
    let given = given.unwrap_or("").trim();
    let family = family.unwrap_or("").trim();
    match (given.is_empty(), family.is_empty()) {
        (true, true) => None,
        (true, false) => Some(family.to_owned()),
        (false, true) => Some(given.to_owned()),
        (false, false) => Some(format!("{given} {family}")),
    }
}

impl UserChanges {
    fn from_record(record: &ScimUserRecord) -> Self {
        Self {
            user_name: record.user_name.clone(),
            external_id: record.external_id.clone(),
            given_name: record.given_name.clone(),
            family_name: record.family_name.clone(),
            display_name: record.display_name.clone(),
            is_active: !record.is_suspended,
            name_provided: false,
            display_is_explicit: false,
        }
    }

    fn from_input(input: &UserInput) -> ScimResult<Self> {
        let user_name = input
            .user_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ScimError::invalid_value("userName is required."))?
            .to_owned();
        let given_name = input
            .name
            .as_ref()
            .and_then(|name| clean(name.given_name.as_deref()));
        let family_name = input
            .name
            .as_ref()
            .and_then(|name| clean(name.family_name.as_deref()));
        let formatted = input
            .name
            .as_ref()
            .and_then(|name| clean(name.formatted.as_deref()));
        let explicit_display = input
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .or(formatted);
        let display_name = explicit_display
            .clone()
            .or_else(|| combine_name(given_name.as_deref(), family_name.as_deref()))
            .unwrap_or_else(|| user_name.clone());
        let is_active = match &input.active {
            Some(value) => patch::bool_value(value)
                .ok_or_else(|| ScimError::invalid_value("active is true or false."))?,
            None => true,
        };
        Ok(Self {
            user_name,
            external_id: clean(input.external_id.as_deref()),
            given_name,
            family_name,
            display_name,
            is_active,
            name_provided: input.name.is_some() || input.display_name.is_some(),
            display_is_explicit: explicit_display.is_some(),
        })
    }

    fn refresh_display(&mut self) {
        if !self.display_is_explicit {
            self.display_name =
                combine_name(self.given_name.as_deref(), self.family_name.as_deref())
                    .unwrap_or_else(|| self.user_name.clone());
        }
    }

    fn apply_operation(
        &mut self,
        kind: PatchKind,
        path: Option<&str>,
        value: Option<&Value>,
    ) -> ScimResult<()> {
        if let Some(path) = path {
            let normalized = patch::normalize_path(path);
            let lower = normalized.to_ascii_lowercase();
            if lower == "name" {
                return self.apply_name(kind, value);
            }
            if let Some(part) = lower.strip_prefix("name.") {
                let value = value.unwrap_or(&Value::Null);
                return self.set_name_part(part, kind, value);
            }
            let value = value.unwrap_or(&Value::Null);
            return self.apply_attribute(&lower, kind, value);
        }
        let Some(value) = value else {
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
            let lower = key.to_ascii_lowercase();
            if lower == "name" {
                self.apply_name(kind, Some(value))?;
            } else if lower == "schemas" || lower == "id" || lower == "meta" {
                continue;
            } else {
                self.apply_attribute(&lower, kind, value)?;
            }
        }
        Ok(())
    }

    fn apply_name(&mut self, kind: PatchKind, value: Option<&Value>) -> ScimResult<()> {
        self.name_provided = true;
        if kind == PatchKind::Remove {
            self.given_name = None;
            self.family_name = None;
            self.display_is_explicit = false;
            self.refresh_display();
            return Ok(());
        }
        let Some(value) = value else {
            return Err(ScimError::invalid_value("name carries a value object."));
        };
        let Some(object) = value.as_object() else {
            return Err(ScimError::invalid_value("name carries a value object."));
        };
        for (key, value) in object {
            let lower = key.to_ascii_lowercase();
            if matches!(lower.as_str(), "givenname" | "familyname" | "formatted") {
                self.set_name_part(&lower, kind, value)?;
            }
        }
        Ok(())
    }

    fn set_name_part(&mut self, part: &str, kind: PatchKind, value: &Value) -> ScimResult<()> {
        self.name_provided = true;
        let text = if kind == PatchKind::Remove {
            None
        } else {
            Some(
                value
                    .as_str()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| ScimError::invalid_value("A name part is a string."))?,
            )
        };
        match part {
            "givenname" => self.given_name = text,
            "familyname" => self.family_name = text,
            "formatted" => {
                self.display_name = text.unwrap_or_default();
                self.display_is_explicit = !self.display_name.is_empty();
                self.refresh_display();
            }
            _ => return Err(ScimError::invalid_path("name has no such part.")),
        }
        self.refresh_display();
        Ok(())
    }

    fn apply_attribute(
        &mut self,
        attribute: &str,
        kind: PatchKind,
        value: &Value,
    ) -> ScimResult<()> {
        match attribute {
            "username" => {
                if kind == PatchKind::Remove {
                    return Err(ScimError::invalid_path("userName cannot be removed."));
                }
                let text = patch::string_value(value)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| ScimError::invalid_value("userName is a string."))?;
                self.user_name = text;
                self.refresh_display();
            }
            "externalid" => {
                self.external_id = if kind == PatchKind::Remove {
                    None
                } else {
                    patch::optional_string(value)
                        .ok_or_else(|| ScimError::invalid_value("externalId is a string or null."))?
                        .filter(|value| !value.is_empty())
                };
            }
            "displayname" => {
                self.name_provided = true;
                if kind == PatchKind::Remove {
                    self.display_is_explicit = false;
                } else {
                    let text = patch::string_value(value).unwrap_or_default();
                    self.display_is_explicit = !text.is_empty();
                    self.display_name = text;
                }
                self.refresh_display();
            }
            "active" => {
                self.is_active = if kind == PatchKind::Remove {
                    false
                } else {
                    patch::bool_value(value)
                        .ok_or_else(|| ScimError::invalid_value("active is true or false."))?
                };
            }
            "name" => self.apply_name(kind, Some(value))?,
            "emails" | "phonenumbers" | "ims" | "photos" | "addresses" | "entitlements"
            | "roles" | "x509certificates" | "nickname" | "profileurl" | "title" | "usertype"
            | "preferredlanguage" | "locale" | "timezone" => {
                // Accepted and ignored: Hyperion keeps the email in userName, not a second copy.
            }
            "groups" => {
                return Err(ScimError::mutability(
                    "Group membership is changed through /scim/v2/Groups.",
                ));
            }
            "id" | "meta" | "schemas" => {}
            _ => return Err(ScimError::invalid_path("The path names no user attribute.")),
        }
        Ok(())
    }
}

/// A user resource with the groups it belongs to.
async fn resource(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    record: &ScimUserRecord,
) -> ScimResult<ScimUserResource> {
    let groups = scim::groups_for_user(conn, record.org_id, record.user_id).await?;
    let id = record.id.to_string();
    Ok(ScimUserResource {
        schemas: [USER_SCHEMA],
        id: id.clone(),
        external_id: record.external_id.clone(),
        user_name: record.user_name.clone(),
        name: ScimName {
            formatted: record.display_name.clone(),
            given_name: record.given_name.clone(),
            family_name: record.family_name.clone(),
        },
        display_name: record.display_name.clone(),
        active: !record.is_suspended,
        emails: vec![ScimEmail {
            value: record.user_name.clone(),
            primary: true,
        }],
        groups: groups
            .into_iter()
            .map(|(id, display)| ScimGroupRef {
                value: id.to_string(),
                display,
            })
            .collect(),
        meta: ScimMeta {
            resource_type: "User",
            created: record.created_at,
            last_modified: record.updated_at,
            location: resource_location(state, "Users", &id),
        },
    })
}

fn parse_id(raw: &str) -> ScimResult<Uuid> {
    Uuid::parse_str(raw).map_err(|_| ScimError::not_found())
}

fn check_email(email: &str) -> ScimResult<()> {
    if !email.contains('@') || email.chars().count() > 320 || email.contains(char::is_whitespace) {
        return Err(ScimError::invalid_value("userName is an email address."));
    }
    Ok(())
}

/// Adds or restores the membership, or suspends it. An owner is never suspended.
async fn set_access(
    conn: &mut sqlx::PgConnection,
    org_id: Uuid,
    user_id: Uuid,
    is_active: bool,
) -> ScimResult<()> {
    let access = memberships::lock_access(conn, org_id, user_id).await?;
    match (access, is_active) {
        (Some(_), true) => {
            memberships::set_suspended(conn, org_id, user_id, false).await?;
            scim::recompute_role(conn, org_id, user_id).await?;
        }
        (Some(access), false) => {
            if access.role == memberships::OWNER {
                return Err(ScimError::mutability(
                    "An owner is not deprovisioned by SCIM.",
                ));
            }
            memberships::set_suspended(conn, org_id, user_id, true).await?;
        }
        (None, true) => {
            let role = scim::default_role(conn, org_id).await?;
            memberships::add(conn, org_id, user_id, &role).await?;
            scim::recompute_role(conn, org_id, user_id).await?;
        }
        (None, false) => return Err(ScimError::not_found()),
    }
    Ok(())
}

/// Writes the attributes and the membership state of an existing SCIM user.
async fn write_existing(
    tx: &mut Tx,
    record: &ScimUserRecord,
    changes: &UserChanges,
) -> ScimResult<ScimUserRecord> {
    check_email(&changes.user_name)?;
    if let Some(other) = users::by_email(tx, &changes.user_name).await?
        && other.id != record.user_id
    {
        return Err(ScimError::uniqueness(
            "A user with this userName already exists.",
        ));
    }
    // Never write `users`: the global account belongs to the person, and another org may adopt
    // it. A userName that names a different existing account is a uniqueness conflict.
    scim::update_user_attributes(
        tx,
        record.org_id,
        record.id,
        &scim::ScimUserAttributes {
            user_name: &changes.user_name,
            display_name: &changes.display_name,
            external_id: changes.external_id.as_deref(),
            given_name: changes.given_name.as_deref(),
            family_name: changes.family_name.as_deref(),
        },
    )
    .await?;
    set_access(tx, record.org_id, record.user_id, changes.is_active).await?;
    scim::recompute_role(tx, record.org_id, record.user_id).await?;
    scim::get_user(tx, record.org_id, record.id)
        .await?
        .ok_or_else(ScimError::not_found)
}

async fn list_users(
    State(state): State<AppState>,
    access: ScimAccess,
    ScimQuery(query): ScimQuery<ScimListQuery>,
) -> ScimResult<ScimJson<super::ScimListResponse<ScimUserResource>>> {
    let mut filter = scim::ScimUserFilter::default();
    if let Some(raw) = query.filter.as_deref() {
        let (attribute, value) = filter::parse_eq(raw)?;
        match attribute.as_str() {
            "username" => filter.user_name = Some(value),
            "displayname" => filter.display_name = Some(value),
            "externalid" => filter.external_id = Some(value),
            "id" => filter.id = Some(value),
            "active" => {
                filter.active = Some(match value.to_ascii_lowercase().as_str() {
                    "true" => true,
                    "false" => false,
                    _ => {
                        return Err(ScimError::invalid_filter("active is true or false."));
                    }
                });
            }
            _ => {
                return Err(ScimError::invalid_filter(
                    "Filter by userName, displayName, externalId, id or active.",
                ));
            }
        }
    }
    let page = page(&query);
    let mut tx = state.db().tenant(access.org_id).await?;
    let (rows, total) =
        scim::list_users(&mut tx, access.org_id, &filter, page.offset, page.limit).await?;
    let mut resources = Vec::with_capacity(rows.len());
    for row in &rows {
        resources.push(resource(&state, &mut tx, row).await?);
    }
    tx.commit().await?;
    Ok(ScimJson(list_response(total, page, resources)))
}

async fn get_user(
    State(state): State<AppState>,
    access: ScimAccess,
    Path(id): Path<String>,
) -> ScimResult<ScimJson<ScimUserResource>> {
    let id = parse_id(&id)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let record = scim::get_user(&mut tx, access.org_id, id)
        .await?
        .ok_or_else(ScimError::not_found)?;
    let view = resource(&state, &mut tx, &record).await?;
    tx.commit().await?;
    Ok(ScimJson(view))
}

async fn create_user(
    State(state): State<AppState>,
    access: ScimAccess,
    ScimBody(input): ScimBody<UserInput>,
) -> ScimResult<(StatusCode, ScimJson<ScimUserResource>)> {
    let changes = UserChanges::from_input(&input)?;
    check_email(&changes.user_name)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    if scim::find_user_by_name(&mut tx, access.org_id, &changes.user_name)
        .await?
        .is_some()
    {
        return Err(ScimError::uniqueness(
            "A user with this userName already exists.",
        ));
    }
    let existing = users::by_email(&mut tx, &changes.user_name).await?;
    // Adoption changes nothing on the global row: the account keeps its email, name and password.
    let user = match existing {
        Some(user) => user,
        None => {
            users::create_without_password(&mut tx, &changes.user_name, &changes.display_name)
                .await?
        }
    };
    let record = scim::create_user(
        &mut tx,
        access.org_id,
        user.id,
        &scim::ScimUserAttributes {
            user_name: &changes.user_name,
            display_name: &changes.display_name,
            external_id: changes.external_id.as_deref(),
            given_name: changes.given_name.as_deref(),
            family_name: changes.family_name.as_deref(),
        },
    )
    .await?;
    let is_member = memberships::access_of(&mut tx, access.org_id, user.id)
        .await?
        .is_some();
    if !is_member {
        let role = scim::default_role(&mut tx, access.org_id).await?;
        memberships::add(&mut tx, access.org_id, user.id, &role).await?;
    }
    set_access(&mut tx, access.org_id, user.id, changes.is_active).await?;
    scim::recompute_role(&mut tx, access.org_id, user.id).await?;
    let record = scim::get_user(&mut tx, access.org_id, record.id)
        .await?
        .ok_or_else(ScimError::internal)?;
    let view = resource(&state, &mut tx, &record).await?;
    tx.commit().await?;
    audit_write(
        &state,
        access,
        "scim.user.created",
        "scim_user",
        &record.id.to_string(),
        serde_json::json!({"userId": record.user_id, "userName": record.user_name}),
    )
    .await;
    Ok((StatusCode::CREATED, ScimJson(view)))
}

async fn replace_user(
    State(state): State<AppState>,
    access: ScimAccess,
    Path(id): Path<String>,
    ScimBody(input): ScimBody<UserInput>,
) -> ScimResult<ScimJson<ScimUserResource>> {
    let id = parse_id(&id)?;
    let changes = UserChanges::from_input(&input)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let record = scim::lock_user(&mut tx, access.org_id, id)
        .await?
        .ok_or_else(ScimError::not_found)?;
    let was_active = !record.is_suspended;
    let updated = write_existing(&mut tx, &record, &changes).await?;
    let view = resource(&state, &mut tx, &updated).await?;
    tx.commit().await?;
    let action = if was_active && !changes.is_active {
        "scim.user.deactivated"
    } else if !was_active && changes.is_active {
        "scim.user.reactivated"
    } else {
        "scim.user.updated"
    };
    audit_write(
        &state,
        access,
        action,
        "scim_user",
        &updated.id.to_string(),
        serde_json::json!({"userId": updated.user_id, "userName": updated.user_name}),
    )
    .await;
    Ok(ScimJson(view))
}

async fn patch_user(
    State(state): State<AppState>,
    access: ScimAccess,
    Path(id): Path<String>,
    ScimBody(request): ScimBody<PatchRequest>,
) -> ScimResult<ScimJson<ScimUserResource>> {
    let id = parse_id(&id)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let record = scim::lock_user(&mut tx, access.org_id, id)
        .await?
        .ok_or_else(ScimError::not_found)?;
    let was_active = !record.is_suspended;
    let mut changes = UserChanges::from_record(&record);
    for operation in &request.operations {
        changes.apply_operation(
            operation.kind()?,
            operation.path.as_deref(),
            operation.value.as_ref(),
        )?;
    }
    let updated = write_existing(&mut tx, &record, &changes).await?;
    let view = resource(&state, &mut tx, &updated).await?;
    tx.commit().await?;
    let action = if was_active && !changes.is_active {
        "scim.user.deactivated"
    } else if !was_active && changes.is_active {
        "scim.user.reactivated"
    } else {
        "scim.user.updated"
    };
    audit_write(
        &state,
        access,
        action,
        "scim_user",
        &updated.id.to_string(),
        serde_json::json!({"userId": updated.user_id, "userName": updated.user_name}),
    )
    .await;
    Ok(ScimJson(view))
}

async fn delete_user(
    State(state): State<AppState>,
    access: ScimAccess,
    Path(id): Path<String>,
) -> ScimResult<StatusCode> {
    let id = parse_id(&id)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let record = scim::lock_user(&mut tx, access.org_id, id)
        .await?
        .ok_or_else(ScimError::not_found)?;
    let role = memberships::access_of(&mut tx, access.org_id, record.user_id).await?;
    if role.is_some_and(|access| access.role == memberships::OWNER) {
        return Err(ScimError::mutability("An owner is not removed by SCIM."));
    }
    scim::delete_group_members_for_user(&mut tx, access.org_id, record.user_id).await?;
    scim::delete_user(&mut tx, access.org_id, record.id).await?;
    memberships::set_suspended(&mut tx, access.org_id, record.user_id, true).await?;
    scim::recompute_role(&mut tx, access.org_id, record.user_id).await?;
    tx.commit().await?;
    audit_write(
        &state,
        access,
        "scim.user.deleted",
        "scim_user",
        &record.id.to_string(),
        serde_json::json!({"userId": record.user_id, "userName": record.user_name}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}
