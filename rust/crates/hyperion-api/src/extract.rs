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
            // The rejection's own Display wraps the serde error with a sentence of its own; its
            // source is the serde text that carries the path and the field name.
            let text = std::error::Error::source(&error)
                .map(ToString::to_string)
                .unwrap_or_else(|| error.body_text());
            match pointer_in(&text) {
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

/// The JSON Pointer a serde failure names, when it names one. `serde_path_to_error` writes the
/// path of the value before the message (`cases[0].key: invalid type …`), and a missing, unknown or
/// repeated field is named in the message itself. The text stays out of the response.
fn pointer_in(text: &str) -> Option<String> {
    let (path, reason) = match text.split_once(": ") {
        Some((path, reason)) if is_path(path) => (path, reason),
        _ => ("", text),
    };
    let named = ["missing field `", "unknown field `", "duplicate field `"]
        .iter()
        .find_map(|marker| {
            let start = reason.find(marker)? + marker.len();
            let rest = reason.get(start..)?;
            rest.get(..rest.find('`')?)
        });
    let mut pointer = path_pointer(path)?;
    if let Some(named) = named {
        // `unknown field` names the field in the path already; `missing field` names the object.
        let escaped = escape_pointer(named);
        if pointer.rsplit('/').next() != Some(escaped.as_str()) {
            pointer.push('/');
            pointer.push_str(&escaped);
        }
    }
    (!pointer.is_empty()).then_some(pointer)
}

/// A serde path names keys and indices only; anything with other characters is message text.
fn is_path(prefix: &str) -> bool {
    !prefix.is_empty()
        && prefix.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'[' | b']' | b'.')
        })
}

/// `cases[0].key` → `/cases/0/key`; the empty path (an error at the root) is the empty pointer.
fn path_pointer(path: &str) -> Option<String> {
    if path.is_empty() {
        return Some(String::new());
    }
    let mut pointer = String::new();
    let mut rest = path;
    loop {
        let name_end = rest.find(['.', '[']).unwrap_or(rest.len());
        let (name, tail) = rest.split_at(name_end);
        if name.is_empty() {
            return None;
        }
        pointer.push('/');
        pointer.push_str(&escape_pointer(name));
        rest = tail;
        while let Some(after_open) = rest.strip_prefix('[') {
            let close = after_open.find(']')?;
            let index = after_open.get(..close)?;
            index.parse::<usize>().ok()?;
            pointer.push('/');
            pointer.push_str(index);
            rest = after_open.get(close + 1..)?;
        }
        if rest.is_empty() {
            return Some(pointer);
        }
        rest = rest.strip_prefix('.')?;
    }
}

/// RFC 6901: a `~` is `~0` and a `/` is `~1`.
fn escape_pointer(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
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
