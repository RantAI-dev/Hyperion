#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! One process-level smoke test: the real `hyperion serve --with-worker` binary, configured only by
//! environment variables, serves, proves a setting took effect over HTTP, and stops cleanly on
//! SIGTERM.

use std::process::Stdio;
use std::time::Duration;

use hyperion_db::testing::TestDb;
use serde_json::Value;
use tokio::process::Command;

#[tokio::test]
async fn serve_with_worker_reads_its_configuration_from_the_environment() {
    let database = TestDb::new().await;
    let data = tempfile::tempdir().unwrap();
    let port = free_loopback_port().await;
    let base = format!("http://127.0.0.1:{port}");

    let mut child = Command::new(env!("CARGO_BIN_EXE_hyperion"))
        .args(["serve", "--with-worker"])
        .env_clear()
        .env("HYPERION_DATABASE_URL", database.url())
        .env("HYPERION_LISTEN", format!("127.0.0.1:{port}"))
        .env("HYPERION_DATA_DIR", data.path())
        // Small enough that the request below proves the variable reached the router, and still
        // inside the worker's own minimum for the value it shares.
        .env("HYPERION_MAX_BODY_BYTES", "1024")
        .env("HYPERION_WORKER_STOP_TIMEOUT_SECONDS", "5")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("the hyperion binary starts");

    wait_until_ready(&base).await;

    let payload = serde_json::json!({"email": "x".repeat(4096)});
    let response = reqwest::Client::new()
        .post(format!("{base}/v1/auth/signup"))
        .json(&payload)
        .send()
        .await
        .expect("the server answers");
    assert_eq!(
        response.status().as_u16(),
        413,
        "a body over HYPERION_MAX_BODY_BYTES is refused"
    );
    let body: Value = response.json().await.expect("the error body is JSON");
    assert_eq!(body["error"]["code"], "payload_too_large");

    send_sigterm(child.id().expect("the child has a process id"));
    let status = tokio::time::timeout(Duration::from_secs(10), child.wait())
        .await
        .expect("the process stops within the stop timeout")
        .expect("wait for the process");
    assert!(status.success(), "the process exits cleanly: {status:?}");

    database.drop_db().await;
}

/// Polls with a deadline instead of sleeping for a fixed time: the process may be slow to connect,
/// migrate or bind on a busy machine.
async fn wait_until_ready(base: &str) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(500))
        .build()
        .expect("build the readiness client");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(response) = client.get(format!("{base}/readyz")).send().await
            && response.status().is_success()
        {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the server did not become ready within 30 s"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A loopback port the kernel has just handed out, then released for the child to bind.
async fn free_loopback_port() -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind an ephemeral loopback port");
    let port = listener
        .local_addr()
        .expect("the listener has an address")
        .port();
    drop(listener);
    port
}

fn send_sigterm(pid: u32) {
    let status = std::process::Command::new("kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .status()
        .expect("run kill");
    assert!(status.success(), "SIGTERM was delivered: {status:?}");
}
