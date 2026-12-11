//! The SCIM content type on the way in and out, and its query extractor. A SCIM body is accepted
//! as `application/scim+json` or `application/json`; every response is `application/scim+json`.

use axum::body::Bytes;
use axum::extract::{FromRequest, FromRequestParts, Query, Request};
use axum::http::header::{CONTENT_TYPE, HeaderValue};
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::current_request_id;
use crate::state::AppState;

use super::error::{SCIM_MEDIA_TYPE, ScimError, ScimResult};

/// A success body with the SCIM media type and the request id.
pub struct ScimJson<T>(pub T);

impl<T: Serialize> IntoResponse for ScimJson<T> {
    fn into_response(self) -> Response {
        let bytes = match serde_json::to_vec(&self.0) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::error!(error = %error, "SCIM response could not be serialised");
                return ScimError::internal().into_response();
            }
        };
        let request_id = current_request_id();
        let mut response = (bytes,).into_response();
        let headers = response.headers_mut();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static(SCIM_MEDIA_TYPE));
        if let Ok(value) = HeaderValue::from_str(&request_id) {
            headers.insert("x-request-id", value);
        }
        response
    }
}

/// A JSON body that accepts the two SCIM media types and rejects anything else with 415.
pub struct ScimBody<T>(pub T);

fn is_scim_content_type(value: &str) -> bool {
    let media = value.split(';').next().unwrap_or("").trim();
    media.eq_ignore_ascii_case(SCIM_MEDIA_TYPE) || media.eq_ignore_ascii_case("application/json")
}

impl<T, S> FromRequest<S> for ScimBody<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ScimError;

    async fn from_request(request: Request, state: &S) -> ScimResult<Self> {
        let accepted = request
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(is_scim_content_type);
        if !accepted {
            return Err(ScimError::unsupported_media_type());
        }
        let bytes = Bytes::from_request(request, state)
            .await
            .map_err(|_| ScimError::invalid_value("The request body could not be read."))?;
        let value = serde_json::from_slice(&bytes)
            .map_err(|_| ScimError::invalid_value("The request body is not valid SCIM JSON."))?;
        Ok(Self(value))
    }
}

/// Query parameters, with a SCIM error on a malformed value.
pub struct ScimQuery<T>(pub T);

impl<T> FromRequestParts<AppState> for ScimQuery<T>
where
    T: DeserializeOwned + Send,
{
    type Rejection = ScimError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ScimResult<Self> {
        match Query::<T>::from_request_parts(parts, state).await {
            Ok(Query(value)) => Ok(Self(value)),
            Err(_) => Err(ScimError::invalid_value("A query parameter is not valid.")),
        }
    }
}
