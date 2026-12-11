//! The router, its layers and the process entry point.

use std::future::Future;
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, MatchedPath, Request, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_MAX_AGE, CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH, ORIGIN, VARY,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use hyperion_db::Db;
use tokio::net::TcpListener;
use tower_http::compression::CompressionLayer;
use tower_http::trace::TraceLayer;
use tracing::Span;
use uuid::Uuid;

use crate::api_error::sent_request_id;
use crate::config::{ApiConfig, ConfigError};
use crate::crypto::sha256_hex;
use crate::error::{AppError, current_request_id, with_request_id};
use crate::error_codes::ErrorCode;
use crate::resources;
use crate::state::AppState;

/// The longest a request may take before it becomes `504 timeout`.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Why the process could not start or had to stop.
#[derive(Debug, thiserror::Error)]
pub enum ApiStartError {
    #[error("configuration: {0}")]
    Config(#[from] ConfigError),
    #[error("database: {0}")]
    Database(#[from] hyperion_db::DbError),
    #[error("could not bind: {0}")]
    Bind(#[source] std::io::Error),
    #[error("server stopped: {0}")]
    Serve(#[source] std::io::Error),
}

/// Every route, with the layers every request goes through.
pub fn router(state: AppState) -> Router {
    let max_body_bytes = state.config().max_body_bytes;
    Router::new()
        .merge(resources::router())
        .route("/embed/hyperion.js", get(embed_script))
        .fallback(spa_fallback)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(DefaultBodyLimit::max(max_body_bytes))
        // Outside the body limit on purpose: the limit then measures the decompressed bytes a gzip
        // request actually spent, not the smaller compressed body.
        .layer(tower_http::decompression::RequestDecompressionLayer::new())
        .layer(CompressionLayer::new())
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|request: &axum::http::Request<Body>| {
                    let route = request
                        .extensions()
                        .get::<MatchedPath>()
                        .map_or("<unmatched>", MatchedPath::as_str);
                    tracing::info_span!(
                        "http",
                        request_id = %current_request_id(),
                        method = %request.method(),
                        route = %route,
                        tenant_id = tracing::field::Empty,
                        user_id = tracing::field::Empty,
                    )
                })
                .on_response(|response: &Response, latency: Duration, span: &Span| {
                    let status = response.status().as_u16();
                    span.in_scope(|| {
                        tracing::info!(
                            status,
                            duration_ms = u64::try_from(latency.as_millis()).unwrap_or(u64::MAX),
                            "request"
                        );
                    });
                }),
        )
        .layer(middleware::from_fn(context))
        .with_state(state)
}

/// Connects, migrates and serves until SIGINT or SIGTERM.
///
/// # Errors
/// [`ApiStartError`] naming what failed. The database must already have the `hyperion_app` role;
/// run migrations first on a new database.
pub async fn serve(config: ApiConfig) -> Result<(), ApiStartError> {
    let db = hyperion_db::Db::connect(&config.database_url, 10)
        .await
        .map_err(ApiStartError::Database)?;
    db.migrate().await.map_err(ApiStartError::Database)?;
    let listener = bind(config.listen).await?;
    serve_until(db, config, listener, shutdown_signal()).await
}

/// Binds the address the configuration names.
///
/// # Errors
/// [`ApiStartError::Bind`] when the address is taken or not ours.
pub async fn bind(listen: SocketAddr) -> Result<TcpListener, ApiStartError> {
    TcpListener::bind(listen).await.map_err(ApiStartError::Bind)
}

/// Serves the router for `db` on an already-bound `listener` until `shutdown` resolves. The caller
/// owns the signal, so one process can stop a server and a worker together.
///
/// # Errors
/// [`ApiStartError`] when the state cannot be built or the server stops with an error.
pub async fn serve_until(
    db: Db,
    config: ApiConfig,
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ApiStartError> {
    let state = AppState::new(db, config).map_err(ApiStartError::Config)?;
    serve_router(listener, router(state), shutdown).await
}

/// Serves an already-built router on an already-bound `listener` until `shutdown` resolves. The
/// composition root (`hyperion-cli`) uses this when it mounts its own routes (the MCP server)
/// beside the API's.
///
/// # Errors
/// [`ApiStartError::Bind`] when the address cannot be read, [`ApiStartError::Serve`] when the
/// server stops with an error.
pub async fn serve_router(
    listener: TcpListener,
    router: Router,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ApiStartError> {
    let listen = listener.local_addr().map_err(ApiStartError::Bind)?;
    tracing::info!(%listen, "listening");
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown)
    .await
    .map_err(ApiStartError::Serve)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = terminate => {},
    }
}

/// Request id, timeout, CORS and the response header. Outermost, so every response carries its id.
async fn context(request: Request, next: Next) -> Response {
    let request_id = sent_request_id(request.headers())
        .map(str::to_owned)
        .unwrap_or_else(|| Uuid::now_v7().to_string());
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let origin = request
        .headers()
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let project_route = path == "/v1/projects" || path.starts_with("/v1/projects/");

    if method == Method::OPTIONS && project_route {
        let mut response = StatusCode::NO_CONTENT.into_response();
        if let Some(origin) = origin.as_deref() {
            let allow_origin = header(origin);
            if let Some(value) = allow_origin {
                response
                    .headers_mut()
                    .insert(ACCESS_CONTROL_ALLOW_ORIGIN, value);
            }
            response
                .headers_mut()
                .append(VARY, HeaderValue::from_static("Origin"));
        }
        response.headers_mut().insert(
            ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Authorization, Content-Type"),
        );
        response.headers_mut().insert(
            ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST"),
        );
        response
            .headers_mut()
            .insert(ACCESS_CONTROL_MAX_AGE, HeaderValue::from(600));
        set_request_id(&mut response, &request_id);
        return response;
    }

    let timeout = REQUEST_TIMEOUT;
    let mut response = with_request_id(request_id.clone(), async move {
        match tokio::time::timeout(timeout, next.run(request)).await {
            Ok(response) => response,
            Err(_) => AppError::new(ErrorCode::Timeout).into_response(),
        }
    })
    .await;

    if project_route && origin.is_some() {
        if let Some(value) = origin.as_deref().and_then(header) {
            response
                .headers_mut()
                .insert(ACCESS_CONTROL_ALLOW_ORIGIN, value);
        }
        response
            .headers_mut()
            .append(VARY, HeaderValue::from_static("Origin"));
    }
    set_request_id(&mut response, &request_id);
    response
}

fn header(text: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(text).ok()
}

fn set_request_id(response: &mut Response, request_id: &str) {
    if let Some(value) = header(request_id) {
        response.headers_mut().insert("x-request-id", value);
    }
}

async fn method_not_allowed() -> Response {
    AppError::new(ErrorCode::MethodNotAllowed).into_response()
}

/// Unknown paths: JSON for the API, the single-page app for everything else.
async fn spa_fallback(State(state): State<AppState>, request: Request) -> Response {
    let path = request.uri().path();
    if path.starts_with("/v1") || path.starts_with("/otlp") {
        return AppError::not_found().into_response();
    }
    let Some(dir) = state.config().web_dir.as_deref() else {
        return AppError::not_found().into_response();
    };
    match web_file(dir, path).await {
        Some(response) => response,
        None => AppError::not_found().into_response(),
    }
}

/// A file under the built web app, falling back to `index.html` so client routes work.
async fn web_file(dir: &Path, path: &str) -> Option<Response> {
    let relative = path.trim_start_matches('/');
    if relative.split('/').any(|segment| segment == "..") {
        return None;
    }
    let requested = if relative.is_empty() {
        dir.join("index.html")
    } else {
        dir.join(relative)
    };
    let file = if requested.is_file() {
        requested
    } else {
        dir.join("index.html")
    };
    let bytes = tokio::fs::read(&file).await.ok()?;
    let content_type = content_type_for(&file);
    let mut response = bytes.into_response();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        response.headers_mut().insert(CONTENT_TYPE, value);
    }
    Some(response)
}

fn content_type_for(path: &Path) -> &'static str {
    match path.extension().and_then(|extension| extension.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json" | "map") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// The built embed script, with a weak cache and an ETag.
async fn embed_script(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(dir) = state.config().embed_dir.as_deref() else {
        return AppError::not_found().into_response();
    };
    let Ok(bytes) = tokio::fs::read(dir.join("hyperion.js")).await else {
        return AppError::not_found().into_response();
    };
    let etag = format!("\"{}\"", sha256_hex(&bytes));
    if headers
        .get(IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        == Some(etag.as_str())
    {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        if let Some(value) = header(&etag) {
            response.headers_mut().insert(ETAG, value);
        }
        return response;
    }
    let mut response = bytes.into_response();
    if let Some(value) = header("text/javascript; charset=utf-8") {
        response.headers_mut().insert(CONTENT_TYPE, value);
    }
    if let Some(value) = header("public, max-age=300") {
        response.headers_mut().insert(CACHE_CONTROL, value);
    }
    if let Some(value) = header(&etag) {
        response.headers_mut().insert(ETAG, value);
    }
    response
}
