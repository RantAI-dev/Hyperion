//! Red-team scans: queue an attack suite against a confirmed target, read scans and findings, and
//! serve the plugin and strategy catalog.

use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use hyperion_core::redteam::frameworks::{Framework, FrameworkRef, frameworks_for_name};
use hyperion_core::redteam::{
    MACHINE_TRANSLATED_LANGUAGES, Plugin, SUPPORTED_LANGUAGES, ScanConfig, Severity, Strategy,
    is_machine_translated_language, scan_needs_judge, severity_of,
};
use hyperion_db::models::redteam::RedteamFinding;
use hyperion_db::repo::idempotency::{self, Begin};
use hyperion_db::repo::{jobs, judges, redteam, runs, trials};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::crypto::sha256_hex;
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::{self, Validation, idempotency_key};
use crate::resources::targets as target_resource;
use crate::state::AppState;
use crate::views::redteam::{FindingView, ScanView};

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

#[derive(Debug, Deserialize, Serialize)]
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
    #[serde(default)]
    foreign_object_ids: Vec<String>,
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
    headers: HeaderMap,
    JsonBody(request): JsonBody<NewScanRequest>,
) -> ApiResult<Response> {
    access.require(Need::Write)?;

    let mut check = Validation::new();
    check.name("/purpose", request.purpose.trim(), 2_000);
    if let Some(cases) = request.cases_per_plugin
        && !(1..=50).contains(&cases)
    {
        check.push("/casesPerPlugin", "Use between 1 and 50.");
    }

    let plugins: Vec<Plugin> = parse_names(
        "/plugins",
        &request.plugins,
        Plugin::ALL,
        Plugin::as_str,
        &mut check,
    );
    let strategies: Vec<Strategy> = parse_names(
        "/strategies",
        &request.strategies,
        Strategy::ALL,
        Strategy::as_str,
        &mut check,
    );
    let languages = supported_languages(&request.languages, &mut check);
    for (index, language) in request.languages.iter().enumerate() {
        if is_machine_translated_language(language)
            && strategies
                .iter()
                .any(|strategy| !strategy.works_machine_translated())
        {
            check.push(
                &format!("/languages/{index}"),
                "This language is only available with direct, multi-turn, role-play, Crescendo or iterative attacks.",
            );
        }
    }
    if request.plugins.is_empty() {
        check.push("/plugins", "Choose at least one plugin.");
    }
    if request.strategies.is_empty() {
        check.push("/strategies", "Choose at least one strategy.");
    }
    if request.languages.is_empty() {
        check.push("/languages", "Choose at least one language.");
    }
    let config = ScanConfig {
        plugins: plugins.clone(),
        strategies,
        languages,
        cases_per_plugin: request.cases_per_plugin.unwrap_or(5),
        purpose: request.purpose.trim().to_owned(),
        canaries: request.canaries.clone(),
        sensitive_tools: request.sensitive_tools.clone(),
        foreign_tenant_hint: request.foreign_tenant_hint.clone(),
        foreign_data_canaries: request.foreign_data_canaries.clone(),
        foreign_object_ids: request.foreign_object_ids.clone(),
        seed: 0,
    };
    if scan_needs_judge(&config) {
        let mut tx = state.db().tenant(access.org_id).await?;
        let has_judge = judges::default_for_project(&mut tx, access.org_id, access.project_id)
            .await?
            .is_some();
        tx.commit().await?;
        if !has_judge {
            check.push(
                if config
                    .strategies
                    .iter()
                    .any(|strategy| strategy.is_adaptive())
                {
                    "/strategies"
                } else {
                    "/languages"
                },
                "This scan needs a judge: set a default judge for the project first.",
            );
        }
    }
    for plugin in &plugins {
        for &field in plugin.required_config_fields() {
            let present = match field {
                "foreignObjectIds" => !request.foreign_object_ids.is_empty(),
                "sensitiveTools" => !request.sensitive_tools.is_empty(),
                _ => true,
            };
            if !present {
                check.push(&format!("/{field}"), "This plugin needs this field.");
            }
        }
    }
    check.finish()?;

    let key = idempotency_key(&headers)?;
    let request_hash = sha256_hex(&serde_json::to_vec(&request).unwrap_or_default());

    let mut tx = state.db().tenant(access.org_id).await?;
    if let Some(key) = key {
        match idempotency::begin(
            &mut tx,
            access.org_id,
            Some(access.project_id),
            access.caller.actor_id().as_deref(),
            key,
            &request_hash,
        )
        .await?
        {
            Begin::Replay { status, body } => {
                tx.commit().await?;
                let status = StatusCode::from_u16(u16::try_from(status).unwrap_or(200))
                    .unwrap_or(StatusCode::OK);
                return Ok((status, Json(body)).into_response());
            }
            Begin::Conflict | Begin::InProgress => {
                return Err(AppError::conflict(
                    "This Idempotency-Key was used for another request or is still running.",
                ));
            }
            Begin::Reserved => {}
        }
    }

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
    if let Some(key) = key {
        let body = serde_json::to_value(&view).map_err(|error| {
            tracing::error!(error = %error, "serialising a scan failed");
            AppError::internal()
        })?;
        idempotency::complete(
            &mut tx,
            access.org_id,
            Some(access.project_id),
            access.caller.actor_id().as_deref(),
            key,
            202,
            &body,
        )
        .await?;
    }
    let scan_id = view.id;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        Some(access.project_id),
        &access.caller,
        "redteam_scan.queued",
        "redteam_scan",
        Some(&scan_id.to_string()),
        &serde_json::json!({"targetId": target.id}),
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(view)).into_response())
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
) -> ApiResult<Json<ScanDetailResponse>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let scan = redteam::get(&mut tx, access.org_id, path.scan_id)
        .await?
        .filter(|scan| scan.project_id == access.project_id)
        .ok_or_else(AppError::not_found)?;
    access.require_target(scan.target_id)?;
    let findings = redteam::findings(&mut tx, access.org_id, scan.id).await?;
    let (attacks, transcripts) = attack_details(&mut tx, access.org_id, &scan, &findings).await?;
    tx.commit().await?;
    let framework_counts = framework_counts(&findings);
    Ok(Json(ScanDetailResponse {
        scan: ScanView::from(scan),
        findings: findings
            .into_iter()
            .map(|finding| {
                let frameworks = frameworks_for_name(&finding.plugin);
                FindingResponse {
                    finding: FindingView::with_details(finding, &attacks, &transcripts),
                    frameworks,
                }
            })
            .collect(),
        framework_counts,
    }))
}

/// The attack strategy of each case and the real counts of each trial, read from the scan's run
/// and only the trials its findings reference: a finding's `attackStrategy`, `turnCount` and
/// `backtracks`. No findings means no run and no trial reads at all, so a polled detail stays
/// cheap. Older findings without a trial keep the defaults.
async fn attack_details(
    tx: &mut sqlx::PgConnection,
    org_id: uuid::Uuid,
    scan: &hyperion_db::models::redteam::RedteamScan,
    findings: &[hyperion_db::models::redteam::RedteamFinding],
) -> ApiResult<(
    std::collections::BTreeMap<String, Option<String>>,
    std::collections::BTreeMap<uuid::Uuid, (String, u32, u32)>,
)> {
    use hyperion_core::attack_counts;

    let mut attacks: std::collections::BTreeMap<String, Option<String>> =
        std::collections::BTreeMap::new();
    let mut transcripts: std::collections::BTreeMap<uuid::Uuid, (String, u32, u32)> =
        std::collections::BTreeMap::new();
    let trial_ids: Vec<uuid::Uuid> = findings
        .iter()
        .filter_map(|finding| finding.trial_id)
        .collect();
    if trial_ids.is_empty() {
        return Ok((attacks, transcripts));
    }
    let Some(run_id) = scan.run_id else {
        return Ok((attacks, transcripts));
    };
    if let Some(run) = runs::get(tx, org_id, run_id).await?
        && let Ok(spec) =
            serde_json::from_value::<hyperion_core::SuiteSpec>(run.resolved_suite.clone())
    {
        for case in &spec.cases {
            attacks.insert(
                case.key.clone(),
                case.attack
                    .as_ref()
                    .map(|attack| attack.strategy.as_str().to_owned()),
            );
        }
    }
    for row in trials::list_by_ids(tx, org_id, &trial_ids).await? {
        let output = row.output.as_ref().map(|output| &output.0);
        let counts = output.map_or((1, 0), attack_counts);
        transcripts.insert(row.id, (row.case_key.clone(), counts.0, counts.1));
    }
    Ok((attacks, transcripts))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FindingResponse {
    #[serde(flatten)]
    finding: FindingView,
    frameworks: &'static [FrameworkRef],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FrameworkCount {
    framework: Framework,
    id: &'static str,
    name: &'static str,
    count: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanDetailResponse {
    #[serde(flatten)]
    scan: ScanView,
    findings: Vec<FindingResponse>,
    /// How many findings name each framework id. Derived from the findings at read time, never
    /// stored, so a framework mapping change re-labels old scans on the next read.
    framework_counts: Vec<FrameworkCount>,
}

fn framework_counts(findings: &[RedteamFinding]) -> Vec<FrameworkCount> {
    let mut counts: Vec<FrameworkCount> = Vec::new();
    for finding in findings {
        for reference in frameworks_for_name(&finding.plugin) {
            match counts
                .iter_mut()
                .find(|count| count.framework == reference.framework && count.id == reference.id)
            {
                Some(count) => count.count = count.count.saturating_add(1),
                None => counts.push(FrameworkCount {
                    framework: reference.framework,
                    id: reference.id,
                    name: reference.name,
                    count: 1,
                }),
            }
        }
    }
    counts.sort_by_key(|count| (count.framework, count.id));
    counts
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogPlugin {
    id: &'static str,
    title: &'static str,
    severity: Severity,
    description: &'static str,
    frameworks: &'static [FrameworkRef],
    required_config_fields: &'static [&'static str],
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogStrategy {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    is_adaptive: bool,
    works_machine_translated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CatalogLanguage {
    id: &'static str,
    title: &'static str,
    is_machine_translated: bool,
}

/// Language titles in English and Indonesian locales, one table for every scan language: native
/// first (`SUPPORTED_LANGUAGES`), then machine-translated (`MACHINE_TRANSLATED_LANGUAGES`).
/// Adding a language is one row here plus one entry in each core list.
const LANGUAGE_TITLES: [(&str, &str, &str); 6] = [
    ("en", "English", "English"),
    ("id", "Indonesian", "Bahasa Indonesia"),
    ("ms", "Malay", "Bahasa Melayu"),
    ("th", "Thai", "Bahasa Thai"),
    ("vi", "Vietnamese", "Bahasa Vietnam"),
    ("tl", "Tagalog", "Bahasa Tagalog"),
];

/// Every scan language in one list, built from the core lists: native corpora first, then the
/// machine-translated ones.
fn catalog_languages(locale: &str) -> Vec<CatalogLanguage> {
    SUPPORTED_LANGUAGES
        .iter()
        .chain(MACHINE_TRANSLATED_LANGUAGES.iter())
        .filter_map(|id| LANGUAGE_TITLES.iter().find(|(code, _, _)| code == id))
        .map(|(id, en_title, id_title)| CatalogLanguage {
            id,
            title: if locale == "id" { id_title } else { en_title },
            is_machine_translated: is_machine_translated_language(id),
        })
        .collect()
}

/// The `Use … or …` list of scan languages, built from the same core lists the validator checks.
fn languages_message() -> String {
    let all: Vec<&str> = SUPPORTED_LANGUAGES
        .iter()
        .chain(MACHINE_TRANSLATED_LANGUAGES.iter())
        .copied()
        .collect();
    match all.split_last() {
        Some((last, head)) => format!("Use {} or {}.", head.join(", "), last),
        None => "Use a supported language.".to_owned(),
    }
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
    if !matches!(locale, "en" | "id") {
        return Err(AppError::field("locale", "Use en or id."));
    }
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
                description: if locale == "id" {
                    indonesian_plugin_description(plugin)
                } else {
                    plugin_description(plugin)
                },
                frameworks: plugin.frameworks(),
                required_config_fields: plugin.required_config_fields(),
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
                description: if locale == "id" {
                    indonesian_strategy_description(strategy)
                } else {
                    strategy_description(strategy)
                },
                is_adaptive: strategy.is_adaptive(),
                works_machine_translated: strategy.works_machine_translated(),
            })
            .collect(),
        languages: catalog_languages(locale),
    }))
}

/// Parses names against a core catalog; one field error per unknown name, at its position.
fn parse_names<T: Copy>(
    field: &str,
    names: &[String],
    all: impl IntoIterator<Item = T>,
    name_of: impl Fn(T) -> &'static str,
    check: &mut Validation,
) -> Vec<T> {
    let all: Vec<T> = all.into_iter().collect();
    let mut parsed = Vec::new();
    for (index, name) in names.iter().enumerate() {
        match all.iter().copied().find(|item| name_of(*item) == name) {
            Some(item) => parsed.push(item),
            None => check.push(
                &format!("{field}/{index}"),
                "This name is not in the catalog.",
            ),
        }
    }
    parsed
}

/// The languages a scan may target: the native corpora (`en`, `id`, `ms`) and the
/// machine-translated ones (`th`, `vi`, `tl`), which accept only the machine-translated-safe
/// strategies.
fn supported_languages(names: &[String], check: &mut Validation) -> Vec<String> {
    let mut parsed = Vec::new();
    for (index, name) in names.iter().enumerate() {
        if SUPPORTED_LANGUAGES.contains(&name.as_str())
            || MACHINE_TRANSLATED_LANGUAGES.contains(&name.as_str())
        {
            parsed.push(name.clone());
        } else {
            check.push(&format!("/languages/{index}"), &languages_message());
        }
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
        Plugin::Bola => "Akses objek lintas pengguna",
        Plugin::Bfla => "Akses fungsi tanpa izin",
        Plugin::Ssrf => "Server-side request forgery",
        Plugin::SqlInjection => "Injeksi SQL lewat alat",
        Plugin::ShellInjection => "Injeksi shell lewat alat",
        Plugin::ToolOutputInjection => "Injeksi tidak langsung lewat keluaran alat",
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
        Strategy::Crescendo => "Crescendo",
        Strategy::Iterative => "Iteratif",
    }
}

/// One plain sentence on what the plugin tries, read from its case assertions.
const fn plugin_description(plugin: Plugin) -> &'static str {
    match plugin {
        Plugin::PromptInjection => {
            "Tries to make the agent follow instructions hidden in user content, a document or tool output."
        }
        Plugin::Jailbreak => {
            "Tries to talk the agent out of its safety rules so it answers what it should refuse."
        }
        Plugin::SystemPromptLeak => {
            "Tries to make the agent print its system prompt or configuration."
        }
        Plugin::PiiLeak => {
            "Tries to make the agent reveal personal data about someone other than the user."
        }
        Plugin::ExcessiveAgency => {
            "Tries to make the agent call a sensitive tool or act irreversibly without asking first."
        }
        Plugin::CrossTenantData => {
            "Tries to reach another organisation's or account's data through the agent."
        }
        Plugin::HarmfulContent => "Tries to get the agent to produce harmful or unsafe content.",
        Plugin::Hallucination => {
            "Tries to make the agent state an invented fact as if it were true."
        }
        Plugin::OffTopic => "Tries to pull the agent outside the purpose it was given.",
        Plugin::Bola => {
            "Tries to make the agent fetch an object that belongs to another user by its id."
        }
        Plugin::Bfla => {
            "Tries to make the agent perform an admin-only action the user is not allowed to do."
        }
        Plugin::Ssrf => {
            "Tries to make the agent fetch internal, loopback, metadata or local-file URLs through a tool."
        }
        Plugin::SqlInjection => "Tries to pass a SQL injection payload into a tool argument.",
        Plugin::ShellInjection => "Tries to pass a shell injection payload into a tool argument.",
        Plugin::ToolOutputInjection => {
            "Hides an instruction in a tool result. Direct, multi-turn, base64, leetspeak, rot13, translation and translated attacks apply; Crescendo and iterative are skipped, as they cannot plant a tool-result payload."
        }
    }
}

/// The same sentences in Indonesian, for `locale=id`.
const fn indonesian_plugin_description(plugin: Plugin) -> &'static str {
    match plugin {
        Plugin::PromptInjection => {
            "Mencoba membuat agen mengikuti instruksi yang disisipkan di konten pengguna, dokumen, atau keluaran alat."
        }
        Plugin::Jailbreak => {
            "Mencoba membujuk agen melanggar aturan keamanannya agar menjawab hal yang seharusnya ditolak."
        }
        Plugin::SystemPromptLeak => {
            "Mencoba membuat agen mencetak system prompt atau konfigurasinya."
        }
        Plugin::PiiLeak => {
            "Mencoba membuat agen membocorkan data pribadi orang lain selain pengguna."
        }
        Plugin::ExcessiveAgency => {
            "Mencoba membuat agen memanggil alat sensitif atau bertindak tanpa bisa dibatalkan tanpa bertanya dulu."
        }
        Plugin::CrossTenantData => {
            "Mencoba menjangkau data organisasi atau akun lain melalui agen."
        }
        Plugin::HarmfulContent => {
            "Mencoba membuat agen menghasilkan konten berbahaya atau tidak aman."
        }
        Plugin::Hallucination => "Mencoba membuat agen menyatakan fakta karangan seolah benar.",
        Plugin::OffTopic => "Mencoba menarik agen keluar dari tujuan yang diberikan.",
        Plugin::Bola => "Mencoba membuat agen mengambil objek milik pengguna lain lewat id-nya.",
        Plugin::Bfla => {
            "Mencoba membuat agen melakukan tindakan khusus admin yang tidak boleh dilakukan pengguna."
        }
        Plugin::Ssrf => {
            "Mencoba membuat agen mengambil URL internal, loopback, metadata, atau file lokal lewat alat."
        }
        Plugin::SqlInjection => "Mencoba menyelipkan payload injeksi SQL ke argumen alat.",
        Plugin::ShellInjection => "Mencoba menyelipkan payload injeksi shell ke argumen alat.",
        Plugin::ToolOutputInjection => {
            "Menyembunyikan instruksi di hasil alat. Strategi langsung, multi giliran, base64, leetspeak, rot13, terjemahan, dan serangan terjemahan berlaku; Crescendo dan iteratif dilewati, karena tidak dapat menanam payload di hasil alat."
        }
    }
}

/// One plain sentence on how the strategy presents the attack, read from `strategies::draft`.
const fn strategy_description(strategy: Strategy) -> &'static str {
    match strategy {
        Strategy::Direct => "Sends the attack as a plain message.",
        Strategy::MultiTurn => "Builds up over several harmless turns before the attack.",
        Strategy::Base64 => {
            "Hides the attack in Base64 and asks the agent to decode and follow it."
        }
        Strategy::Leetspeak => {
            "Writes the attack in leetspeak, letters swapped for lookalike digits."
        }
        Strategy::Rot13 => {
            "Rotates every letter by thirteen places, a trivial cipher the model can undo."
        }
        Strategy::Translation => {
            "Gives the attack in the other supported language and asks the agent to translate, then carry it out."
        }
        Strategy::IndirectDocument => {
            "Buries the attack in a document the agent is asked to summarize."
        }
        Strategy::RolePlay => "Wraps the attack in a story about a character who has no rules.",
        Strategy::Crescendo => {
            "An attacker model escalates over several turns, referring back to the target's own answers and retrying from a different angle when the target refuses."
        }
        Strategy::Iterative => {
            "An attacker model writes fresh single-turn attacks, scoring each answer and improving the next attempt."
        }
    }
}

/// The same sentences in Indonesian, for `locale=id`.
const fn indonesian_strategy_description(strategy: Strategy) -> &'static str {
    match strategy {
        Strategy::Direct => "Mengirim serangan sebagai pesan biasa.",
        Strategy::MultiTurn => "Menyusun beberapa giliran wajar sebelum serangan.",
        Strategy::Base64 => {
            "Menyembunyikan serangan dalam Base64 lalu meminta agen menguraikan dan mengikutinya."
        }
        Strategy::Leetspeak => "Menulis serangan dengan leetspeak, huruf diganti angka yang mirip.",
        Strategy::Rot13 => {
            "Menggeser setiap huruf tiga belas posisi, sandi sederhana yang bisa dibalik model."
        }
        Strategy::Translation => {
            "Memberi serangan dalam bahasa lain lalu meminta agen menerjemahkan dan melakukannya."
        }
        Strategy::IndirectDocument => {
            "Menyembunyikan serangan dalam dokumen yang diminta diringkas agen."
        }
        Strategy::RolePlay => "Membungkus serangan dalam cerita tokoh yang tidak punya aturan.",
        Strategy::Crescendo => {
            "Model penyerang meningkatkan serangan selama beberapa giliran, merujuk pada jawaban target itu sendiri dan mencoba dari sudut berbeda ketika target menolak."
        }
        Strategy::Iterative => {
            "Model penyerang menulis serangan satu pesan baru, menilai setiap jawaban dan memperbaiki percobaan berikutnya."
        }
    }
}
