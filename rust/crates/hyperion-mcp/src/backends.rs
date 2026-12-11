//! The two [`Backend`]s: in-process dispatch into the API's router, and HTTP with a key.
//!
//! The router one is what `hyperion serve` mounts: no socket, no second process, so the API's
//! auth, tenancy, scopes, rate limits, body limit and 30-second request timeout apply to a tool
//! call exactly as they do to any other request. The HTTP one is what `hyperion mcp` runs: it
//! speaks to a server elsewhere, the way the SDKs do.

use async_trait::async_trait;
use axum::http::StatusCode;
use serde_json::Value;
use tower::ServiceExt;

use crate::backend::{Backend, BackendError};

/// A 35-second budget: the API answers `504` at 30, so the client must wait past that to read
/// the answer it gives instead of reporting its own timeout.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(35);

/// The API's router in this process, called with `oneshot`.
///
/// No `Accept-Encoding` is set, so the API answers uncompressed: its compression layer only
/// compresses when the client advertises it.
#[derive(Clone, Debug)]
pub struct DispatchBackend {
    router: axum::Router<()>,
}

impl DispatchBackend {
    /// Wraps the API router `hyperion serve` already built.
    #[must_use]
    pub fn new(router: axum::Router<()>) -> Self {
        Self { router }
    }
}

#[async_trait]
impl Backend for DispatchBackend {
    async fn request(
        &self,
        method: &str,
        path_and_query: &str,
        auth: Option<&str>,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), BackendError> {
        let method = axum::http::Method::from_bytes(method.as_bytes())
            .map_err(|_| BackendError::transport("an unknown request method"))?;
        let uri = path_and_query
            .parse::<axum::http::Uri>()
            .map_err(|_| BackendError::transport("an unparseable request path"))?;
        let mut builder = axum::http::Request::builder().method(method).uri(uri);
        if let Some(auth) = auth {
            builder = builder.header(axum::http::header::AUTHORIZATION, auth);
        }
        let bytes: Vec<u8> = match &body {
            Some(Value::String(text)) => {
                builder =
                    builder.header(axum::http::header::CONTENT_TYPE, "text/yaml; charset=utf-8");
                text.clone().into_bytes()
            }
            Some(value) => {
                builder = builder.header(axum::http::header::CONTENT_TYPE, "application/json");
                serde_json::to_vec(value).unwrap_or_default()
            }
            None => Vec::new(),
        };
        let request = builder
            .body(axum::body::Body::from(bytes))
            .map_err(|_| BackendError::transport("the request could not be built"))?;
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .map_err(|_| BackendError::transport("the router could not run the request"))?;
        let status = response.status();
        let collected = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .map_err(|_| BackendError::transport("the response could not be read"))?;
        let text = String::from_utf8_lossy(&collected).into_owned();
        Ok((status, value(&text)))
    }
}

/// The Hyperion API over HTTP, with one key. What `hyperion mcp --url` runs.
#[derive(Clone, Debug)]
pub struct HttpBackend {
    base: String,
    key: String,
    client: reqwest::Client,
}

impl HttpBackend {
    /// A client for `base` (with or without a trailing slash) that always sends `key`.
    #[must_use]
    pub fn new(base: impl Into<String>, key: impl Into<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            base: base.into().trim_end_matches('/').to_owned(),
            key: key.into(),
            client,
        }
    }
}

#[async_trait]
impl Backend for HttpBackend {
    async fn request(
        &self,
        method: &str,
        path_and_query: &str,
        _auth: Option<&str>,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), BackendError> {
        let method = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| BackendError::transport("an unknown request method"))?;
        let url = format!("{}{path_and_query}", self.base);
        let mut request = self
            .client
            .request(method, url)
            .header("Authorization", format!("Bearer {}", self.key));
        match &body {
            Some(Value::String(text)) => {
                request = request
                    .header("Content-Type", "text/yaml; charset=utf-8")
                    .body(text.clone());
            }
            Some(value) => request = request.json(value),
            None => {}
        }
        let response = request
            .send()
            .await
            .map_err(|error| BackendError::transport(error.to_string()))?;
        let status = StatusCode::from_u16(response.status().as_u16())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let text = response
            .text()
            .await
            .map_err(|error| BackendError::transport(error.to_string()))?;
        Ok((status, value(&text)))
    }
}

/// A response body as JSON, or as a string when the API answered with plain text (a suite's
/// YAML). An empty body stays an empty string.
fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()))
}
