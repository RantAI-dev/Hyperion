//! The S3 client's request shapes, including multipart completion, against a local server.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use hyperion_providers::s3::{Credentials, S3Client, S3Config};
use hyperion_providers::{EgressPolicy, build_client};
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn config(endpoint: &str) -> S3Config {
    S3Config {
        endpoint: endpoint.to_owned(),
        region: "us-east-1".to_owned(),
        bucket: "bucket".to_owned(),
        prefix: "prefix".to_owned(),
        path_style: true,
        credentials: Credentials::new("test-access-key", "test-secret-key"),
    }
}

#[tokio::test]
async fn a_large_object_is_uploaded_in_parts_and_completed() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/bucket/prefix/key"))
        .and(query_param("uploads", ""))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "<InitiateMultipartUploadResult><UploadId>upload-1</UploadId></InitiateMultipartUploadResult>",
        ))
        .mount(&server)
        .await;
    for part in 1..=3 {
        Mock::given(method("PUT"))
            .and(path("/bucket/prefix/key"))
            .and(query_param("partNumber", part.to_string()))
            .and(query_param("uploadId", "upload-1"))
            .respond_with(
                ResponseTemplate::new(200).insert_header("etag", format!("\"etag-{part}\"")),
            )
            .mount(&server)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/bucket/prefix/key"))
        .and(query_param("uploadId", "upload-1"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            "<CompleteMultipartUploadResult><ETag>&quot;done&quot;</ETag></CompleteMultipartUploadResult>",
        ))
        .mount(&server)
        .await;

    let client = build_client(&EgressPolicy::default()).unwrap();
    let s3 = S3Client::new(client, config(&server.uri()));
    let body = b"0123456789012345678901234"; // 25 bytes, three parts of ten
    let status = s3
        .put_object_with_part_size("key", body, "application/gzip", 10)
        .await
        .unwrap();
    assert_eq!(status, 200);

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 5, "begin, three parts, complete");
    for request in &requests {
        assert!(
            request
                .headers
                .get("authorization")
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("AWS4-HMAC-SHA256 Credential=test-access-key/")
        );
    }
    let complete = &requests[4];
    let body = String::from_utf8_lossy(&complete.body);
    assert!(body.contains("<PartNumber>1</PartNumber>"));
    assert!(body.contains("<PartNumber>2</PartNumber>"));
    assert!(body.contains("<PartNumber>3</PartNumber>"));
    assert!(body.contains("etag-3"));
}

#[tokio::test]
async fn a_provider_error_carries_the_status_and_code_but_not_the_body() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/bucket/prefix/key"))
        .respond_with(ResponseTemplate::new(403).set_body_string(
            "<Error><Code>AccessDenied</Code><Message>secret detail</Message></Error>",
        ))
        .mount(&server)
        .await;

    let client = build_client(&EgressPolicy::default()).unwrap();
    let s3 = S3Client::new(client, config(&server.uri()));
    let error = s3
        .put_object("key", b"{}", "application/json")
        .await
        .unwrap_err();
    let message = error.to_string();
    assert!(message.contains("403"), "{message}");
    assert!(message.contains("AccessDenied"), "{message}");
    assert!(!message.contains("secret detail"), "{message}");
}

#[tokio::test]
async fn a_failed_abort_is_reported_not_swallowed() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/bucket/prefix/key"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let client = build_client(&EgressPolicy::default()).unwrap();
    let s3 = S3Client::new(client, config(&server.uri()));
    let error = s3.abort_multipart("key", "upload-1").await.unwrap_err();
    assert!(error.to_string().contains("500"), "{error}");
}
