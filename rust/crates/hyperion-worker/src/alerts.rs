//! The body one alert channel receives: a Slack Block Kit message, or a PagerDuty Events API v2
//! event. Rendering lives here, apart from the handler, so the message shape can be read and tested
//! without a database or a socket.
//!
//! Only facts the event already carries are shown. Nothing here reads the channel's destination,
//! and no field of the provider's answer is ever included.

use hyperion_providers::alerts::{
    SLACK_FIELD_MAX, SLACK_HEADER_MAX, SLACK_TEXT_MAX, escape_slack, truncate_slack,
};
use serde_json::{Value, json};

pub use hyperion_providers::alerts::pagerduty_offered;

/// The page in Hyperion an event points at, when the deployment's public URL is configured. An
/// event that names a run, a scan or a trace links to that object; an SLO has no page of its own,
/// so its alert opens the alerts tab; feedback without a trace falls back to the review queue.
#[must_use]
pub fn event_link(
    event_type: &str,
    data: &Value,
    project_id: uuid::Uuid,
    public_url: Option<&str>,
) -> Option<String> {
    let base = public_url?;
    let page = match event_type {
        "slo.breached" | "slo.recovered" => format!("/p/{project_id}/monitors?tab=alerts"),
        "run.completed" | "run.regressed" => match id(data, "runId") {
            Some(run) => format!("/p/{project_id}/runs/{run}"),
            None => format!("/p/{project_id}/runs"),
        },
        "redteam.finding_found" => match id(data, "scanId") {
            Some(scan) => format!("/p/{project_id}/redteam/{scan}"),
            None => format!("/p/{project_id}/redteam"),
        },
        "feedback.received" => match id(data, "traceId") {
            Some(trace) => format!("/p/{project_id}/traces/{trace}"),
            None => format!("/p/{project_id}/review"),
        },
        _ => return None,
    };
    Some(format!("{base}{page}"))
}

/// A Slack incoming-webhook body: a one-line `text` for notifications, and Block Kit blocks with
/// the facts and a button back into Hyperion. Every interpolated value is escaped for mrkdwn and
/// truncated to Slack's limits, because a feedback comment is end-user input.
#[must_use]
pub fn slack_body(event_type: &str, data: &Value, link: Option<&str>) -> Value {
    let summary = summary(event_type, data);
    let header = block_text(&summary);
    let mut blocks = vec![json!({
        "type": "header",
        "text": {"type": "plain_text", "text": header},
    })];
    let facts = facts(event_type, data);
    if !facts.is_empty() {
        blocks.push(json!({
            "type": "section",
            "fields": facts
                .iter()
                .map(|(label, value)| json!({
                    "type": "mrkdwn",
                    "text": field_text(label, value),
                }))
                .collect::<Vec<_>>(),
        }));
    }
    if let Some(link) = link {
        blocks.push(json!({
            "type": "actions",
            "elements": [{
                "type": "button",
                "text": {"type": "plain_text", "text": "Open in Hyperion"},
                "url": link,
            }],
        }));
    }
    let fallback = format!("{summary} — {}", fallback_line(event_type, data));
    json!({"text": text_block(&fallback), "blocks": blocks})
}

/// A header: escaped, then cut to Slack's 150-character limit.
fn block_text(text: &str) -> String {
    truncate_slack(&escape_slack(text), SLACK_HEADER_MAX)
}

/// A section field: escaped, then cut so the label and value together fit 2000 characters.
fn field_text(label: &str, value: &str) -> String {
    let text = format!("*{label}*\n{}", escape_slack(value));
    truncate_slack(&text, SLACK_FIELD_MAX)
}

/// The notification fallback: escaped, then cut to Slack's 3000-character limit.
fn text_block(text: &str) -> String {
    truncate_slack(&escape_slack(text), SLACK_TEXT_MAX)
}

/// A PagerDuty Events API v2 body, or `None` when no trigger or resolve is right for this event.
///
/// `slo.recovered` resolves the incident `slo.breached` opened with the same `dedup_key`, so the
/// incident closes itself. A finding below `high` does not page anyone.
#[must_use]
pub fn pagerduty_body(
    routing_key: &str,
    event_type: &str,
    data: &Value,
    link: Option<&str>,
) -> Option<Value> {
    let dedup_key = pagerduty_dedup_key(event_type, data)?;
    if event_type == "slo.recovered" {
        return Some(json!({
            "routing_key": routing_key,
            "event_action": "resolve",
            "dedup_key": dedup_key,
        }));
    }
    if !pagerduty_triggers(event_type, data) {
        return None;
    }
    let mut payload = json!({
        "summary": summary(event_type, data),
        "source": "hyperion",
        "severity": pagerduty_severity(event_type, data),
        "component": component(event_type),
        "group": group(data),
        "class": event_type,
        "custom_details": data,
    });
    if let Some(link) = link
        && let Some(object) = payload.as_object_mut()
    {
        object.insert(
            "links".to_owned(),
            json!([{"href": link, "text": "Open in Hyperion"}]),
        );
    }
    Some(json!({
        "routing_key": routing_key,
        "event_action": "trigger",
        "dedup_key": dedup_key,
        "payload": payload,
    }))
}

/// The stable PagerDuty key for an event. A recovery uses the key its breach used, and a repeat
/// scan of the same target with the same finding count is still a new scan, so the scan id is in it.
#[must_use]
pub fn pagerduty_dedup_key(event_type: &str, data: &Value) -> Option<String> {
    match event_type {
        "slo.breached" | "slo.recovered" => {
            Some(format!("hyperion-slo-alert-{}", text(data, "alertId")))
        }
        "run.regressed" => Some(format!("hyperion-run-regressed-{}", text(data, "runId"))),
        "redteam.finding_found" => Some(format!("hyperion-redteam-scan-{}", text(data, "scanId"))),
        _ => None,
    }
}

fn pagerduty_triggers(event_type: &str, data: &Value) -> bool {
    match event_type {
        "slo.breached" | "run.regressed" => true,
        "redteam.finding_found" => matches!(
            data.get("severity").and_then(Value::as_str),
            Some("high" | "critical")
        ),
        _ => false,
    }
}

fn pagerduty_severity(event_type: &str, data: &Value) -> &'static str {
    match event_type {
        // A breached objective is what pages the on-call engineer.
        "slo.breached" => "critical",
        "run.regressed" => "error",
        "redteam.finding_found" => {
            if data.get("severity").and_then(Value::as_str) == Some("critical") {
                "critical"
            } else {
                "error"
            }
        }
        _ => "info",
    }
}

fn component(event_type: &str) -> &'static str {
    if event_type.starts_with("slo.") {
        "slo"
    } else if event_type.starts_with("redteam.") {
        "redteam"
    } else {
        "run"
    }
}

/// PagerDuty groups related alerts on a target or a suite when the event names one.
fn group(data: &Value) -> String {
    for field in ["targetId", "suiteId", "sloId", "scanId"] {
        let value = text(data, field);
        if !value.is_empty() && value != "null" {
            return value;
        }
    }
    "hyperion".to_owned()
}

/// A header a person reads. Never a raw sign or an internal enum: a feedback value becomes
/// "Negative" or "Positive", a run status becomes a sentence, and a plugin's `snake_case` name is
/// spaced out.
fn summary(event_type: &str, data: &Value) -> String {
    match event_type {
        "slo.breached" => titled("SLO breached", &text(data, "name")),
        "slo.recovered" => titled("SLO recovered", &text(data, "name")),
        "run.completed" => {
            let status = status_word(&text(data, "status"));
            match text(data, "suiteKey") {
                suite if suite.is_empty() => format!("Run {status}"),
                suite => format!("Run of {suite} {status}"),
            }
        }
        "run.regressed" => match text(data, "suiteKey") {
            suite if suite.is_empty() => "Run regressed".to_owned(),
            suite => format!("Run of {suite} regressed"),
        },
        "redteam.finding_found" => {
            let count = text(data, "findings");
            let noun = if count == "1" { "finding" } else { "findings" };
            let severity = text(data, "severity");
            let mut header = if severity.is_empty() {
                format!("{count} red-team {noun}")
            } else {
                format!("{count} {severity} red-team {noun}")
            };
            let plugin = pretty(&text(data, "plugin"));
            if !plugin.is_empty() {
                header.push_str(&format!(": {plugin}"));
            }
            header
        }
        "feedback.received" => {
            let mood = mood(data.get("value").and_then(Value::as_i64));
            match text(data, "targetKey") {
                target if target.is_empty() => format!("{mood} feedback received"),
                target => format!("{mood} feedback on {target}"),
            }
        }
        other => format!("Hyperion event: {other}"),
    }
}

/// `Heading: name`, or just the heading when the name is absent.
fn titled(heading: &str, name: &str) -> String {
    if name.is_empty() {
        heading.to_owned()
    } else {
        format!("{heading}: {name}")
    }
}

fn status_word(status: &str) -> &'static str {
    match status {
        "succeeded" => "succeeded",
        "failed" => "failed",
        "cancelled" => "cancelled",
        _ => "finished",
    }
}

fn mood(value: Option<i64>) -> &'static str {
    match value {
        Some(value) if value < 0 => "Negative",
        Some(value) if value > 0 => "Positive",
        _ => "New",
    }
}

/// `pii_leak` reads as `Pii leak`; an internal identifier is never shown with its underscores.
fn pretty(value: &str) -> String {
    let spaced = value.replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn fallback_line(event_type: &str, data: &Value) -> String {
    facts(event_type, data)
        .into_iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The key facts of one event, as label/value pairs. A fact the event does not carry (feedback on
/// a trace with no target) is left out rather than shown as an empty field.
fn facts(event_type: &str, data: &Value) -> Vec<(&'static str, String)> {
    let mut facts = event_facts(event_type, data);
    facts.retain(|(_, value)| !value.trim().is_empty());
    facts
}

fn event_facts(event_type: &str, data: &Value) -> Vec<(&'static str, String)> {
    match event_type {
        "slo.breached" | "slo.recovered" => vec![
            (
                "Value",
                number(
                    data.get("value"),
                    data.get("indicator").and_then(Value::as_str),
                ),
            ),
            (
                "Objective",
                format!(
                    "{} {}",
                    comparator(data.get("comparator").and_then(Value::as_str)),
                    number(
                        data.get("objective"),
                        data.get("indicator").and_then(Value::as_str)
                    )
                ),
            ),
            ("Indicator", text(data, "indicator")),
            ("Window", format!("{} minutes", text(data, "windowMinutes"))),
        ],
        "run.completed" | "run.regressed" => vec![
            ("Suite", text(data, "suiteKey")),
            ("Status", status_word(&text(data, "status")).to_owned()),
            ("Pass rate", pass_rate(data)),
            ("Gate", gate(data)),
        ],
        "redteam.finding_found" => vec![
            ("Severity", text(data, "severity")),
            ("Plugin", pretty(&text(data, "plugin"))),
            ("Findings", text(data, "findings")),
        ],
        "feedback.received" => vec![
            (
                "Sentiment",
                mood(data.get("value").and_then(Value::as_i64)).to_owned(),
            ),
            (
                "Comment",
                data.get("comment")
                    .and_then(Value::as_str)
                    .unwrap_or("none")
                    .to_owned(),
            ),
            ("Target", text(data, "targetKey")),
            ("Trace", text(data, "traceId")),
        ],
        _ => Vec::new(),
    }
}

/// A JSON value as text, or `""` when it is absent.
fn text(data: &Value, field: &str) -> String {
    match data.get(field) {
        Some(Value::String(value)) => value.clone(),
        Some(Value::Null) | None => String::new(),
        Some(value) => value.to_string(),
    }
}

/// A field that names an object, or `None` when the event does not carry it.
fn id(data: &Value, field: &str) -> Option<String> {
    match text(data, field) {
        value if value.is_empty() || value == "null" => None,
        value => Some(value),
    }
}

/// A metric with its unit, from the SLO's indicator name.
fn number(value: Option<&Value>, indicator: Option<&str>) -> String {
    let Some(Value::Number(number)) = value else {
        return "no data".to_owned();
    };
    let rendered = match number.as_f64() {
        Some(value) if value.fract() == 0.0 => format!("{value:.0}"),
        Some(value) => format!("{value:.2}"),
        None => number.to_string(),
    };
    if indicator == Some("latency_p95_ms") {
        format!("{rendered} ms")
    } else {
        rendered
    }
}

fn comparator(value: Option<&str>) -> &'static str {
    match value {
        Some("lte") => "<=",
        _ => ">=",
    }
}

fn pass_rate(data: &Value) -> String {
    data.get("summary")
        .and_then(|summary| summary.get("passRate"))
        .and_then(Value::as_f64)
        .map_or_else(
            || "no summary".to_owned(),
            |rate| format!("{:.1}%", rate * 100.0),
        )
}

fn gate(data: &Value) -> String {
    match data.get("gateResult") {
        Some(gate) if !gate.is_null() => match gate.get("isPassed").and_then(Value::as_bool) {
            Some(true) => "passed".to_owned(),
            Some(false) => "failed".to_owned(),
            None => "unknown".to_owned(),
        },
        _ => "no gate".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::*;

    fn slo_data() -> Value {
        json!({
            "sloId": "01930000-0000-7000-8000-000000000001",
            "alertId": "01930000-0000-7000-8000-000000000002",
            "name": "Checkout latency",
            "indicator": "latency_p95_ms",
            "comparator": "lte",
            "objective": 800.0,
            "value": 1200.0,
            "windowMinutes": 60,
        })
    }

    #[test]
    fn a_slack_slo_message_carries_the_value_the_objective_and_the_link() {
        let body = slack_body(
            "slo.breached",
            &slo_data(),
            Some("https://hyperion.example/p/abc/monitors?tab=alerts"),
        );
        assert!(body["text"].as_str().unwrap().contains("SLO breached"));
        let blocks = body["blocks"].as_array().unwrap();
        let facts = blocks[1]["fields"].as_array().unwrap();
        let joined = facts
            .iter()
            .map(|field| field["text"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("1200 ms"), "{joined}");
        assert!(joined.contains("&lt;= 800 ms"), "{joined}");
        assert_eq!(
            blocks[2]["elements"][0]["url"],
            "https://hyperion.example/p/abc/monitors?tab=alerts"
        );
    }

    #[test]
    fn end_user_text_is_escaped_in_every_slack_block() {
        // A feedback comment can name a channel, and would ping everyone if sent verbatim.
        let comment = "<!channel> see <https://evil.example|this>";
        let data = json!({
            "feedbackId": "f",
            "traceId": "abc",
            "value": -1,
            "comment": comment,
            "targetKey": "support-bot",
        });
        let body = slack_body("feedback.received", &data, None);
        let blocks = body["blocks"].as_array().unwrap();
        let header = blocks[0]["text"]["text"].as_str().unwrap();
        assert_eq!(header, "Negative feedback on support-bot");
        let fields = blocks[1]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|field| field["text"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(fields.contains("&lt;!channel&gt;"), "{fields}");
        assert!(
            fields.contains("&lt;https://evil.example|this&gt;"),
            "{fields}"
        );
        assert!(!fields.contains("<!channel>"), "{fields}");
        assert!(!fields.contains("<https://evil.example"), "{fields}");
        let text = body["text"].as_str().unwrap();
        assert!(!text.contains("<!channel>"), "{text}");
    }

    #[test]
    fn long_values_are_truncated_to_slack_limits() {
        let name = "N".repeat(200);
        let data = json!({
            "alertId": "a",
            "name": name,
            "indicator": "error_rate",
            "comparator": "lte",
            "objective": 0.1,
            "value": 0.5,
            "windowMinutes": 60,
        });
        let body = slack_body("slo.breached", &data, None);
        let blocks = body["blocks"].as_array().unwrap();
        let header = blocks[0]["text"]["text"].as_str().unwrap();
        assert_eq!(header.chars().count(), SLACK_HEADER_MAX);
        assert!(header.ends_with('…'));

        let comment = "<".repeat(2_000);
        let data = json!({"feedbackId": "f", "traceId": "abc", "value": 1, "comment": comment});
        let body = slack_body("feedback.received", &data, None);
        let blocks = body["blocks"].as_array().unwrap();
        for field in blocks[1]["fields"].as_array().unwrap() {
            let text = field["text"].as_str().unwrap();
            assert!(text.chars().count() <= SLACK_FIELD_MAX, "{}", text.len());
            assert!(!text.ends_with("&lt"), "a split entity renders literally");
        }
        let fallback = body["text"].as_str().unwrap();
        assert!(fallback.chars().count() <= SLACK_TEXT_MAX);
        assert!(fallback.ends_with('…'));
    }

    #[test]
    fn a_fact_the_event_does_not_carry_is_left_out() {
        let data =
            json!({"traceId": "4bf92f3577b34da6a3ce929d0e0e4736", "value": -1, "comment": "slow"});
        let body = slack_body("feedback.received", &data, None);
        let labels: Vec<&str> = body["blocks"][1]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|field| field["text"].as_str().unwrap())
            .collect();
        assert!(
            labels.iter().all(|field| !field.starts_with("*Target*")),
            "{labels:?}"
        );
        let text = body["text"].as_str().unwrap();
        assert!(!text.contains("Target"), "{text}");
    }

    #[test]
    fn headers_are_written_for_a_person() {
        let cases = [
            (
                json!({"feedbackId": "f", "traceId": "t", "value": -1, "targetKey": "support-bot"}),
                "Negative feedback on support-bot",
            ),
            (
                json!({"feedbackId": "f", "traceId": "t", "value": 1}),
                "Positive feedback received",
            ),
            (
                json!({"runId": "r", "suiteKey": "checkout", "status": "failed"}),
                "Run of checkout failed",
            ),
            (
                json!({"runId": "r", "suiteKey": "checkout"}),
                "Run of checkout regressed",
            ),
            (
                json!({"scanId": "s", "findings": 2, "severity": "critical", "plugin": "pii_leak"}),
                "2 critical red-team findings: Pii leak",
            ),
        ];
        let event = [
            "feedback.received",
            "feedback.received",
            "run.completed",
            "run.regressed",
            "redteam.finding_found",
        ];
        for ((data, expected), event_type) in cases.into_iter().zip(event) {
            let body = slack_body(event_type, &data, None);
            let header = body["blocks"][0]["text"]["text"].as_str().unwrap();
            assert_eq!(header, expected, "{event_type}");
        }
    }

    #[test]
    fn links_point_at_the_object_the_event_names() {
        let project = uuid::Uuid::now_v7();
        let base = Some("https://hyperion.example");
        let link =
            |event_type: &str, data: Value| event_link(event_type, &data, project, base).unwrap();
        assert_eq!(
            link("run.regressed", json!({"runId": "r1"})),
            format!("https://hyperion.example/p/{project}/runs/r1")
        );
        assert_eq!(
            link("redteam.finding_found", json!({"scanId": "s1"})),
            format!("https://hyperion.example/p/{project}/redteam/s1")
        );
        assert_eq!(
            link("feedback.received", json!({"traceId": "t1"})),
            format!("https://hyperion.example/p/{project}/traces/t1")
        );
        assert_eq!(
            link("feedback.received", json!({})),
            format!("https://hyperion.example/p/{project}/review")
        );
        assert_eq!(
            link("slo.breached", json!({"alertId": "a1"})),
            format!("https://hyperion.example/p/{project}/monitors?tab=alerts")
        );
        // Without a run id the button still opens the list, not a broken path.
        assert_eq!(
            link("run.completed", json!({})),
            format!("https://hyperion.example/p/{project}/runs")
        );
    }

    #[test]
    fn a_breach_and_its_recovery_share_the_pagerduty_dedup_key() {
        let data = slo_data();
        let trigger = pagerduty_body("key", "slo.breached", &data, None).unwrap();
        let resolve = pagerduty_body("key", "slo.recovered", &data, None).unwrap();
        assert_eq!(trigger["event_action"], "trigger");
        assert_eq!(resolve["event_action"], "resolve");
        assert_eq!(trigger["dedup_key"], resolve["dedup_key"]);
        assert_eq!(
            trigger["dedup_key"],
            "hyperion-slo-alert-01930000-0000-7000-8000-000000000002"
        );
        assert_eq!(trigger["payload"]["severity"], "critical");
    }

    #[test]
    fn only_high_and_critical_findings_page() {
        let mut data =
            json!({"scanId": "s", "findings": 2, "severity": "medium", "plugin": "pii_leak"});
        assert!(pagerduty_body("key", "redteam.finding_found", &data, None).is_none());
        data["severity"] = json!("high");
        let body = pagerduty_body("key", "redteam.finding_found", &data, None).unwrap();
        assert_eq!(body["payload"]["severity"], "error");
        data["severity"] = json!("critical");
        let body = pagerduty_body("key", "redteam.finding_found", &data, None).unwrap();
        assert_eq!(body["payload"]["severity"], "critical");
        assert_eq!(body["dedup_key"], "hyperion-redteam-scan-s");
    }

    #[test]
    fn events_pagerduty_does_not_offer_have_no_body() {
        for event_type in ["run.completed", "feedback.received", "unknown.event"] {
            assert!(!pagerduty_offered(event_type));
            assert!(pagerduty_body("key", event_type, &json!({}), None).is_none());
        }
    }

    #[test]
    fn a_run_message_shows_the_pass_rate_and_the_gate() {
        let data = json!({
            "runId": "01930000-0000-7000-8000-000000000003",
            "suiteKey": "checkout",
            "status": "succeeded",
            "summary": {"passRate": 0.875},
            "gateResult": {"isPassed": false, "reasons": []},
        });
        let body = slack_body("run.regressed", &data, None);
        let blocks = body["blocks"].as_array().unwrap();
        let joined = blocks[1]["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|field| field["text"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("87.5%"), "{joined}");
        assert!(joined.contains("failed"), "{joined}");
    }
}
