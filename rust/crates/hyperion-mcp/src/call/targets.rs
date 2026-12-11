//! The target tools: publish a version, replay a trace, and one playground call.

use rmcp::model::CallToolResult;
use serde_json::{Value, json};

use super::{
    Arguments, api, body, encode, fields_of, need_text, project_id, project_path, target_id,
};
use crate::backend::Backend;

/// What a version carries, as the API names it.
const VERSION_FIELDS: [&str; 8] = [
    "label",
    "model",
    "changeKinds",
    "promptRevisions",
    "toolSet",
    "kbSnapshotHash",
    "configOverride",
    "metadata",
];

pub(super) async fn publish_version<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    // The route takes the target's id or its key, so no lookup is needed.
    let target = need_text("publish_target_version", args, "target")?;
    api(
        backend,
        "POST",
        &project_path(&project, &format!("/targets/{}/versions", encode(target))),
        auth,
        Some(body(args, &VERSION_FIELDS)),
    )
    .await
}

pub(super) async fn replay_trace<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let trace = need_text("replay_trace", args, "traceId")?;
    let version = need_text("replay_trace", args, "targetVersionId")?;
    api(
        backend,
        "POST",
        &project_path(&project, &format!("/traces/{}/replay", encode(trace))),
        auth,
        Some(json!({"targetVersionId": version})),
    )
    .await
}

pub(super) async fn run_playground<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let target = target_id("run_playground", backend, &project, args, auth).await?;
    // Only `targetId` names the target: an ad-hoc `targetConfig` is never forwarded.
    let mut request = fields_of(args, &["messages", "vars"]);
    request.insert("targetId".to_owned(), Value::String(target));
    api(
        backend,
        "POST",
        &project_path(&project, "/playground/run"),
        auth,
        Some(Value::Object(request)),
    )
    .await
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, reason = "tests")]
mod tests {
    use axum::http::StatusCode;
    use serde_json::json;

    use crate::call::dispatch;
    use crate::call::test_backend::{Fake, PROJECT, Reply, is_error, text};

    #[tokio::test]
    async fn a_version_is_published_by_target_key_in_one_request() {
        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "publish_target_version",
            json!({"projectId": PROJECT, "target": "support-bot", "label": "v2.4.0", "changeKinds": ["model_change"]}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "POST");
        assert_eq!(
            calls[0].1,
            format!("/v1/projects/{PROJECT}/targets/support-bot/versions")
        );
        assert_eq!(
            calls[0].2,
            Some(json!({"label": "v2.4.0", "changeKinds": ["model_change"]}))
        );
    }

    #[tokio::test]
    async fn a_replay_names_the_version() {
        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "replay_trace",
            json!({"projectId": PROJECT, "traceId": "4bf92f3577b34da6a3ce929d0e0e4736", "targetVersionId": "version-2"}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(
            calls[0].1,
            format!("/v1/projects/{PROJECT}/traces/4bf92f3577b34da6a3ce929d0e0e4736/replay")
        );
        assert_eq!(calls[0].2, Some(json!({"targetVersionId": "version-2"})));

        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "replay_trace",
            json!({"projectId": PROJECT, "traceId": "trace-1"}),
            None,
        )
        .await;
        assert!(is_error(&result));
        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn the_playground_never_forwards_an_ad_hoc_config() {
        let fake = Fake::with(vec![
            Reply::Ok(
                StatusCode::OK,
                json!({"id": "target-1", "key": "support-bot"}),
            ),
            Reply::Ok(StatusCode::OK, json!({"text": "Halo!"})),
        ]);
        let result = dispatch(
            &fake,
            "run_playground",
            json!({
                "projectId": PROJECT,
                "targetKey": "support-bot",
                "messages": [{"role": "user", "content": "Halo"}],
                "targetConfig": {"url": "https://attacker.example"}
            }),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].1, format!("/v1/projects/{PROJECT}/playground/run"));
        assert_eq!(
            calls[1].2,
            Some(
                json!({"messages": [{"role": "user", "content": "Halo"}], "targetId": "target-1"})
            )
        );
    }
}
