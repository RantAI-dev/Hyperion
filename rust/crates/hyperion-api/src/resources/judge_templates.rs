//! Ready-made judge templates: the read-only catalogue compiled into the binary. Not tenant
//! data, so any authenticated principal may read it; installing a template into a judge lives
//! beside the judge routes.
use axum::Json;
use axum::Router;
use axum::routing::get;
use hyperion_core::{Localized, Need, Template, find};
use serde::Deserialize;

use crate::auth::Caller;
use crate::error::{ApiResult, AppError};
use crate::extract::{List, PathParams, QueryParams};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/judge-templates", get(list_templates))
        .route("/v1/judge-templates/{key}", get(get_template))
}

/// What the catalogue list shows for one template, without its calibration examples.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TemplateListItemView {
    key: String,
    version: u32,
    name: Localized,
    description: Localized,
    needs: Vec<Need>,
    kind: &'static str,
    threshold: f64,
    languages: Vec<String>,
    calibration_size: CalibrationSizeView,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CalibrationSizeView {
    en: u32,
    id: u32,
}

impl From<&Template> for TemplateListItemView {
    fn from(template: &Template) -> Self {
        let mut en = 0;
        let mut id = 0;
        let mut languages = Vec::new();
        for example in &template.calibration {
            if example.language == "en" {
                en += 1;
            } else if example.language == "id" {
                id += 1;
            }
            if !languages.contains(&example.language) {
                languages.push(example.language.clone());
            }
        }
        languages.sort();
        Self {
            key: template.key.clone(),
            version: template.version,
            name: template.name.clone(),
            description: template.description.clone(),
            needs: template.needs.clone(),
            kind: template.assertion.kind(),
            threshold: template.threshold,
            languages,
            calibration_size: CalibrationSizeView { en, id },
        }
    }
}

async fn list_templates(_caller: Caller) -> ApiResult<Json<List<TemplateListItemView>>> {
    let catalogue = hyperion_core::catalogue().map_err(|_| AppError::internal())?;
    let data = catalogue
        .templates
        .iter()
        .map(TemplateListItemView::from)
        .collect();
    Ok(Json(List {
        data,
        next_cursor: None,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TemplatePath {
    key: String,
}

#[derive(Debug, Default, Deserialize)]
struct TemplateQuery {
    #[serde(default)]
    version: Option<u32>,
}

async fn get_template(
    _caller: Caller,
    PathParams(path): PathParams<TemplatePath>,
    QueryParams(query): QueryParams<TemplateQuery>,
) -> ApiResult<Json<Template>> {
    let catalogue = hyperion_core::catalogue().map_err(|_| AppError::internal())?;
    let template = find(catalogue, &path.key, query.version).map_err(|_| AppError::not_found())?;
    Ok(Json(template.clone()))
}
