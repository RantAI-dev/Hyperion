//! Converts a promptfoo or DeepEval test file into Hyperion suite YAML, so a team can move its
//! existing tests in from the web as well as with `hyperion import`. Nothing is stored: the caller
//! reads the preview and the warnings, then saves the YAML through `PUT …/suites/by-key/{key}/source`.
//! The one read is whether the key is taken, because that save would replace the existing suite.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use hyperion_core::suite::is_kebab_key;
use hyperion_core::{ImportError, ImportReport, from_deepeval, from_promptfoo};
use hyperion_db::repo::suites;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::JsonBody;
use crate::resources::common::Validation;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/projects/{projectId}/suites/import", post(import_suite))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Format {
    Promptfoo,
    Deepeval,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImportRequest {
    format: Format,
    /// The file's text: promptfoo YAML or DeepEval JSON.
    source: String,
    key: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct WarningView {
    path: String,
    message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExistingSuiteView {
    id: Uuid,
    level: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportView {
    /// The suite in Hyperion's YAML format, ready for `PUT …/suites/by-key/{key}/source`.
    source: String,
    case_count: usize,
    warnings: Vec<WarningView>,
    /// A suite that already uses this key: saving would replace its cases, so the caller asks first.
    existing_suite: Option<ExistingSuiteView>,
}

async fn import_suite(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<ImportRequest>,
) -> ApiResult<Json<ImportView>> {
    // Only someone who may save the result may ask for it; the conversion itself reads nothing.
    access.require(Need::Write)?;
    let mut check = Validation::new();
    if !is_kebab_key(&request.key) {
        check.push(
            "/key",
            "Use lower-case letters, digits and dashes, starting with a letter.",
        );
    }
    if request.source.trim().is_empty() {
        check.push("/source", "Paste or upload the file to import.");
    }
    check.finish()?;

    let converted = match request.format {
        Format::Promptfoo => from_promptfoo(&request.source, &request.key),
        Format::Deepeval => from_deepeval(&request.source, &request.key),
    };
    let ImportReport { suite, warnings } = converted.map_err(|error| {
        if let Some(detail) = error.detail() {
            // The parser's text can quote the upload, so it is logged, never returned.
            tracing::info!(detail, "an imported suite file did not parse");
        }
        let message = match &error {
            ImportError::Parse { .. } => match request.format {
                Format::Promptfoo => "This is not a promptfoo YAML file Hyperion can read.",
                Format::Deepeval => "This is not a DeepEval JSON file Hyperion can read.",
            }
            .to_owned(),
            ImportError::Invalid(reason) => format!("The converted suite is not valid: {reason}"),
        };
        AppError::field("/source", message)
    })?;
    // The conversion never stores; a script assertion has nowhere to run anyway, so name it now
    // instead of at the save through `PUT …/source`.
    let mut check = Validation::new();
    crate::resources::common::check_assertions_for_server(
        &mut check,
        "/defaults/assert",
        &suite.defaults.assert,
        state.config().allow_private_networks,
    );
    for (index, case) in suite.cases.iter().enumerate() {
        crate::resources::common::check_case(
            &mut check,
            &format!("/cases/{index}"),
            case,
            &suite.defaults,
        );
        crate::resources::common::check_assertions_for_server(
            &mut check,
            &format!("/cases/{index}/assert"),
            &case.assert,
            state.config().allow_private_networks,
        );
    }
    check.finish()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let existing = match suites::by_key(
        &mut tx,
        access.org_id,
        Some(access.project_id),
        &request.key,
    )
    .await?
    {
        Some(found) => Some(found),
        None => suites::by_key(&mut tx, access.org_id, None, &request.key).await?,
    };
    tx.commit().await?;
    let source = serde_norway::to_string(&suite).map_err(|error| {
        tracing::error!(error = %error, "serialising an imported suite failed");
        AppError::internal()
    })?;
    Ok(Json(ImportView {
        source,
        case_count: suite.cases.len(),
        warnings: warnings
            .into_iter()
            .map(|warning| WarningView {
                path: warning.path,
                message: warning.message,
            })
            .collect(),
        existing_suite: existing.map(|found| ExistingSuiteView {
            id: found.id,
            level: found.level,
        }),
    }))
}
