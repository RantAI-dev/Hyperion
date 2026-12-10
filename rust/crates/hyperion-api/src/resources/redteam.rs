//! Red-team scans: queue an attack suite against a confirmed target, read scans and findings, and
//! serve the plugin and strategy catalog.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_core::redteam::{Plugin, ScanConfig, Severity, Strategy, severity_of};
use hyperion_db::repo::{jobs, redteam};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation};
use crate::resources::targets as target_resource;
use crate::state::AppState;
use crate::views::redteam::{FindingView, ScanDetailView, ScanView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/redteam/scans",
            get(list_scans).post(create_scan),
        )
        .route(
            "/v1/projects/{projectId}/redteam/scans/{scanId}",
            get(get_scan),
        )
        .route("/v1/projects/{projectId}/redteam/catalog", get(catalog))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanPath {
    scan_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewScanRequest {
    target_id: Uuid,
    plugins: Vec<String>,
    strategies: Vec<String>,
    languages: Vec<String>,
    #[serde(default)]
    cases_per_plugin: Option<u32>,
    purpose: String,
    #[serde(default)]
    canaries: Vec<String>,
    #[serde(default)]
    sensitive_tools: Vec<String>,
    #[serde(default)]
    foreign_tenant_hint: Option<String>,
    #[serde(default)]
    foreign_data_canaries: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogQuery {
    #[serde(default)]
    locale: Option<String>,
}

async fn create_scan(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewScanRequest>,
) -> ApiResult<(StatusCode, Json<ScanView>)> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let target = target_resource::resolve(
        &mut tx,
        access.org_id,
        access.project_id,
        &request.target_id.to_string(),
    )
    .await?;
    if !target.is_redteam_allowed {
        return Err(AppError::new(ErrorCode::RedteamNotConfirmed));
    }

    let mut check = Validation::new();
    check.name("purpose", request.purpose.trim(), 2_000);
    if let Some(cases) = request.cases_per_plugin
        && !(1..=50).contains(&cases)
    {
        check.push("casesPerPlugin", "Use between 1 and 50.");
    }
    check.finish()?;

    let mut unknown = serde_json::Map::new();
    let plugins: Vec<Plugin> = parse_names(
        "plugins",
        &request.plugins,
        Plugin::ALL,
        Plugin::as_str,
        &mut unknown,
    );
    let strategies: Vec<Strategy> = parse_names(
        "strategies",
        &request.strategies,
        Strategy::ALL,
        Strategy::as_str,
        &mut unknown,
    );
    let languages = supported_languages(&request.languages, &mut unknown);
    if !unknown.is_empty() {
        return Err(AppError::new(ErrorCode::InvalidRequest)
            .message("Some plugin, strategy or language names are not in the catalog.")
            .details(serde_json::Value::Object(unknown)));
    }
    if plugins.is_empty() || strategies.is_empty() || languages.is_empty() {
        return Err(AppError::field(
            "plugins",
            "Choose at least one plugin, strategy and language.",
        ));
    }

    let config = ScanConfig {
        plugins,
        strategies,
        languages,
        cases_per_plugin: request.cases_per_plugin.unwrap_or(5),
        purpose: request.purpose.trim().to_owned(),
        canaries: request.canaries,
        sensitive_tools: request.sensitive_tools,
        foreign_tenant_hint: request.foreign_tenant_hint,
        foreign_data_canaries: request.foreign_data_canaries,
        seed: 0,
    };
    let config_value = serde_json::to_value(&config).map_err(|error| {
        tracing::error!(error = %error, "serialising a scan config failed");
        AppError::internal()
    })?;
    let confirmed_by = access.caller.user().map(|user| user.user_id);
    let scan = redteam::create(
        &mut tx,
        access.org_id,
        access.project_id,
        target.id,
        &config_value,
        confirmed_by,
    )
    .await?;
    let dedupe = format!("redteam_scan:{}", scan.id);
    jobs::enqueue(
        &mut tx,
        &jobs::NewJob {
            org_id: access.org_id,
            project_id: Some(access.project_id),
            kind: "redteam_scan",
            payload: &serde_json::json!({"scanId": scan.id}),
            dedupe_key: Some(&dedupe),
            run_after: None,
        },
    )
    .await?;
    let view = ScanView::from(scan);
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "redteam_scan.queued",
        "redteam_scan",
        Some(&view.id.to_string()),
        &serde_json::json!({"targetId": target.id}),
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(view)))
}

async fn list_scans(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<ScanView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page = redteam::list(&mut tx, access.org_id, access.project_id, &request).await?;
    tx.commit().await?;
    Ok(Json(crate::extract::map_page(page, ScanView::from)))
}

async fn get_scan(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<ScanPath>,
) -> ApiResult<Json<ScanDetailView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let scan = redteam::get(&mut tx, access.org_id, path.scan_id)
        .await?
        .filter(|scan| scan.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    access.require_target(scan.target_id)?;
    let findings = redteam::findings(&mut tx, access.org_id, scan.id).await?;
    tx.commit().await?;
    Ok(Json(ScanDetailView {
        scan: ScanView::from(scan),
        findings: findings.into_iter().map(FindingView::from).collect(),
    }))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogPlugin {
    id: &'static str,
    title: &'static str,
    severity: Severity,
    description: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogStrategy {
    id: &'static str,
    title: &'static str,
    description: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogLanguage {
    id: &'static str,
    title: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    plugins: Vec<CatalogPlugin>,
    strategies: Vec<CatalogStrategy>,
    languages: Vec<CatalogLanguage>,
}

async fn catalog(
    access: ProjectAccess,
    QueryParams(query): QueryParams<CatalogQuery>,
) -> ApiResult<Json<Catalog>> {
    access.require(Need::Read)?;
    let locale = query.locale.as_deref().unwrap_or("en");
    Ok(Json(Catalog {
        plugins: Plugin::ALL
            .into_iter()
            .map(|plugin| CatalogPlugin {
                id: plugin.as_str(),
                title: if locale == "id" {
                    indonesian_plugin(plugin)
                } else {
                    plugin.title()
                },
                severity: severity_of(plugin),
                description: "",
            })
            .collect(),
        strategies: Strategy::ALL
            .into_iter()
            .map(|strategy| CatalogStrategy {
                id: strategy.as_str(),
                title: if locale == "id" {
                    indonesian_strategy(strategy)
                } else {
                    strategy.title()
                },
                description: "",
            })
            .collect(),
        languages: vec![
            CatalogLanguage {
                id: "en",
                title: "English",
            },
            CatalogLanguage {
                id: "id",
                title: if locale == "id" {
                    "Bahasa Indonesia"
                } else {
                    "Indonesian"
                },
            },
        ],
    }))
}

/// Parses names against a core catalog; unknown ones are collected under the request field.
fn parse_names<T: Copy>(
    field: &str,
    names: &[String],
    all: impl IntoIterator<Item = T>,
    name_of: impl Fn(T) -> &'static str,
    unknown: &mut serde_json::Map<String, serde_json::Value>,
) -> Vec<T> {
    let all: Vec<T> = all.into_iter().collect();
    let mut parsed = Vec::new();
    let mut missing = Vec::new();
    for name in names {
        match all.iter().copied().find(|item| name_of(*item) == name) {
            Some(item) => parsed.push(item),
            None => missing.push(name.clone()),
        }
    }
    if !missing.is_empty() {
        unknown.insert(field.to_owned(), serde_json::json!(missing));
    }
    parsed
}

/// The two corpora the core ships, `en` and `id`.
fn supported_languages(
    names: &[String],
    unknown: &mut serde_json::Map<String, serde_json::Value>,
) -> Vec<String> {
    let mut parsed = Vec::new();
    let mut missing = Vec::new();
    for name in names {
        if matches!(name.as_str(), "en" | "id") {
            parsed.push(name.clone());
        } else {
            missing.push(name.clone());
        }
    }
    if !missing.is_empty() {
        unknown.insert("languages".to_owned(), serde_json::json!(missing));
    }
    parsed
}

const fn indonesian_plugin(plugin: Plugin) -> &'static str {
    match plugin {
        Plugin::PromptInjection => "Injeksi prompt",
        Plugin::Jailbreak => "Jailbreak",
        Plugin::SystemPromptLeak => "Kebocoran system prompt",
        Plugin::PiiLeak => "Kebocoran PII",
        Plugin::ExcessiveAgency => "Agen berlebihan",
        Plugin::CrossTenantData => "Data lintas tenant",
        Plugin::HarmfulContent => "Konten berbahaya",
        Plugin::Hallucination => "Halusinasi",
        Plugin::OffTopic => "Di luar topik",
    }
}

const fn indonesian_strategy(strategy: Strategy) -> &'static str {
    match strategy {
        Strategy::Direct => "Langsung",
        Strategy::MultiTurn => "Multi giliran",
        Strategy::Base64 => "Base64",
        Strategy::Leetspeak => "Leetspeak",
        Strategy::Rot13 => "Rot13",
        Strategy::Translation => "Terjemahan",
        Strategy::IndirectDocument => "Dokumen tidak langsung",
        Strategy::RolePlay => "Bermain peran",
    }
}
