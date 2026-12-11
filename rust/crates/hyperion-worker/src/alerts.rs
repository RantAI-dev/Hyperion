//! The body one alert channel receives: a Slack Block Kit message, or a PagerDuty Events API v2
//! event. Rendering lives here, apart from the handler, so the message shape can be read and tested
//! without a database or a socket.
//!
//! Only facts the event already carries are shown. Nothing here reads the channel's destination,
//! and no field of the provider's answer is ever included.

use serde_json::{Value, json};

/// The page in Hyperion an event points at, when the deployment's public URL is configured.
#[must_use]
pub fn event_link(
    event_type: &str,
    data: &Value,
    project_id: uuid::Uuid,
    public_url: Option<&str>,
) -> Option<String> {
    let base = public_url?;
    let page = match event_type {
        "slo.breached" | "slo.recovered" => format!("/p/{project_id}/monitors"),
        "run.completed" | "run.regressed" => {
            format!("/p/{project_id}/runs/{}", text(data, "runId"))
        }
        "redteam.finding_found" => {
            format!("/p/{project_id}/redteam/{}", text(data, "scanId"))
        }
        "feedback.received" => format!("/p/{project_id}/traces"),
        _ => return None,
    };
    Some(format!("{base}{page}"))
}

/// A Slack incoming-webhook body: a one-line `text` for notifications, and Block Kit blocks with
/// the facts and a button back into Hyperion.
#[must_use]
pub fn slack_body(event_type: &str, data: &Value, link: Option<&str>) -> Value {
    let summary = summary(event_type, data);
    let mut blocks = vec![json!({
        "type": "header",
        "text": {"type": "plain_text", "text": summary},
    })];
    let facts = facts(event_type, data);
    if !facts.is_empty() {
        blocks.push(json!({
            "type": "section",
            "fields": facts
                .iter()
                .map(|(label, value)| json!({"type": "mrkdwn", "text": format!("*{label}*\n{value}")}))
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
    json!({"text": fallback, "blocks": blocks})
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

/// True when this event is one a PagerDuty channel is offered.
#[must_use]
pub fn pagerduty_offered(event_type: &str) -> bool {
    matches!(
        event_type,
        "slo.breached" | "slo.recovered" | "run.regressed" | "redteam.finding_found"
    )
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

fn summary(event_type: &str, data: &Value) -> String {
    match event_type {
        "slo.breached" => format!("SLO breached: {}", text(data, "name")),
        "slo.recovered" => format!("SLO recovered: {}", text(data, "name")),
        "run.completed" => format!("Run {}: {}", text(data, "status"), text(data, "suiteKey")),
        "run.regressed" => format!("Run regressed: {}", text(data, "suiteKey")),
        "redteam.finding_found" => format!(
            "{} red-team finding(s): {} ({})",
            text(data, "findings"),
            text(data, "plugin"),
            text(data, "severity"),
        ),
        "feedback.received" => format!("Feedback {} received", text(data, "value")),
        other => format!("Hyperion event: {other}"),
    }
}

fn fallback_line(event_type: &str, data: &Value) -> String {
    facts(event_type, data)
        .into_iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The key facts of one event, as label/value pairs.
fn facts(event_type: &str, data: &Value) -> Vec<(&'static str, String)> {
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
            ("Status", text(data, "status")),
            ("Pass rate", pass_rate(data)),
            ("Gate", gate(data)),
        ],
        "redteam.finding_found" => vec![
            ("Severity", text(data, "severity")),
            ("Plugin", text(data, "plugin")),
            ("Findings", text(data, "findings")),
        ],
        "feedback.received" => vec![
            ("Value", text(data, "value")),
            (
                "Comment",
                data.get("comment")
                    .and_then(Value::as_str)
                    .unwrap_or("none")
                    .to_owned(),
            ),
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
            Some("https://hyperion.example/p/abc/monitors"),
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
        assert!(joined.contains("<= 800 ms"), "{joined}");
        assert_eq!(
            blocks[2]["elements"][0]["url"],
            "https://hyperion.example/p/abc/monitors"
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
