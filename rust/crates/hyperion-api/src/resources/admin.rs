//! Instance administration: the settings that belong to the whole deployment, not one org.
//!
//! Only a signed-in instance admin may read or replace the price table. It is global reference
//! data (no `org_id`, no row-level security), so a wrong row costs money for every tenant; the
//! change is audited in the admin's own org.
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_db::repo::memberships;
use hyperion_db::repo::model_prices;
use hyperion_db::repo::model_prices::NewPrice;
use serde::{Deserialize, Serialize};

use crate::auth::{Caller, CallerKind};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List};
use crate::resources::common;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route(
        "/v1/admin/model-prices",
        get(list_prices).put(replace_prices),
    )
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PriceView {
    provider: String,
    model_prefix: String,
    input_micro_usd_per_mtok: i64,
    output_micro_usd_per_mtok: i64,
}

impl From<model_prices::PriceRow> for PriceView {
    fn from(row: model_prices::PriceRow) -> Self {
        Self {
            provider: row.provider,
            model_prefix: row.model_prefix,
            input_micro_usd_per_mtok: row.input_micro_usd_per_mtok,
            output_micro_usd_per_mtok: row.output_micro_usd_per_mtok,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReplacePricesRequest {
    prices: Vec<NewPriceRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewPriceRequest {
    provider: String,
    model_prefix: String,
    input_micro_usd_per_mtok: i64,
    output_micro_usd_per_mtok: i64,
}

const MAX_ROWS: usize = 1_000;

fn require_instance_admin(caller: &Caller) -> ApiResult<()> {
    match &caller.kind {
        CallerKind::User(user) if user.is_instance_admin => Ok(()),
        _ => Err(AppError::forbidden().message("This setting needs an instance admin session.")),
    }
}

async fn list_prices(
    State(state): State<AppState>,
    caller: Caller,
) -> ApiResult<Json<List<PriceView>>> {
    require_instance_admin(&caller)?;
    let mut tx = state.db().system().await?;
    let rows = model_prices::list(&mut tx).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: rows.into_iter().map(PriceView::from).collect(),
        next_cursor: None,
    }))
}

async fn replace_prices(
    State(state): State<AppState>,
    caller: Caller,
    JsonBody(request): JsonBody<ReplacePricesRequest>,
) -> ApiResult<Json<List<PriceView>>> {
    require_instance_admin(&caller)?;
    let user = caller.require_user()?;
    let mut check = common::Validation::new();
    if request.prices.len() > MAX_ROWS {
        check.push("/prices", "Use at most 1000 rows.");
    }
    // The table is unique on (provider, prefix); a repeat would otherwise reach the index as a 500.
    let mut seen = std::collections::BTreeSet::new();
    for (index, row) in request.prices.iter().enumerate() {
        if !seen.insert((row.provider.trim(), row.model_prefix.trim())) {
            check.push(
                &format!("/prices/{index}/modelPrefix"),
                "This provider already has a price for this model prefix.",
            );
        }
        if row.provider.trim().is_empty() || row.provider.chars().count() > 60 {
            check.push(
                &format!("/prices/{index}/provider"),
                "Use 1 to 60 characters.",
            );
        }
        if row.model_prefix.trim().is_empty() || row.model_prefix.chars().count() > 120 {
            check.push(
                &format!("/prices/{index}/modelPrefix"),
                "Use 1 to 120 characters.",
            );
        }
        if row.input_micro_usd_per_mtok < 0 || row.output_micro_usd_per_mtok < 0 {
            check.push(
                &format!("/prices/{index}"),
                "Prices are zero or more micro-USD per million tokens.",
            );
        }
    }
    check.finish()?;

    // The audit event needs an org; an instance admin with no membership has nowhere to write it,
    // so the change is refused rather than made silently.
    let mut system = state.db().system().await?;
    let org_id = memberships::first_org_for_user(&mut system, user.user_id)
        .await?
        .ok_or_else(|| {
            AppError::forbidden()
                .message("This endpoint needs an instance admin who belongs to an organisation.")
        })?;
    system.commit().await?;

    let rows: Vec<NewPrice> = request
        .prices
        .into_iter()
        .map(|row| NewPrice {
            provider: row.provider.trim().to_owned(),
            model_prefix: row.model_prefix.trim().to_owned(),
            input_micro_usd_per_mtok: row.input_micro_usd_per_mtok,
            output_micro_usd_per_mtok: row.output_micro_usd_per_mtok,
        })
        .collect();
    let mut tx = state.db().tenant(org_id).await?;
    let stored = model_prices::replace_all(&mut tx, &rows).await?;
    tx.commit().await?;

    common::audit(
        &state,
        org_id,
        None,
        &caller,
        "model_prices.replaced",
        "model_prices",
        None,
        &serde_json::json!({"count": stored.len()}),
    )
    .await?;
    Ok(Json(List {
        data: stored.into_iter().map(PriceView::from).collect(),
        next_cursor: None,
    }))
}
