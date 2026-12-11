#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! The `hyperion mcp` binary end to end: spawned with a key, speaking MCP over standard input
//! and output — `initialize`, the initialized notification, `tools/list` — then closed.
use std::collections::BTreeSet;
use std::process::Stdio;
use std::time::Duration;

use hyperion_api::ApiConfig;
use hyperion_cli::serve;
use hyperion_db::testing::TestDb;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

fn api_config() -> ApiConfig {
    ApiConfig {
        database_url: String::new(),
        listen: "127.0.0.1:0".parse().unwrap(),
        public_url: None,
        encryption_key: vec![7_u8; 32],
        open_signup: true,
        trust_proxy: false,
        cookie_secure: false,
        web_dir: None,
        embed_dir: None,
        max_body_bytes: 10 * 1024 * 1024,
        max_guard_text_bytes: 65_536,
        allow_insecure_webhooks: false,
        allow_private_networks: false,
        alerts: hyperion_providers::AlertEndpoints::default(),
    }
}

/// One line of the child's standard output, parsed as a JSON-RPC message.
async fn read_message(reader: &mut BufReader<tokio::process::ChildStdout>) -> Value {
    let mut line = String::new();
    let read = tokio::time::timeout(Duration::from_secs(15), reader.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert!(read > 0, "the MCP server closed its stdout");
    serde_json::from_str(line.trim()).unwrap()
}

#[tokio::test]
async fn mcp_stdio_initialize_and_tools_list() {
    let database = TestDb::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel::<()>();
    let instance = tokio::spawn(serve::run(
        database.db.clone(),
        api_config(),
        None,
        listener,
        async move {
            let _ = stopped.await;
        },
    ));

    // A key, made the way the e2e test makes one, over plain HTTP with the session cookie.
    let http = Client::new();
    for _ in 0..50 {
        if http
            .get(format!("{base}/readyz"))
            .send()
            .await
            .unwrap()
            .status()
            == 200
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let signup = http
        .post(format!("{base}/v1/auth/signup"))
        .json(&json!({"email": "dev@example.com", "name": "Dev", "password": "correct horse battery", "orgName": "Acme"}))
        .send()
        .await
        .unwrap();
    assert_eq!(signup.status().as_u16(), 201);
    let cookie = signup
        .headers()
        .get("set-cookie")
        .and_then(|value| value.to_str().ok())
        .unwrap()
        .to_owned();
    let body: Value = signup.json().await.unwrap();
    let org_id = body["org"]["id"].as_str().unwrap().to_owned();
    let project = http
        .post(format!("{base}/v1/orgs/{org_id}/projects"))
        .header("cookie", &cookie)
        .header("x-requested-with", "hyperion")
        .json(&json!({"name": "Support bot"}))
        .send()
        .await
        .unwrap();
    assert_eq!(project.status().as_u16(), 201);
    let body: Value = project.json().await.unwrap();
    let project_id = body["id"].as_str().unwrap().to_owned();
    let created = http
        .post(format!("{base}/v1/projects/{project_id}/api-keys"))
        .header("cookie", &cookie)
        .header("x-requested-with", "hyperion")
        .json(&json!({"name": "agent", "scopes": ["read"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status().as_u16(), 201);
    let body: Value = created.json().await.unwrap();
    let key = body["secret"].as_str().unwrap().to_owned();

    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_hyperion"))
        .args(["mcp", "--url", &base])
        .env("HYPERION_API_KEY", &key)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "hyperion-mcp-stdio-e2e", "version": "1.0.0"},
        },
    });
    stdin
        .write_all(format!("{initialize}\n").as_bytes())
        .await
        .unwrap();
    let reply = read_message(&mut stdout).await;
    assert_eq!(reply["result"]["serverInfo"]["name"], "hyperion", "{reply}");

    let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    stdin
        .write_all(format!("{initialized}\n").as_bytes())
        .await
        .unwrap();

    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}});
    stdin
        .write_all(format!("{list}\n").as_bytes())
        .await
        .unwrap();
    let reply = read_message(&mut stdout).await;
    let names: BTreeSet<String> = reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        names.len(),
        hyperion_mcp::tools().len(),
        "stdio must advertise the whole table: {reply}"
    );
    for name in [
        "list_traces",
        "get_redteam_scan",
        "start_redteam_scan",
        "get_trace",
        "get_suite_source",
        "put_suite_source",
        "start_run",
        "run_gate",
        "add_dataset_items",
    ] {
        assert!(names.contains(name), "tools/list has no `{name}`: {reply}");
    }

    // Closing standard input ends the session; the process exits successfully.
    drop(stdin);
    let status = tokio::time::timeout(Duration::from_secs(15), child.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(status.success(), "hyperion mcp exited: {status}");

    let _ = stop.send(());
    let _ = instance.await;
    database.drop_db().await;
}
