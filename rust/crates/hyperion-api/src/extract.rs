//! Extractor wrappers that turn axum's plain-text rejections into the one error body, plus the
//! pagination request and list shape every list endpoint uses.

use axum::body::Bytes;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request};
use axum::http::request::Parts;
use hyperion_db::{Page, PageRequest};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{ApiResult, AppError};

/// A JSON body, with a `400 invalid_request` (not axum's `422`) when it does not match.
pub struct JsonBody<T>(pub T);

impl<T, S> FromRequest<S> for JsonBody<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> ApiResult<Self> {
        match axum::Json::<T>::from_request(request, state).await {
            Ok(axum::Json(value)) => Ok(Self(value)),
            Err(rejection) => Err(json_error(rejection)),
        }
    }
}

fn json_error(rejection: JsonRejection) -> AppError {
    match rejection {
        JsonRejection::JsonDataError(error) => {
            let text = error.body_text();
            match field_in(&text) {
                Some(field) => AppError::field(
                    field,
                    "This field is required by the body or is not one it accepts.",
                ),
                None => AppError::new(crate::error_codes::ErrorCode::InvalidRequest)
                    .message("The request body does not match the expected shape."),
            }
        }
        JsonRejection::JsonSyntaxError(_) => {
            AppError::new(crate::error_codes::ErrorCode::InvalidRequest)
                .message("The request body is not valid JSON.")
        }
        JsonRejection::MissingJsonContentType(_) => {
            AppError::new(crate::error_codes::ErrorCode::UnsupportedMediaType)
                .message("Send the body as application/json.")
        }
        JsonRejection::BytesRejection(error) => body_error(error.status()),
        _ => AppError::new(crate::error_codes::ErrorCode::InvalidRequest)
            .message("The request body could not be read."),
    }
}

/// The field a serde failure names, when it names one. The text stays out of the response.
fn field_in(text: &str) -> Option<String> {
    for marker in ["missing field `", "unknown field `", "duplicate field `"] {
        if let Some(start) = text.find(marker) {
            let rest = text.get(start + marker.len()..)?;
            let end = rest.find('`')?;
            return rest.get(..end).map(str::to_owned);
        }
    }
    None
}

fn body_error(status: axum::http::StatusCode) -> AppError {
    if status == axum::http::StatusCode::PAYLOAD_TOO_LARGE {
        AppError::new(crate::error_codes::ErrorCode::PayloadTooLarge)
    } else {
        AppError::new(crate::error_codes::ErrorCode::InvalidRequest)
            .message("The request body could not be read.")
    }
}

/// A path with one or more typed segments, with `400 invalid_request` on a bad id.
pub struct PathParams<T>(pub T);

impl<T, S> FromRequestParts<S> for PathParams<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> ApiResult<Self> {
        match Path::<T>::from_request_parts(parts, state).await {
            Ok(Path(value)) => Ok(Self(value)),
            Err(rejection) => Err(path_error(rejection)),
        }
    }
}

fn path_error(_rejection: PathRejection) -> AppError {
    AppError::new(crate::error_codes::ErrorCode::InvalidRequest)
        .message("A path parameter is not valid.")
}

/// Query parameters, with `400 invalid_request` on a bad value.
pub struct QueryParams<T>(pub T);

impl<T, S> FromRequestParts<S> for QueryParams<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> ApiResult<Self> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(Self(value)),
            Err(rejection) => Err(query_error(rejection)),
        }
    }
}

fn query_error(_rejection: QueryRejection) -> AppError {
    AppError::new(crate::error_codes::ErrorCode::InvalidRequest)
        .message("A query parameter is not valid.")
}

/// The raw body, for YAML and other non-JSON formats.
pub struct RawBody(pub Bytes);

impl<S> FromRequest<S> for RawBody
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request(request: Request, state: &S) -> ApiResult<Self> {
        match Bytes::from_request(request, state).await {
            Ok(bytes) => Ok(Self(bytes)),
            Err(rejection) => Err(body_error(rejection.status())),
        }
    }
}

/// `?limit=&cursor=` on every list endpoint.
#[derive(Debug, Default, serde::Deserialize)]
pub struct PaginationQuery {
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub cursor: Option<String>,
}

impl PaginationQuery {
    /// A validated page request; a negative limit or a bad cursor is `400`.
    ///
    /// # Errors
    /// `400 invalid_request`.
    pub fn request(&self) -> ApiResult<PageRequest> {
        PageRequest::clamped(self.limit, self.cursor.clone()).map_err(AppError::from)
    }
}

/// `{ "data": [...], "nextCursor": … }`, never a bare array.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct List<T> {
    pub data: Vec<T>,
    pub next_cursor: Option<String>,
}

impl<T> List<T> {
    /// A list with one page and nothing after it.
    #[must_use]
    pub fn single(item: T) -> Self {
        Self {
            data: vec![item],
            next_cursor: None,
        }
    }

    /// An empty last page.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            data: Vec::new(),
            next_cursor: None,
        }
    }
}

impl<T> From<Page<T>> for List<T> {
    fn from(page: Page<T>) -> Self {
        Self {
            data: page.data,
            next_cursor: page.next_cursor,
        }
    }
}

/// Maps one page of rows into one page of wire views, keeping the cursor.
#[must_use]
pub fn map_page<T, U>(page: Page<T>, map: impl FnMut(T) -> U) -> List<U> {
    List {
        data: page.data.into_iter().map(map).collect(),
        next_cursor: page.next_cursor,
    }
}
