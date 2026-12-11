//! End-user wire views: one person's activity, feedback and scores in a project.
use chrono::{DateTime, Utc};
use hyperion_db::repo::end_users::UserAggregate;
use serde::Serialize;

use crate::views::trace::SessionView;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackTallyView {
    pub positive: i64,
    pub negative: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserScoresView {
    pub count: i64,
    pub passed: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    pub external_user_id: String,
    pub trace_count: i64,
    pub session_count: i64,
    pub error_count: i64,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub first_seen_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub last_seen_at: Option<DateTime<Utc>>,
    /// `null` when no trace in the window could be priced; `isCostPartial` says it is a lower bound.
    pub cost_micro_usd: Option<i64>,
    pub is_cost_partial: bool,
    pub tokens_input: i64,
    pub tokens_output: i64,
    pub feedback: FeedbackTallyView,
    pub scores: UserScoresView,
}

impl From<UserAggregate> for UserView {
    fn from(user: UserAggregate) -> Self {
        Self {
            external_user_id: user.external_user_id,
            trace_count: user.trace_count,
            session_count: user.session_count,
            error_count: user.error_count,
            first_seen_at: user.first_seen_at,
            last_seen_at: user.last_seen_at,
            cost_micro_usd: user.cost_micro_usd,
            is_cost_partial: user.is_cost_partial,
            tokens_input: user.tokens_input,
            tokens_output: user.tokens_output,
            feedback: FeedbackTallyView {
                positive: user.feedback_positive,
                negative: user.feedback_negative,
            },
            scores: UserScoresView {
                count: user.score_count,
                passed: user.score_passed,
            },
        }
    }
}

/// A user known to the project who had no activity inside the window: the shape stays complete and
/// the timestamps and cost are `null`.
#[must_use]
pub fn empty_user(external_user_id: &str) -> UserView {
    UserView {
        external_user_id: external_user_id.to_owned(),
        trace_count: 0,
        session_count: 0,
        error_count: 0,
        first_seen_at: None,
        last_seen_at: None,
        cost_micro_usd: None,
        is_cost_partial: false,
        tokens_input: 0,
        tokens_output: 0,
        feedback: FeedbackTallyView {
            positive: 0,
            negative: 0,
        },
        scores: UserScoresView {
            count: 0,
            passed: 0,
        },
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserDetailView {
    #[serde(flatten)]
    pub user: UserView,
    pub recent_sessions: Vec<SessionView>,
}
