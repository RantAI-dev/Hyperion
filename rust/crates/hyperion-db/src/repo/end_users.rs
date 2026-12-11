//! End users: the people behind a project's traces, grouped by `external_user_id`.
//!
//! A user is the set of production traces that carry the same external id inside a time window.
//! A trace without that id is not a user. The aggregate answers what the users screen asks: how
//! much a user talked, what it cost, how they judged it, and how their scores came out.
use chrono::{DateTime, SecondsFormat, Utc};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;

/// The order of the users list. Every order breaks ties on the external id so a cursor is stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserSort {
    LastSeen,
    Cost,
    Traces,
    NegativeFeedback,
}

impl UserSort {
    /// The wire value, or `None` for one this endpoint does not offer.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "last_seen" => Some(Self::LastSeen),
            "cost" => Some(Self::Cost),
            "traces" => Some(Self::Traces),
            "negative_feedback" => Some(Self::NegativeFeedback),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LastSeen => "last_seen",
            Self::Cost => "cost",
            Self::Traces => "traces",
            Self::NegativeFeedback => "negative_feedback",
        }
    }

    /// The expression the list sorts by, as a numeric so every order shares one cursor type. A cost
    /// with no priced trace sorts below every real cost.
    const fn sort_expression(self) -> &'static str {
        match self {
            Self::LastSeen => "extract(epoch from a.last_seen_at)",
            Self::Cost => "coalesce(a.cost_micro_usd, -1)::numeric",
            Self::Traces => "a.trace_count::numeric",
            Self::NegativeFeedback => "coalesce(f.negative, 0)::numeric",
        }
    }
}

/// What a users list may narrow on; each is optional and combines with AND.
#[derive(Debug, Clone, Copy)]
pub struct UserFilters<'a> {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    /// The window values as the request named them, for the cursor fingerprint. `None` means the
    /// caller omitted it and the default was used.
    pub from_param: Option<DateTime<Utc>>,
    pub to_param: Option<DateTime<Utc>>,
    /// A prefix of the external id, matched exactly from the start (no wildcards).
    pub prefix: Option<&'a str>,
    /// The target an embed token pins every list to.
    pub target_key: Option<&'a str>,
    pub sort: UserSort,
}

/// One user's activity in the window.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UserAggregate {
    pub external_user_id: String,
    pub trace_count: i64,
    pub session_count: i64,
    pub error_count: i64,
    pub first_seen_at: Option<DateTime<Utc>>,
    pub last_seen_at: Option<DateTime<Utc>>,
    /// `None` when no trace in the window could be priced.
    pub cost_micro_usd: Option<i64>,
    pub is_cost_partial: bool,
    pub tokens_input: i64,
    pub tokens_output: i64,
    pub feedback_positive: i64,
    pub feedback_negative: i64,
    pub score_count: i64,
    pub score_passed: i64,
    /// The numeric the page sorted on, as text so no precision is lost in a float.
    pub sort_value: String,
}

/// Where the last page ended: the sort value and external id of its last row, plus the query the
/// cursor was issued for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserCursor {
    pub sort: UserSort,
    pub value: String,
    pub external_user_id: String,
    /// A short hash of the requested window, prefix, sort and pinned target.
    pub fingerprint: String,
    /// The window resolved on the first page, so later pages do not move with `now()`.
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

impl UserCursor {
    /// Opaque to clients: hex of the JSON `[sort, value, externalUserId, fingerprint, from, to]`.
    #[must_use]
    pub fn encode(&self) -> String {
        let parts = [
            self.sort.as_str().to_owned(),
            self.value.clone(),
            self.external_user_id.clone(),
            self.fingerprint.clone(),
            self.from.to_rfc3339_opts(SecondsFormat::Micros, true),
            self.to.to_rfc3339_opts(SecondsFormat::Micros, true),
        ];
        // Serializing six strings cannot fail.
        let json = serde_json::to_vec(&parts).unwrap_or_default();
        hex::encode(json)
    }

    /// Decodes a cursor, or `InvalidCursor` for anything this module did not produce, a value that
    /// is not numeric, or another query's fingerprint.
    ///
    /// # Errors
    /// `DbError::InvalidCursor` when the value is not hex, is not the expected JSON, names another
    /// sort or query, or carries a sort value that is not a number.
    pub fn decode(raw: &str, sort: UserSort, fingerprint: &str) -> Result<Self, DbError> {
        let bytes = hex::decode(raw).map_err(|_| DbError::InvalidCursor)?;
        let parts: Vec<String> =
            serde_json::from_slice(&bytes).map_err(|_| DbError::InvalidCursor)?;
        let mut parts = parts.into_iter();
        let stored_sort = parts.next().ok_or(DbError::InvalidCursor)?;
        let value = parts.next().ok_or(DbError::InvalidCursor)?;
        let external_user_id = parts.next().ok_or(DbError::InvalidCursor)?;
        let stored_fingerprint = parts.next().ok_or(DbError::InvalidCursor)?;
        let from = parts.next().ok_or(DbError::InvalidCursor)?;
        let to = parts.next().ok_or(DbError::InvalidCursor)?;
        if parts.next().is_some()
            || UserSort::parse(&stored_sort) != Some(sort)
            || stored_fingerprint != fingerprint
            || !is_numeric(&value)
        {
            return Err(DbError::InvalidCursor);
        }
        let from = DateTime::parse_from_rfc3339(&from)
            .map_err(|_| DbError::InvalidCursor)?
            .with_timezone(&Utc);
        let to = DateTime::parse_from_rfc3339(&to)
            .map_err(|_| DbError::InvalidCursor)?
            .with_timezone(&Utc);
        Ok(Self {
            sort,
            value,
            external_user_id,
            fingerprint: stored_fingerprint,
            from,
            to,
        })
    }
}

/// A sort value this module wrote: a short decimal number, never `NaN`, `inf` or another
/// expression.
fn is_numeric(value: &str) -> bool {
    if value.is_empty() || value.len() > 64 {
        return false;
    }
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'.' || byte == b'-')
        && value.parse::<f64>().is_ok_and(f64::is_finite)
}

/// Binds a cursor to the whole query so a page from another window or prefix is refused.
#[must_use]
pub fn query_fingerprint(filters: &UserFilters<'_>) -> String {
    let mut hasher = Sha256::new();
    // The request's own window values: two calls that both omit them use the same default query,
    // even though `from`/`to` resolve a few milliseconds apart.
    for at in [filters.from_param, filters.to_param] {
        match at {
            Some(at) => hasher.update(at.to_rfc3339_opts(SecondsFormat::Micros, true).as_bytes()),
            None => hasher.update(b"-"),
        }
        hasher.update(b"\0");
    }
    hasher.update(filters.prefix.unwrap_or("").as_bytes());
    hasher.update(b"\0");
    hasher.update(filters.target_key.unwrap_or("").as_bytes());
    hasher.update(b"\0");
    hasher.update(filters.sort.as_str().as_bytes());
    // Eight bytes are plenty to tell two queries apart and keep the cursor short.
    let digest = hasher.finalize();
    hex::encode(digest.get(..8).unwrap_or(&digest))
}

/// The aggregate over a window, sorting and paging by the chosen order. `limit` is the page size
/// already clamped by the caller; one extra row is read to know whether another page follows.
///
/// # Errors
/// `DbError::InvalidCursor` for a cursor this module did not make; a driver error otherwise.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    filters: &UserFilters<'_>,
    limit: i64,
    cursor: Option<&str>,
) -> Result<(Vec<UserAggregate>, Option<String>), DbError> {
    let fingerprint = query_fingerprint(filters);
    let after = cursor
        .map(|raw| UserCursor::decode(raw, filters.sort, &fingerprint))
        .transpose()?;
    let (after_value, after_id) = match &after {
        Some(cursor) => (
            Some(cursor.value.as_str()),
            Some(cursor.external_user_id.as_str()),
        ),
        None => (None, None),
    };
    let (from, to) = after.as_ref().map_or((filters.from, filters.to), |cursor| {
        (cursor.from, cursor.to)
    });
    let query = list_query(filters.sort);
    let rows = sqlx::query_as::<_, UserAggregate>(sqlx::AssertSqlSafe(query))
        .bind(org_id)
        .bind(project_id)
        .bind(from)
        .bind(to)
        .bind(filters.target_key)
        .bind(filters.prefix)
        .bind(after_value)
        .bind(after_id)
        .bind(limit + 1)
        .fetch_all(&mut *conn)
        .await?;
    let mut rows = rows;
    let has_more = i64::try_from(rows.len()).unwrap_or(0) > limit;
    if has_more {
        rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    }
    let next = if has_more {
        rows.last().map(|row| {
            UserCursor {
                sort: filters.sort,
                value: row.sort_value.clone(),
                external_user_id: row.external_user_id.clone(),
                fingerprint: fingerprint.clone(),
                from,
                to,
            }
            .encode()
        })
    } else {
        None
    };
    Ok((rows, next))
}

/// One user's aggregate over the window, or `None` when this project never saw the id.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    external_user_id: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    target_key: Option<&str>,
) -> Result<Option<UserAggregate>, DbError> {
    let query = get_query();
    let row = sqlx::query_as::<_, UserAggregate>(sqlx::AssertSqlSafe(query))
        .bind(org_id)
        .bind(project_id)
        .bind(from)
        .bind(to)
        .bind(target_key)
        .bind(external_user_id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(row)
}

/// Whether the project has ever seen the id, whatever the window. It tells an unknown user from a
/// known one who did nothing inside the window.
///
/// # Errors
/// A driver error.
pub async fn exists(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    external_user_id: &str,
    target_key: Option<&str>,
) -> Result<bool, DbError> {
    let found = sqlx::query_scalar::<_, bool>(
        "select exists (
           select 1 from traces
           where org_id = $1 and project_id = $2 and external_user_id = $3
             and ($4::text is null or target_key = $4)
         )",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(external_user_id)
    .bind(target_key)
    .fetch_one(&mut *conn)
    .await?;
    Ok(found)
}

fn list_query(sort: UserSort) -> String {
    format!(
        "select * from ({}) s
         where ($7::numeric is null
                or s.sort_value::numeric < $7::numeric
                or (s.sort_value::numeric = $7::numeric and s.external_user_id > $8::text))
         order by s.sort_value::numeric desc, s.external_user_id asc
         limit $9",
        select_query(sort.sort_expression())
    )
}

fn get_query() -> String {
    format!(
        "select * from ({}) s where s.external_user_id = $6::text",
        select_query("a.last_seen_at")
    )
}

/// The shared CTE: aggregate the window's traces, then attach feedback and scores per user.
fn select_query(sort_value: &str) -> String {
    format!(
        "with t as (
           select external_user_id, session_id, status, cost_micro_usd, is_cost_partial,
                  tokens_input, tokens_output, started_at, trace_id
           from traces
           where org_id = $1 and project_id = $2
             and external_user_id is not null
             and started_at >= $3 and started_at < $4
             and ($5::text is null or target_key = $5)
             and ($6::text is null or left(external_user_id, char_length($6)) = $6)
         ),
         agg as (
           select external_user_id,
             count(*)::bigint as trace_count,
             count(*) filter (where status = 'error')::bigint as error_count,
             min(started_at) as first_seen_at,
             max(started_at) as last_seen_at,
             sum(cost_micro_usd)::bigint as cost_micro_usd,
             coalesce(bool_or(is_cost_partial), false)
               or count(*) filter (where cost_micro_usd is null) > 0 as is_cost_partial,
             sum(tokens_input)::bigint as tokens_input,
             sum(tokens_output)::bigint as tokens_output
           from t
           group by external_user_id
         ),
         sess as (
           select external_user_id, count(distinct session_id)::bigint as session_count
           from t
           where session_id is not null
           group by external_user_id
         ),
         fb as (
           select t.external_user_id,
             count(*) filter (where f.value = 1)::bigint as positive,
             count(*) filter (where f.value = -1)::bigint as negative
           from t
           join feedback f
             on f.org_id = $1 and f.project_id = $2 and f.trace_id = t.trace_id
           group by t.external_user_id
         ),
         sc as (
           select external_user_id,
             count(*)::bigint as score_count,
             count(*) filter (where is_passed)::bigint as score_passed
           from (
             select t.external_user_id, s.id, s.is_passed
             from t
             join scores s
               on s.org_id = $1 and s.project_id = $2 and s.trace_id = t.trace_id
             union all
             select sessions.external_user_id, s.id, s.is_passed
             from (select distinct external_user_id, session_id from t
                   where session_id is not null) sessions
             join scores s
               on s.org_id = $1 and s.project_id = $2 and s.session_id = sessions.session_id
              and s.online_evaluator_id is not null
           ) matched
           group by external_user_id
         )
         select a.external_user_id, a.trace_count, coalesce(ss.session_count, 0)::bigint as session_count,
                a.error_count, a.first_seen_at, a.last_seen_at, a.cost_micro_usd, a.is_cost_partial,
                a.tokens_input, a.tokens_output,
                coalesce(fb.positive, 0)::bigint as feedback_positive,
                coalesce(fb.negative, 0)::bigint as feedback_negative,
                coalesce(sc.score_count, 0)::bigint as score_count,
                coalesce(sc.score_passed, 0)::bigint as score_passed,
                ({sort_value})::text as sort_value
         from agg a
         left join sess ss on ss.external_user_id = a.external_user_id
         left join fb on fb.external_user_id = a.external_user_id
         left join sc on sc.external_user_id = a.external_user_id"
    )
}
