//! Turning a failure into the one error response. Every handler returns [`ApiResult`], so the body
//! is always built by `api_error.rs` and the request id is always the one on the response header.

use std::future::Future;

use axum::response::{IntoResponse, Response};
use hyperion_db::DbError;
use uuid::Uuid;

use crate::api_error::{ApiError, FieldError};
use crate::error_codes::ErrorCode;

tokio::task_local! {
    /// Set by the outermost middleware for the life of one request.
    static REQUEST_ID: String;
}

/// The request id of the request being served, or a fresh one outside a request (tests).
#[must_use]
pub fn current_request_id() -> String {
    REQUEST_ID
        .try_with(Clone::clone)
        .unwrap_or_else(|_| Uuid::now_v7().to_string())
}

/// Runs `future` with `request_id` available to [`current_request_id`].
pub fn with_request_id<F: Future>(
    request_id: String,
    future: F,
) -> impl Future<Output = F::Output> {
    REQUEST_ID.scope(request_id, future)
}

/// A handler failure. `IntoResponse` needs no argument: the request id comes from the task local.
#[derive(Debug)]
pub struct AppError {
    api: ApiError,
}

/// Every handler's return type.
pub type ApiResult<T> = Result<T, AppError>;

impl AppError {
    #[must_use]
    pub const fn new(code: ErrorCode) -> Self {
        Self {
            api: ApiError::new(code),
        }
    }

    #[must_use]
    pub fn message(mut self, message: impl Into<String>) -> Self {
        self.api = self.api.message(message);
        self
    }

    #[must_use]
    pub fn retry_after(mut self, seconds: u64) -> Self {
        self.api = self.api.retry_after(seconds);
        self
    }

    /// One bad field, named by its JSON Pointer or its parameter name.
    #[must_use]
    pub fn field(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            api: ApiError::invalid(vec![FieldError {
                field: field.into(),
                code: "invalid_request",
                message: message.into(),
            }]),
        }
    }

    /// Several bad fields, so the client can show them all at once.
    #[must_use]
    pub fn fields(errors: Vec<FieldError>) -> Self {
        Self {
            api: ApiError::invalid(errors),
        }
    }

    /// Facts a client needs beside the code, such as the lines a bad import row is on.
    #[must_use]
    pub fn details(mut self, details: serde_json::Value) -> Self {
        self.api = self.api.details(details);
        self
    }

    #[must_use]
    pub const fn not_found() -> Self {
        Self::new(ErrorCode::NotFound)
    }

    #[must_use]
    pub const fn forbidden() -> Self {
        Self::new(ErrorCode::PermissionDenied)
    }

    #[must_use]
    pub const fn unauthenticated() -> Self {
        Self::new(ErrorCode::Unauthenticated)
    }

    #[must_use]
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Conflict).message(message)
    }

    #[must_use]
    pub const fn internal() -> Self {
        Self::new(ErrorCode::Internal)
    }

    #[must_use]
    pub fn into_api(self) -> ApiError {
        self.api
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        self.api.into_response(&current_request_id())
    }
}

impl From<sqlx::Error> for AppError {
    fn from(error: sqlx::Error) -> Self {
        Self::from(DbError::from(error))
    }
}

impl From<DbError> for AppError {
    fn from(error: DbError) -> Self {
        match &error {
            DbError::NotFound => Self::not_found(),
            DbError::Conflict(reason) => match reason.as_str() {
                "last_owner" => Self::conflict("An organisation must keep at least one owner."),
                "suite_cycle" => Self::conflict("A suite cannot extend itself."),
                "suite_ancestors_too_deep" => {
                    Self::conflict("A suite chain may be at most 8 levels deep.")
                }
                "run_not_cancellable" => {
                    Self::conflict("A run that has finished cannot be cancelled.")
                }
                _ => Self::conflict("A record with these values already exists."),
            },
            DbError::InvalidCursor => {
                Self::field("cursor", "The cursor is not one this API produced.")
            }
            DbError::InvalidLimit => Self::field("limit", "Use a limit of 1 or more."),
            DbError::Invalid(reason) => Self::new(ErrorCode::InvalidRequest).message(*reason),
            DbError::Sqlx(source) => {
                tracing::error!(error = %source, "database error");
                Self::internal()
            }
            DbError::Migrate(source) => {
                tracing::error!(error = %source, "database migration failed");
                Self::internal()
            }
        }
    }
}
