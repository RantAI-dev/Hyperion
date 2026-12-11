//! A scripted backend for the tool tests: it records every request and answers from a script,
//! then with `{"ok": true}` once the script runs out.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::http::StatusCode;
use rmcp::model::CallToolResult;
use serde_json::{Value, json};

use crate::backend::{Backend, BackendError};

/// One recorded request: method, path and query, body.
pub(crate) type Call = (String, String, Option<Value>);

pub(crate) const PROJECT: &str = "proj-1";

pub(crate) enum Reply {
    Ok(StatusCode, Value),
    Fail(String),
}

#[derive(Clone, Default)]
pub(crate) struct Fake {
    calls: Arc<Mutex<Vec<Call>>>,
    script: Arc<Mutex<VecDeque<Reply>>>,
}

impl Fake {
    pub(crate) fn with(replies: Vec<Reply>) -> Self {
        Self {
            script: Arc::new(Mutex::new(replies.into())),
            ..Self::default()
        }
    }

    pub(crate) fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl Backend for Fake {
    async fn request(
        &self,
        method: &str,
        path_and_query: &str,
        _auth: Option<&str>,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), BackendError> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_owned(), path_and_query.to_owned(), body));
        match self.script.lock().unwrap().pop_front() {
            Some(Reply::Ok(status, value)) => Ok((status, value)),
            Some(Reply::Fail(reason)) => Err(BackendError::transport(reason)),
            None => Ok((StatusCode::OK, json!({"ok": true}))),
        }
    }
}

pub(crate) fn text(result: &CallToolResult) -> String {
    format!("{:?}", result.content)
}

pub(crate) fn is_error(result: &CallToolResult) -> bool {
    result.is_error == Some(true)
}
