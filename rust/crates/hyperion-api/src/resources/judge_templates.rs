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
use crate::extract::{List, PaginationQuery, PathParams, QueryParams};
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

/// The catalogue in a fixed order, `?limit=&cursor=` like every list. The cursor is the offset
/// into that order as a string: the catalogue has no `created_at`, so the keyset cursors other
/// lists use cannot apply to sixteen read-only entries.
async fn list_templates(
    _caller: Caller,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<TemplateListItemView>>> {
    // A shipped file only fails its parse in the catalogue tests, which the gate runs; `catalogue`
    // returning an error here means a corrupt build, so 500 with no detail is the right answer.
    let catalogue = hyperion_core::catalogue().map_err(|_| AppError::internal())?;
    let limit = match page.limit {
        None => 50,
        Some(limit) if limit < 1 => {
            return Err(AppError::field("/limit", "Use 1 to 200."));
        }
        Some(limit) => limit.min(200),
    };
    let offset = match &page.cursor {
        None => 0,
        Some(cursor) => cursor.parse::<usize>().map_err(|_| {
            AppError::field("/cursor", "Use the nextCursor of a previous response.")
        })?,
    };
    let all: Vec<TemplateListItemView> = catalogue
        .templates
        .iter()
        .map(TemplateListItemView::from)
        .collect();
    let total = all.len();
    let end = offset.saturating_add(limit as usize).min(total);
    let data: Vec<TemplateListItemView> = if offset < total {
        all.get(offset..end)
            .map(|page| page.to_vec())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let next_cursor = if end < total {
        Some(end.to_string())
    } else {
        None
    };
    Ok(Json(List { data, next_cursor }))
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
