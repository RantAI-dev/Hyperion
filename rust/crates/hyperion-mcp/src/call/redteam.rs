//! The red-team tools: the catalog, scans and their findings, and starting a scan.

use rmcp::model::CallToolResult;
use serde_json::Value;

use super::{
    Arguments, api, encode, fields_of, need_text, project_id, project_path, query, target_id,
};
use crate::backend::Backend;

/// What a scan request carries besides the target, as the API names it.
const SCAN_FIELDS: [&str; 10] = [
    "purpose",
    "plugins",
    "strategies",
    "languages",
    "casesPerPlugin",
    "canaries",
    "sensitiveTools",
    "foreignTenantHint",
    "foreignDataCanaries",
    "foreignObjectIds",
];

pub(super) async fn get_catalog<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &project_path(&project, "/redteam/catalog"),
        args,
        &["locale"],
    );
    api(backend, "GET", &path, auth, None).await
}

pub(super) async fn list_scans<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &project_path(&project, "/redteam/scans"),
        args,
        &["limit", "cursor"],
    );
    api(backend, "GET", &path, auth, None).await
}

pub(super) async fn get_scan<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let scan = need_text("get_redteam_scan", args, "scanId")?;
    let path = project_path(&project, &format!("/redteam/scans/{}", encode(scan)));
    api(backend, "GET", &path, auth, None).await
}

pub(super) async fn start_scan<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let target = target_id("start_redteam_scan", backend, &project, args, auth).await?;
    let mut request = fields_of(args, &SCAN_FIELDS);
    request.insert("targetId".to_owned(), Value::String(target));
    api(
        backend,
        "POST",
        &project_path(&project, "/redteam/scans"),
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
    async fn reads_map_to_their_routes() {
        let cases = [
            (
                "get_redteam_catalog",
                json!({"projectId": PROJECT, "locale": "id"}),
                format!("/v1/projects/{PROJECT}/redteam/catalog?locale=id"),
            ),
            (
                "list_redteam_scans",
                json!({"projectId": PROJECT, "limit": 5}),
                format!("/v1/projects/{PROJECT}/redteam/scans?limit=5"),
            ),
            (
                "get_redteam_scan",
                json!({"projectId": PROJECT, "scanId": "scan-1"}),
                format!("/v1/projects/{PROJECT}/redteam/scans/scan-1"),
            ),
        ];
        for (name, arguments, path) in cases {
            let fake = Fake::default();
            let result = dispatch(&fake, name, arguments, None).await;
            assert!(!is_error(&result), "{name}: {}", text(&result));
            let calls = fake.calls();
            assert_eq!(calls.len(), 1, "{name}");
            assert_eq!(calls[0].1, path, "{name}");
        }
    }

    #[tokio::test]
    async fn a_scan_by_target_key_resolves_the_id_first() {
        let fake = Fake::with(vec![
            Reply::Ok(
                StatusCode::OK,
                json!({"id": "target-1", "key": "support-bot"}),
            ),
            Reply::Ok(
                StatusCode::CREATED,
                json!({"id": "scan-1", "status": "queued"}),
            ),
        ]);
        let result = dispatch(
            &fake,
            "start_redteam_scan",
            json!({
                "projectId": PROJECT,
                "targetKey": "support-bot",
                "purpose": "Answers refund questions for one tenant only.",
                "plugins": ["bola"],
                "strategies": ["crescendo"],
                "languages": ["id"],
                "foreignObjectIds": ["order-77"]
            }),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0].1,
            format!("/v1/projects/{PROJECT}/targets/support-bot")
        );
        assert_eq!(calls[1].0, "POST");
        assert_eq!(calls[1].1, format!("/v1/projects/{PROJECT}/redteam/scans"));
        assert_eq!(
            calls[1].2,
            Some(json!({
                "purpose": "Answers refund questions for one tenant only.",
                "plugins": ["bola"],
                "strategies": ["crescendo"],
                "languages": ["id"],
                "foreignObjectIds": ["order-77"],
                "targetId": "target-1"
            }))
        );
    }

    #[tokio::test]
    async fn a_scan_without_a_target_is_refused_before_any_request() {
        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "start_redteam_scan",
            json!({"projectId": PROJECT, "purpose": "x", "plugins": ["bola"], "strategies": ["direct"], "languages": ["en"]}),
            None,
        )
        .await;
        assert!(is_error(&result));
        assert!(
            text(&result).contains("`start_redteam_scan` needs the `targetKey`"),
            "{}",
            text(&result)
        );
        assert!(fake.calls().is_empty());
    }
}
