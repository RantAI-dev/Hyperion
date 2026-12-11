//! One module per resource group. Each owns its paths and returns a router, so a later slice adds
//! a file here instead of editing the handlers in another one.

pub mod admin;
pub mod alert_channels;
pub mod annotation;
pub mod api_keys;
pub mod auth;
pub mod cases;
pub mod common;
pub mod datasets;
pub mod embed_keys;
pub mod feedback;
pub mod gate;
pub mod guard;
pub mod health;
pub mod judge_templates;
pub mod judges;
pub mod me;
pub mod members;
pub mod monitors;
pub mod online_evaluators;
pub mod orgs;
pub mod otlp;
pub mod overview;
pub mod playground;
pub mod prices;
pub mod projects;
pub mod prompt_diff;
pub mod prompts;
pub mod provisioning;
pub mod redaction;
pub mod redteam;
pub mod reports;
pub mod run_data;
pub mod runs;
pub mod schemas;
pub mod scim;
pub mod scores;
pub mod secrets;
pub mod sso;
pub mod suite_import;
pub mod suites;
pub mod target_versions;
pub mod targets;
pub mod trace_exports;
pub mod traces;
pub mod users;
pub mod webhooks;

use axum::Router;

use crate::state::AppState;

/// Every `/v1` route in this slice, merged. The static and fallback routes live in `server`.
pub fn router() -> Router<AppState> {
    Router::new()
        .merge(health::routes())
        .merge(admin::routes())
        .merge(auth::routes())
        .merge(sso::routes())
        .merge(me::routes())
        .merge(orgs::routes())
        .merge(members::routes())
        .merge(projects::routes())
        .merge(api_keys::routes())
        .merge(secrets::routes())
        .merge(embed_keys::routes())
        .merge(provisioning::routes())
        .merge(targets::routes())
        .merge(target_versions::routes())
        .merge(suite_import::routes())
        .merge(suites::routes())
        .merge(cases::routes())
        .merge(datasets::routes())
        .merge(prompts::routes())
        .merge(judges::routes())
        .merge(judge_templates::routes())
        .merge(annotation::routes())
        .merge(monitors::routes())
        .merge(webhooks::routes())
        .merge(alert_channels::routes())
        .merge(playground::routes())
        .merge(runs::routes())
        .merge(gate::routes())
        .merge(guard::routes())
        .merge(reports::routes())
        .merge(otlp::routes())
        .merge(trace_exports::routes())
        .merge(traces::routes())
        .merge(users::routes())
        .merge(scores::routes())
        .merge(feedback::routes())
        .merge(online_evaluators::routes())
        .merge(redteam::routes())
        .merge(overview::routes())
        .merge(schemas::routes())
        .merge(scim::routes())
}
