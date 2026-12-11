//! The overview, alerts, judges, feedback and scores tools.

use rmcp::model::CallToolResult;
use serde_json::{Value, json};

use super::{Arguments, api, body, need, need_text, project_id, project_path, query};
use crate::backend::Backend;

pub(super) async fn get_overview<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    api(
        backend,
        "GET",
        &project_path(&project, "/overview"),
        auth,
        None,
    )
    .await
}

pub(super) async fn list_alerts<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &project_path(&project, "/alerts"),
        args,
        &["state", "limit", "cursor"],
    );
    api(backend, "GET", &path, auth, None).await
}

pub(super) async fn list_judges<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &project_path(&project, "/judges"),
        args,
        &["limit", "cursor"],
    );
    api(backend, "GET", &path, auth, None).await
}

pub(super) async fn add_feedback<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    need_text("add_feedback", args, "traceId")?;
    need("add_feedback", args, "value")?;
    let request = body(args, &["traceId", "value", "comment", "externalUserId"]);
    api(
        backend,
        "POST",
        &project_path(&project, "/feedback"),
        auth,
        Some(request),
    )
    .await
}

pub(super) async fn add_scores<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let scores = need("add_scores", args, "scores")?;
    api(
        backend,
        "POST",
        &project_path(&project, "/scores"),
        auth,
        Some(json!({"scores": scores.clone()})),
    )
    .await
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, reason = "tests")]
mod tests {
    use serde_json::json;

    use crate::call::dispatch;
    use crate::call::test_backend::{Fake, PROJECT, is_error, text};

    #[tokio::test]
    async fn reads_map_to_their_routes() {
        let cases = [
            (
                "get_overview",
                json!({"projectId": PROJECT}),
                format!("/v1/projects/{PROJECT}/overview"),
            ),
            (
                "list_alerts",
                json!({"projectId": PROJECT, "state": "firing", "limit": 10}),
                format!("/v1/projects/{PROJECT}/alerts?state=firing&limit=10"),
            ),
            (
                "list_judges",
                json!({"projectId": PROJECT}),
                format!("/v1/projects/{PROJECT}/judges"),
            ),
        ];
        for (name, arguments, path) in cases {
            let fake = Fake::default();
            let result = dispatch(&fake, name, arguments, None).await;
            assert!(!is_error(&result), "{name}: {}", text(&result));
            let calls = fake.calls();
            assert_eq!(calls.len(), 1, "{name}");
            assert_eq!(calls[0].0, "GET", "{name}");
            assert_eq!(calls[0].1, path, "{name}");
        }
    }

    #[tokio::test]
    async fn feedback_forwards_only_its_fields() {
        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "add_feedback",
            json!({"projectId": PROJECT, "traceId": "trace-1", "value": -1, "comment": "Wrong refund amount"}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls[0].0, "POST");
        assert_eq!(calls[0].1, format!("/v1/projects/{PROJECT}/feedback"));
        assert_eq!(
            calls[0].2,
            Some(json!({"traceId": "trace-1", "value": -1, "comment": "Wrong refund amount"}))
        );

        // A thumb with no value never reaches the API.
        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "add_feedback",
            json!({"projectId": PROJECT, "traceId": "trace-1"}),
            None,
        )
        .await;
        assert!(is_error(&result));
        assert!(text(&result).contains("`value`"), "{}", text(&result));
        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn scores_travel_in_one_request() {
        let scores = json!([
            {"traceId": "trace-1", "metric": "groundedness", "value": 0.4, "reason": "Cites no source"},
            {"traceId": "trace-2", "metric": "groundedness", "value": 0.9}
        ]);
        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "add_scores",
            json!({"projectId": PROJECT, "scores": scores}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1, format!("/v1/projects/{PROJECT}/scores"));
        assert_eq!(calls[0].2, Some(json!({"scores": scores})));
    }
}
