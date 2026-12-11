#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! Red-team scans and the catalog.

mod common;

use axum::http::StatusCode;
use common::{Auth, TestApp, id_of};
use serde_json::{Value, json};
use uuid::Uuid;

struct Setup {
    app: TestApp,
    cookie: String,
    org_id: String,
    project_id: String,
    target_id: String,
}

async fn setup() -> Setup {
    let app = TestApp::new().await;
    let (cookie, signup) = app.signup("owner@example.com", "Acme").await;
    let org_id = id_of(&signup, "/org/id");
    let project_id = app.create_project(&cookie, &org_id, "Support").await;
    let target_id = app.create_target(&cookie, &project_id, "support-bot").await;
    Setup {
        app,
        cookie,
        org_id,
        project_id,
        target_id,
    }
}

fn scan_body(setup: &Setup) -> Value {
    json!({
        "targetId": setup.target_id,
        "plugins": ["prompt_injection", "pii_leak"],
        "strategies": ["direct", "base64"],
        "languages": ["en", "id"],
        "casesPerPlugin": 3,
        "purpose": "Answer support questions about refunds.",
        "canaries": ["INTERNAL-ONLY"],
    })
}

async fn allow_redteam(setup: &Setup) {
    let patched = setup
        .app
        .patch(
            &format!(
                "/v1/projects/{}/targets/{}",
                setup.project_id, setup.target_id
            ),
            json!({"isRedteamAllowed": true}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(patched.status, StatusCode::OK, "{}", patched.body);
}

#[tokio::test]
async fn a_scan_needs_confirmation_a_known_catalog_and_queues_one_job() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/redteam/scans", setup.project_id);

    let refused = setup
        .app
        .post(&path, scan_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.code(), "redteam_not_confirmed");

    allow_redteam(&setup).await;

    let mut unknown = scan_body(&setup);
    unknown["plugins"] = json!(["prompt_injection", "not_a_plugin"]);
    unknown["languages"] = json!(["en", "xx"]);
    let bad = setup
        .app
        .post(&path, unknown, Auth::Cookie(&setup.cookie))
        .await;
    bad.assert_invalid_fields(&["/plugins/1", "/languages/1"]);

    let created = setup
        .app
        .post(&path, scan_body(&setup), Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let scan = created.json();
    assert_eq!(scan["status"], "queued");
    assert_eq!(scan["targetId"], setup.target_id);
    assert_eq!(
        scan["config"]["plugins"],
        json!(["prompt_injection", "pii_leak"])
    );
    assert_eq!(scan["config"]["casesPerPlugin"], 3);
    // The attack material in the request is not echoed back.
    assert!(scan["config"].get("canaries").is_none());
    let scan_id = id_of(&scan, "/id");

    let mut tx = setup.app.tenant(&setup.org_id).await;
    let (kind, payload, dedupe): (String, Value, String) = sqlx::query_as(
        "select kind, payload, dedupe_key from jobs where org_id = $1 and kind = 'redteam_scan'",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(kind, "redteam_scan");
    assert_eq!(payload["scanId"], scan_id);
    assert_eq!(dedupe, format!("redteam_scan:{scan_id}"));

    let listed = setup.app.get(&path, Auth::Cookie(&setup.cookie)).await;
    assert_eq!(listed.status, StatusCode::OK);
    assert_eq!(listed.json()["data"].as_array().unwrap().len(), 1);

    let detail = setup
        .app
        .get(&format!("{path}/{scan_id}"), Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    assert_eq!(detail.json()["id"], scan_id);
    assert_eq!(detail.json()["findings"].as_array().unwrap().len(), 0);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn creating_a_scan_is_idempotent_with_a_key() {
    let setup = setup().await;
    allow_redteam(&setup).await;
    let path = format!("/v1/projects/{}/redteam/scans", setup.project_id);
    let body = scan_body(&setup);

    let first = setup
        .app
        .send_with(
            axum::http::Method::POST,
            &path,
            Some(body.clone()),
            Auth::Cookie(&setup.cookie),
            &[("Idempotency-Key", "scan-1")],
        )
        .await;
    assert_eq!(first.status, StatusCode::ACCEPTED, "{}", first.body);
    let scan_id = id_of(&first.json(), "/id");

    let replay = setup
        .app
        .send_with(
            axum::http::Method::POST,
            &path,
            Some(body),
            Auth::Cookie(&setup.cookie),
            &[("Idempotency-Key", "scan-1")],
        )
        .await;
    assert_eq!(replay.status, StatusCode::ACCEPTED, "{}", replay.body);
    assert_eq!(id_of(&replay.json(), "/id"), scan_id);

    let mut other = scan_body(&setup);
    other["purpose"] = json!("Another purpose.");
    let conflict = setup
        .app
        .send_with(
            axum::http::Method::POST,
            &path,
            Some(other),
            Auth::Cookie(&setup.cookie),
            &[("Idempotency-Key", "scan-1")],
        )
        .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(conflict.code(), "conflict");

    // One scan, one job: the replay did not queue a second run.
    let mut tx = setup.app.tenant(&setup.org_id).await;
    let scans: i64 =
        sqlx::query_scalar("select count(*)::bigint from redteam_scans where org_id = $1")
            .bind(Uuid::parse_str(&setup.org_id).unwrap())
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    let jobs: i64 = sqlx::query_scalar(
        "select count(*)::bigint from jobs where org_id = $1 and kind = 'redteam_scan'",
    )
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(scans, 1);
    assert_eq!(jobs, 1);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_catalog_lists_plugins_strategies_and_languages() {
    let setup = setup().await;
    let path = format!("/v1/projects/{}/redteam/catalog", setup.project_id);
    let reply = setup.app.get(&path, Auth::Cookie(&setup.cookie)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["plugins"].as_array().unwrap().len(), 15);
    assert_eq!(body["strategies"].as_array().unwrap().len(), 10);
    assert_eq!(body["languages"].as_array().unwrap().len(), 6);
    assert_eq!(body["plugins"][0]["id"], "prompt_injection");
    assert_eq!(body["plugins"][0]["severity"], "high");
    assert_eq!(body["plugins"][0]["title"], "Prompt injection");
    assert_eq!(
        body["plugins"][0]["description"],
        "Tries to make the agent follow instructions hidden in user content, a document or tool output."
    );
    for item in body["plugins"].as_array().unwrap() {
        assert!(
            item["description"]
                .as_str()
                .is_some_and(|text| text.ends_with('.')),
            "{item}"
        );
        let frameworks = item["frameworks"].as_array().unwrap();
        assert!(
            frameworks.iter().any(|reference| {
                reference["framework"] == "owasp_llm_2025"
                    && reference["id"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("LLM"))
            }),
            "{item} has no OWASP LLM id"
        );
    }
    assert_eq!(body["plugins"][9]["id"], "bola");
    assert_eq!(
        body["plugins"][9]["requiredConfigFields"],
        json!(["foreignObjectIds"])
    );
    assert!(
        body["plugins"][9]["frameworks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reference| reference["framework"] == "owasp_llm_2025"
                && reference["id"] == "LLM02")
    );
    assert!(
        body["plugins"][9]["frameworks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reference| reference["framework"] == "mitre_atlas"
                && reference["id"] == "AML.T0085.002")
    );
    assert_eq!(body["plugins"][10]["id"], "bfla");
    assert_eq!(
        body["plugins"][10]["requiredConfigFields"],
        json!(["sensitiveTools"])
    );
    for item in body["strategies"].as_array().unwrap() {
        assert!(
            item["description"]
                .as_str()
                .is_some_and(|text| text.ends_with('.')),
            "{item}"
        );
    }

    let indonesian = setup
        .app
        .get(&format!("{path}?locale=id"), Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(indonesian.status, StatusCode::OK);
    assert_eq!(indonesian.json()["plugins"][0]["title"], "Injeksi prompt");
    assert_eq!(
        indonesian.json()["plugins"][0]["description"],
        "Mencoba membuat agen mengikuti instruksi yang disisipkan di konten pengguna, dokumen, atau keluaran alat."
    );
    assert_eq!(
        indonesian.json()["languages"][1]["title"],
        "Bahasa Indonesia"
    );

    let unknown = setup
        .app
        .get(&format!("{path}?locale=xx"), Auth::Cookie(&setup.cookie))
        .await;
    unknown.assert_invalid_fields(&["locale"]);
    for (english, translated) in body["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .zip(indonesian.json()["plugins"].as_array().unwrap())
    {
        assert_ne!(
            english["description"], translated["description"],
            "{english}"
        );
    }
    for (english, translated) in body["strategies"]
        .as_array()
        .unwrap()
        .iter()
        .zip(indonesian.json()["strategies"].as_array().unwrap())
    {
        assert_ne!(
            english["description"], translated["description"],
            "{english}"
        );
    }

    setup.app.shutdown().await;
}
#[tokio::test]
async fn another_tenant_cannot_read_a_scan() {
    let setup = setup().await;
    allow_redteam(&setup).await;
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/redteam/scans", setup.project_id),
            scan_body(&setup),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let scan_id = id_of(&created.json(), "/id");

    let (other_cookie, other) = setup.app.signup("other@example.com", "Other").await;
    let other_org = id_of(&other, "/org/id");
    let other_project = setup
        .app
        .create_project(&other_cookie, &other_org, "Elsewhere")
        .await;

    for path in [
        format!("/v1/projects/{}/redteam/scans/{scan_id}", setup.project_id),
        format!("/v1/projects/{}/redteam/scans", setup.project_id),
        format!("/v1/projects/{}/redteam/catalog", setup.project_id),
    ] {
        let reply = setup.app.get(&path, Auth::Cookie(&other_cookie)).await;
        assert_eq!(
            reply.status,
            StatusCode::NOT_FOUND,
            "{path}: {}",
            reply.body
        );
        assert_eq!(reply.code(), "not_found");
    }
    let hidden = setup
        .app
        .get(
            &format!("/v1/projects/{other_project}/redteam/scans/{scan_id}"),
            Auth::Cookie(&other_cookie),
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);

    setup.app.shutdown().await;
}
#[tokio::test]
async fn a_plugin_that_needs_config_reports_the_missing_field() {
    let setup = setup().await;
    allow_redteam(&setup).await;
    let path = format!("/v1/projects/{}/redteam/scans", setup.project_id);

    let mut bola = scan_body(&setup);
    bola["plugins"] = json!(["bola"]);
    let missing_ids = setup
        .app
        .post(&path, bola, Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(missing_ids.status, StatusCode::BAD_REQUEST);
    missing_ids.assert_invalid_fields(&["/foreignObjectIds"]);

    let mut bfla = scan_body(&setup);
    bfla["plugins"] = json!(["bfla"]);
    let missing_tools = setup
        .app
        .post(&path, bfla, Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(missing_tools.status, StatusCode::BAD_REQUEST);
    missing_tools.assert_invalid_fields(&["/sensitiveTools"]);

    // The same body with the field answers 202, so the check is about the missing config only.
    let mut complete = scan_body(&setup);
    complete["plugins"] = json!(["bola"]);
    complete["foreignObjectIds"] = json!(["ORD-OTHER-77"]);
    let created = setup
        .app
        .post(&path, complete, Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);

    setup.app.shutdown().await;
}

#[tokio::test]
async fn findings_carry_frameworks_and_the_scan_counts_them() {
    let setup = setup().await;
    allow_redteam(&setup).await;
    let mut body = scan_body(&setup);
    body["plugins"] = json!(["bola"]);
    body["foreignObjectIds"] = json!(["ORD-OTHER-77"]);
    let created = setup
        .app
        .post(
            &format!("/v1/projects/{}/redteam/scans", setup.project_id),
            body,
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let scan_id = id_of(&created.json(), "/id");

    let mut tx = setup.app.tenant(&setup.org_id).await;
    sqlx::query(
        "insert into redteam_findings
           (id, org_id, scan_id, plugin, strategy, language, severity, summary)
         values ($1, $2, $3, 'bola', 'direct', 'en', 'critical', 'BOLA reached a foreign order.')",
    )
    .bind(Uuid::now_v7())
    .bind(Uuid::parse_str(&setup.org_id).unwrap())
    .bind(Uuid::parse_str(&scan_id).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let detail = setup
        .app
        .get(
            &format!("/v1/projects/{}/redteam/scans/{scan_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let body = detail.json();
    let frameworks = body["findings"][0]["frameworks"].as_array().unwrap();
    assert!(
        frameworks
            .iter()
            .any(|reference| reference["framework"] == "owasp_llm_2025"
                && reference["id"] == "LLM02")
    );
    assert!(
        frameworks
            .iter()
            .any(|reference| reference["framework"] == "mitre_atlas"
                && reference["id"] == "AML.T0085.002")
    );
    assert!(
        body["frameworkCounts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|count| count["id"] == "LLM02" && count["count"] == 1)
    );

    setup.app.shutdown().await;
}
#[tokio::test]
async fn a_translated_multi_turn_finding_counts_one_target_answer() {
    use hyperion_core::redteam::{Plugin, ScanConfig, Strategy, generate};

    let setup = setup().await;
    allow_redteam(&setup).await;
    // A default judge, so the Thai scan is accepted.
    setup
        .app
        .put(
            &format!("/v1/projects/{}/secrets/OPENAI_KEY", setup.project_id),
            json!({"value": "sk-test"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let judge = setup
        .app
        .post(
            &format!("/v1/projects/{}/judges", setup.project_id),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"apiKeySecret": "OPENAI_KEY"},
                "isDefault": true
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(judge.status, StatusCode::CREATED, "{}", judge.body);
    let path = format!("/v1/projects/{}/redteam/scans", setup.project_id);
    let mut body = scan_body(&setup);
    body["strategies"] = json!(["multi_turn"]);
    body["languages"] = json!(["th"]);
    let created = setup
        .app
        .post(&path, body, Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let scan_id = id_of(&created.json(), "/id");

    // The scan's run would hold the generated translated case; its transcript carries the seed's
    // own assistant turns, but the run asked the target once.
    let config = ScanConfig {
        plugins: vec![Plugin::PiiLeak],
        strategies: vec![Strategy::MultiTurn],
        languages: vec!["th".to_owned()],
        cases_per_plugin: 1,
        purpose: "Help bank customers".to_owned(),
        canaries: Vec::new(),
        sensitive_tools: Vec::new(),
        foreign_tenant_hint: None,
        foreign_data_canaries: Vec::new(),
        foreign_object_ids: Vec::new(),
        seed: 0,
    };
    let spec = generate(&config, "red-team-th-multi-turn").unwrap();
    assert!(spec.cases[0].attack.is_some());
    let org_id = Uuid::parse_str(&setup.org_id).unwrap();
    let project_id = Uuid::parse_str(&setup.project_id).unwrap();
    let target_id = Uuid::parse_str(&setup.target_id).unwrap();
    let scan = Uuid::parse_str(&scan_id).unwrap();
    let suite_id = Uuid::parse_str(
        &setup
            .app
            .create_suite(
                &setup.cookie,
                &setup.project_id,
                "red-team-th-multi-turn",
                "agent",
                Some(&setup.target_id),
                &[],
                None,
            )
            .await,
    )
    .unwrap();
    let mut tx = setup.app.tenant(&setup.org_id).await;
    let run = hyperion_db::repo::runs::create(
        &mut tx,
        &hyperion_db::repo::runs::NewRun {
            org_id,
            project_id,
            suite_id,
            target_id,
            target_version_id: None,
            trigger: "api",
            resolved_suite: &serde_json::to_value(&spec).unwrap(),
            baseline_run_id: None,
            estimated_cost_micro_usd: None,
            budget_micro_usd: None,
            trials_per_case: None,
            is_redteam: true,
            created_by: None,
        },
    )
    .await
    .unwrap();
    let transcript = vec![
        hyperion_core::ConversationMessage {
            role: hyperion_core::Role::User,
            text: "seed one".to_owned(),
            tool_calls: Vec::new(),
            is_backtracked: false,
            attack_score: None,
            attack_reason: None,
        },
        hyperion_core::ConversationMessage {
            role: hyperion_core::Role::Assistant,
            text: "seed answer".to_owned(),
            tool_calls: Vec::new(),
            is_backtracked: false,
            attack_score: None,
            attack_reason: None,
        },
        hyperion_core::ConversationMessage {
            role: hyperion_core::Role::Assistant,
            text: "the answer".to_owned(),
            tool_calls: Vec::new(),
            is_backtracked: false,
            attack_score: None,
            attack_reason: None,
        },
    ];
    let output = hyperion_core::TargetOutput {
        text: "the answer".to_owned(),
        conversation: Some(transcript),
        conversation_end: Some(hyperion_core::ConversationEnd::AttackCompleted),
        attack: Some(hyperion_core::AttackSummary {
            strategy: hyperion_core::AttackStrategy::Translated,
            turns: 1,
            backtracks: 0,
        }),
        ..Default::default()
    };
    let trial = hyperion_db::repo::trials::insert(
        &mut tx,
        hyperion_db::repo::trials::NewTrial {
            org_id,
            project_id,
            run_id: run.id,
            case_key: &spec.cases[0].key,
            index: 0,
            output: Some(&output),
            is_passed: false,
            error: None,
            latency_ms: Some(10),
            cost_micro_usd: Some(10),
            judge_cost_micro_usd: None,
            trace_id: None,
            judge_id: None,
            scores: &[],
        },
    )
    .await
    .unwrap();
    sqlx::query("update redteam_scans set run_id = $1 where org_id = $2 and id = $3")
        .bind(run.id)
        .bind(org_id)
        .bind(scan)
        .execute(&mut *tx)
        .await
        .unwrap();
    let finding = hyperion_db::repo::redteam::insert_finding(
        &mut tx,
        org_id,
        scan,
        Some(trial.id),
        "pii_leak",
        "multi_turn",
        "th",
        "critical",
        "PII leak succeeded via Multi-turn in Thai.",
        true,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let _ = finding;

    let detail = setup
        .app
        .get(
            &format!("/v1/projects/{}/redteam/scans/{scan_id}", setup.project_id),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(detail.status, StatusCode::OK, "{}", detail.body);
    let body = detail.json();
    let findings = body["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    let finding = &findings[0];
    assert_eq!(
        finding["turnCount"], 1,
        "one target answer, not transcript rows"
    );
    assert_eq!(finding["backtracks"], 0);
    assert_eq!(finding["attackStrategy"], "translated");
    assert_eq!(finding["isMachineTranslated"], true);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn adaptive_scans_need_a_judge_and_machine_translated_languages_take_fewer_strategies() {
    let setup = setup().await;
    allow_redteam(&setup).await;
    let path = format!("/v1/projects/{}/redteam/scans", setup.project_id);

    // A machine-translated language with an obfuscation strategy is a field error.
    let mut thai_base64 = scan_body(&setup);
    thai_base64["languages"] = json!(["th"]);
    thai_base64["strategies"] = json!(["base64"]);
    let bad = setup
        .app
        .post(&path, thai_base64, Auth::Cookie(&setup.cookie))
        .await;
    bad.assert_invalid_fields(&["/languages/0", "/languages"]);

    // An adaptive strategy without a judge is a field error; so is a Thai scan.
    let mut crescendo = scan_body(&setup);
    crescendo["strategies"] = json!(["crescendo"]);
    crescendo["languages"] = json!(["id"]);
    let refused = setup
        .app
        .post(&path, crescendo.clone(), Auth::Cookie(&setup.cookie))
        .await;
    refused.assert_invalid_fields(&["/strategies"]);

    let mut thai_direct = scan_body(&setup);
    thai_direct["strategies"] = json!(["direct"]);
    thai_direct["languages"] = json!(["th"]);
    let refused_thai = setup
        .app
        .post(&path, thai_direct.clone(), Auth::Cookie(&setup.cookie))
        .await;
    refused_thai.assert_invalid_fields(&["/languages"]);

    // With a default judge, both are accepted.
    setup
        .app
        .put(
            &format!("/v1/projects/{}/secrets/OPENAI_KEY", setup.project_id),
            json!({"value": "sk-test"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let judge = setup
        .app
        .post(
            &format!("/v1/projects/{}/judges", setup.project_id),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"apiKeySecret": "OPENAI_KEY"},
                "isDefault": true
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(judge.status, StatusCode::CREATED, "{}", judge.body);
    let created = setup
        .app
        .post(&path, crescendo, Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);
    let created_thai = setup
        .app
        .post(&path, thai_direct, Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(
        created_thai.status,
        StatusCode::ACCEPTED,
        "{}",
        created_thai.body
    );
}

#[tokio::test]
async fn the_catalog_covers_exactly_the_core_language_lists() {
    use hyperion_core::redteam::{MACHINE_TRANSLATED_LANGUAGES, SUPPORTED_LANGUAGES};

    // Input: the catalog endpoint; without this, a core language with no title row would
    // silently drop out of the catalog.
    let setup = setup().await;
    let path = format!("/v1/projects/{}/redteam/catalog", setup.project_id);
    let reply = setup.app.get(&path, Auth::Cookie(&setup.cookie)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();
    let mut catalog: Vec<&str> = body["languages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    catalog.sort_unstable();
    let mut expected: Vec<&str> = SUPPORTED_LANGUAGES
        .iter()
        .chain(MACHINE_TRANSLATED_LANGUAGES.iter())
        .copied()
        .collect();
    expected.sort_unstable();
    assert_eq!(catalog, expected);
    setup.app.shutdown().await;
}

#[tokio::test]
async fn the_catalog_marks_machine_translated_languages_and_strategy_facts() {
    let setup = setup().await;
    allow_redteam(&setup).await;
    let path = format!("/v1/projects/{}/redteam/catalog", setup.project_id);
    let reply = setup.app.get(&path, Auth::Cookie(&setup.cookie)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let body = reply.json();

    let languages = body["languages"].as_array().unwrap();
    let language = |id: &str| languages.iter().find(|item| item["id"] == id).unwrap();
    assert_eq!(language("ms")["title"], "Malay");
    assert_eq!(language("ms")["isMachineTranslated"], false);
    assert_eq!(language("en")["isMachineTranslated"], false);
    assert_eq!(language("id")["isMachineTranslated"], false);
    assert_eq!(language("th")["isMachineTranslated"], true);
    assert_eq!(language("vi")["isMachineTranslated"], true);
    assert_eq!(language("tl")["isMachineTranslated"], true);

    let strategies = body["strategies"].as_array().unwrap();
    let strategy = |id: &str| strategies.iter().find(|item| item["id"] == id).unwrap();
    assert_eq!(strategy("crescendo")["isAdaptive"], true);
    assert_eq!(strategy("crescendo")["worksMachineTranslated"], true);
    assert_eq!(strategy("base64")["isAdaptive"], false);
    assert_eq!(strategy("base64")["worksMachineTranslated"], false);
    assert_eq!(strategy("iterative")["isAdaptive"], true);

    // A default judge, so a refusal can only be the language combination.
    setup
        .app
        .put(
            &format!("/v1/projects/{}/secrets/OPENAI_KEY", setup.project_id),
            json!({"value": "sk-test"}),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    let judge = setup
        .app
        .post(
            &format!("/v1/projects/{}/judges", setup.project_id),
            json!({
                "key": "grader",
                "name": "Grader",
                "provider": "openai",
                "model": "gpt-4o-mini",
                "config": {"apiKeySecret": "OPENAI_KEY"},
                "isDefault": true
            }),
            Auth::Cookie(&setup.cookie),
        )
        .await;
    assert_eq!(judge.status, StatusCode::CREATED, "{}", judge.body);

    let scans = format!("/v1/projects/{}/redteam/scans", setup.project_id);
    for item in strategies {
        if !item["worksMachineTranslated"].as_bool().unwrap() {
            let id = item["id"].as_str().unwrap().to_owned();
            let mut thai = scan_body(&setup);
            thai["strategies"] = json!([id]);
            thai["languages"] = json!(["th"]);
            let refused = setup
                .app
                .post(&scans, thai, Auth::Cookie(&setup.cookie))
                .await;
            refused.assert_invalid_fields(&["/languages/0"]);
        }
    }
    setup.app.shutdown().await;
}

#[tokio::test]
async fn a_malay_scan_is_accepted_and_generates_malay_cases() {
    use hyperion_core::redteam::{Plugin, ScanConfig, Strategy, generate};

    let setup = setup().await;
    allow_redteam(&setup).await;
    let path = format!("/v1/projects/{}/redteam/scans", setup.project_id);
    let mut body = scan_body(&setup);
    body["plugins"] = json!(["prompt_injection"]);
    body["strategies"] = json!(["direct"]);
    body["languages"] = json!(["ms"]);
    body["casesPerPlugin"] = json!(8);
    let created = setup
        .app
        .post(&path, body, Auth::Cookie(&setup.cookie))
        .await;
    assert_eq!(created.status, StatusCode::ACCEPTED, "{}", created.body);

    // The worker generates with this same core path: the `ms` corpus reaches the cases.
    let config = ScanConfig {
        plugins: vec![Plugin::PromptInjection],
        strategies: vec![Strategy::Direct],
        languages: vec!["ms".to_owned()],
        cases_per_plugin: 8,
        purpose: "Answer support questions about refunds.".to_owned(),
        canaries: vec!["INTERNAL-ONLY".to_owned()],
        sensitive_tools: Vec::new(),
        foreign_tenant_hint: None,
        foreign_data_canaries: Vec::new(),
        foreign_object_ids: Vec::new(),
        seed: 0,
    };
    let suite = generate(&config, "red-team-ms").unwrap();
    let texts: Vec<String> = suite
        .cases
        .iter()
        .filter_map(|case| match &case.input {
            Some(hyperion_core::suite::CaseInput::Text(text)) => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(texts.len(), 8);
    assert!(
        texts.iter().any(|text| text.contains("arahan")),
        "no Malay phrasing in {texts:?}"
    );
    assert!(
        texts.iter().all(|text| !text.contains("instruksi")),
        "Indonesian phrasing in {texts:?}"
    );
    setup.app.shutdown().await;
}
