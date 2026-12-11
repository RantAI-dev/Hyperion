//! SCIM's own error body (RFC 7644 §3.12). IdPs branch on `scimType`, so `/scim/v2` deliberately
//! does not use the `{ "error": … }` body: Okta and Entra parse this shape, and a missing field is
//! the difference between "skip this user" and a connection that never provisions. The cause is
//! still one of `.agents/error-codes.tsv` and is logged; nothing internal goes in `detail`.

use axum::http::header::{CONTENT_TYPE, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use hyperion_db::DbError;
use serde::Serialize;

use crate::error::current_request_id;
use crate::error_codes::ErrorCode;

pub type ScimResult<T> = Result<T, ScimError>;

/// The SCIM media type every `/scim/v2` response carries.
pub const SCIM_MEDIA_TYPE: &str = "application/scim+json";
/// The message schema name every SCIM error carries.
pub const ERROR_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:Error";

#[derive(Debug)]
pub struct ScimError {
    code: ErrorCode,
    scim_type: Option<&'static str>,
    detail: String,
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    schemas: [&'a str; 1],
    // RFC 7644 §3.12 makes status a JSON string, not a number; clients parse it as text.
    status: String,
    #[serde(rename = "scimType", skip_serializing_if = "Option::is_none")]
    scim_type: Option<&'a str>,
    detail: &'a str,
}

impl ScimError {
    #[must_use]
    pub fn new(code: ErrorCode) -> Self {
        Self {
            code,
            scim_type: None,
            detail: code.message().to_owned(),
        }
    }

    #[must_use]
    pub fn invalid_value(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidRequest)
            .scim_type("invalidValue")
            .detail(detail)
    }

    #[must_use]
    pub fn invalid_filter(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidRequest)
            .scim_type("invalidFilter")
            .detail(detail)
    }

    #[must_use]
    pub fn invalid_path(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidRequest)
            .scim_type("invalidPath")
            .detail(detail)
    }

    #[must_use]
    pub fn unsupported(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidRequest)
            .scim_type("unsupported")
            .detail(detail)
    }

    #[must_use]
    pub fn not_found() -> Self {
        Self::new(ErrorCode::NotFound).detail("The resource does not exist.")
    }

    #[must_use]
    pub fn unknown_path() -> Self {
        Self::new(ErrorCode::NotFound).detail("No SCIM resource exists at this path.")
    }

    #[must_use]
    pub fn method_not_allowed() -> Self {
        Self::new(ErrorCode::MethodNotAllowed)
            .detail("This method is not served on this SCIM resource.")
    }

    #[must_use]
    pub fn unauthenticated() -> Self {
        Self::new(ErrorCode::Unauthenticated).detail("The SCIM token is not valid.")
    }

    #[must_use]
    pub fn uniqueness(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict)
            .scim_type("uniqueness")
            .detail(detail)
    }

    #[must_use]
    pub fn mutability(detail: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict)
            .scim_type("mutability")
            .detail(detail)
    }

    #[must_use]
    pub fn unsupported_media_type() -> Self {
        Self::new(ErrorCode::UnsupportedMediaType)
            .detail("Send the body as application/scim+json or application/json.")
    }

    #[must_use]
    pub fn internal() -> Self {
        Self::new(ErrorCode::Internal)
    }

    fn scim_type(mut self, scim_type: &'static str) -> Self {
        self.scim_type = Some(scim_type);
        self
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }
}

impl IntoResponse for ScimError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.code.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        // A 5xx never says more than the registry's sentence; the cause is in the log.
        let detail = if status.is_server_error() {
            self.code.message()
        } else {
            self.detail.as_str()
        };
        if status.is_server_error() {
            tracing::error!(
                code = self.code.as_str(),
                status = status.as_u16(),
                "SCIM request failed"
            );
        } else {
            tracing::info!(
                code = self.code.as_str(),
                status = status.as_u16(),
                "SCIM request failed"
            );
        }
        let request_id = current_request_id();
        let mut headers = HeaderMap::new();
        if let Ok(value) = HeaderValue::from_str(&request_id) {
            headers.insert("x-request-id", value);
        }
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/scim+json"),
        );
        if status == StatusCode::UNAUTHORIZED {
            headers.insert(WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        let body = ErrorBody {
            schemas: [ERROR_SCHEMA],
            status: status.as_u16().to_string(),
            scim_type: self.scim_type,
            detail,
        };
        let bytes = serde_json::to_vec(&body).unwrap_or_default();
        (status, headers, bytes).into_response()
    }
}

impl From<DbError> for ScimError {
    fn from(error: DbError) -> Self {
        match &error {
            DbError::NotFound => Self::not_found(),
            DbError::Conflict(_) => Self::uniqueness("A record with these values already exists."),
            DbError::InvalidCursor | DbError::InvalidLimit => {
                Self::invalid_value("A query parameter is not valid.")
            }
            DbError::Invalid(reason) => Self::invalid_value(*reason),
            DbError::Sqlx(source) => {
                tracing::error!(error = %source, "SCIM database error");
                Self::internal()
            }
            DbError::Migrate(source) => {
                tracing::error!(error = %source, "SCIM database migration failed");
                Self::internal()
            }
        }
    }
}

impl From<sqlx::Error> for ScimError {
    fn from(error: sqlx::Error) -> Self {
        Self::from(DbError::from(error))
    }
}
