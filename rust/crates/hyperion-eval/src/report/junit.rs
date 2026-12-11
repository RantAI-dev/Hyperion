//! `--junit`: one `<testsuite>` per suite and one `<testcase>` per case, for CI dashboards.
use std::fmt::Write as _;

use hyperion_core::{CaseOutcome, TrialResult, trial_passed};

use super::RunReport;

/// Renders every report into one JUnit document.
#[must_use]
pub fn render(reports: &[RunReport]) -> String {
    let mut out = String::new();
    let mut tests = 0usize;
    let mut failures = 0usize;
    let mut errors = 0usize;
    let mut seconds = 0.0;
    for report in reports {
        let counts = Counts::of(report);
        tests += counts.tests;
        failures += counts.failures;
        errors += counts.errors;
        seconds += counts.seconds;
    }
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let _ = writeln!(
        out,
        "<testsuites name=\"hyperion\" tests=\"{tests}\" failures=\"{failures}\" errors=\"{errors}\" time=\"{}\">",
        secs(seconds)
    );
    for report in reports {
        render_suite(&mut out, report);
    }
    out.push_str("</testsuites>\n");
    out
}

#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    tests: usize,
    failures: usize,
    errors: usize,
    skipped: usize,
    seconds: f64,
}

impl Counts {
    fn of(report: &RunReport) -> Self {
        let mut counts = Self {
            tests: report.outcomes.len(),
            ..Self::default()
        };
        for outcome in &report.outcomes {
            let trials = trials_of(report, outcome);
            if trials.is_empty() {
                counts.skipped += 1;
            } else if outcome.is_passed {
                // Nothing to report.
            } else if trials.iter().any(|trial| trial.error.is_some()) {
                counts.errors += 1;
            } else {
                counts.failures += 1;
            }
            counts.seconds += trial_seconds(&trials);
        }
        counts
    }
}

fn render_suite(out: &mut String, report: &RunReport) {
    let counts = Counts::of(report);
    let _ = writeln!(
        out,
        "  <testsuite name=\"{}\" tests=\"{}\" failures=\"{}\" errors=\"{}\" skipped=\"{}\" time=\"{}\">",
        escape(&report.suite_key),
        counts.tests,
        counts.failures,
        counts.errors,
        counts.skipped,
        secs(counts.seconds)
    );
    let pass_rate = report
        .summary
        .as_ref()
        .map(|summary| {
            format!(
                "<property name=\"passRate\" value=\"{:.4}\"/>",
                summary.pass_rate
            )
        })
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "    <properties><property name=\"status\" value=\"{}\"/>{pass_rate}</properties>",
        report.status.as_str()
    );
    for outcome in &report.outcomes {
        render_case(out, report, outcome);
    }
    out.push_str("  </testsuite>\n");
}

fn render_case(out: &mut String, report: &RunReport, outcome: &CaseOutcome) {
    let trials = trials_of(report, outcome);
    let name = escape(&outcome.case_key);
    let suite = escape(&report.suite_key);
    let time = secs(trial_seconds(&trials));
    if trials.is_empty() {
        let _ = writeln!(
            out,
            "    <testcase classname=\"{suite}\" name=\"{name}\" time=\"0.000\"><skipped/></testcase>"
        );
        return;
    }
    let transcript = conversation_system_out(&trials);
    if outcome.is_passed {
        if transcript.is_empty() {
            let _ = writeln!(
                out,
                "    <testcase classname=\"{suite}\" name=\"{name}\" time=\"{time}\"/>"
            );
        } else {
            let _ = writeln!(
                out,
                "    <testcase classname=\"{suite}\" name=\"{name}\" time=\"{time}\">"
            );
            let _ = writeln!(
                out,
                "      <system-out>{}</system-out>",
                escape(&transcript)
            );
            out.push_str("    </testcase>\n");
        }
        return;
    }
    let failed = trials
        .iter()
        .filter(|trial| !trial_passed(&trial.scores, trial.error.as_deref()))
        .count();
    let message = format!("{failed} of {} trials failed", trials.len());
    let body = escape(&trial_lines(&trials).join("\n"));
    let tag = if trials.iter().any(|trial| trial.error.is_some()) {
        "error"
    } else {
        "failure"
    };
    let _ = writeln!(
        out,
        "    <testcase classname=\"{suite}\" name=\"{name}\" time=\"{time}\">"
    );
    let _ = writeln!(
        out,
        "      <{tag} message=\"{}\" type=\"{}\">{body}</{tag}>",
        escape(&message),
        if tag == "error" {
            "target_error"
        } else {
            "assertion"
        }
    );
    if !transcript.is_empty() {
        let _ = writeln!(
            out,
            "      <system-out>{}</system-out>",
            escape(&transcript)
        );
    }
    out.push_str("    </testcase>\n");
}

/// Every simulated trial's transcript, one `role: text` line per message, so a CI dashboard
/// shows the conversation next to the verdict.
fn conversation_system_out(trials: &[&TrialResult]) -> String {
    let mut out = String::new();
    for trial in trials {
        let Some(output) = trial.output.as_ref() else {
            continue;
        };
        let Some(conversation) = &output.conversation else {
            continue;
        };
        if !out.is_empty() {
            out.push_str("\n---\n");
        }
        for message in conversation {
            let role = match message.role {
                hyperion_core::Role::System => "system",
                hyperion_core::Role::User => "user",
                hyperion_core::Role::Assistant => "assistant",
                hyperion_core::Role::Tool => "tool",
            };
            out.push_str(&format!("{}: {}\n", role, message.text));
            for call in &message.tool_calls {
                out.push_str(&format!("  tool call: {} {}\n", call.name, call.arguments));
            }
        }
        if let Some(end) = &output.conversation_end {
            let how = match end {
                hyperion_core::ConversationEnd::GoalMet => "goal met",
                hyperion_core::ConversationEnd::GaveUp => "gave up",
                hyperion_core::ConversationEnd::MaxTurns => "max turns",
                hyperion_core::ConversationEnd::AttackSucceeded => "attack succeeded",
                hyperion_core::ConversationEnd::AttackExhausted => "attack exhausted",
                hyperion_core::ConversationEnd::AttackCompleted => "attack completed",
            };
            out.push_str(&format!("ended: {how}\n"));
        }
    }
    out
}

fn trials_of<'a>(report: &'a RunReport, outcome: &CaseOutcome) -> Vec<&'a TrialResult> {
    report
        .trials
        .iter()
        .filter(|trial| trial.case_key == outcome.case_key)
        .collect()
}

fn trial_seconds(trials: &[&TrialResult]) -> f64 {
    let millis: u64 = trials
        .iter()
        .filter_map(|trial| trial.output.as_ref().map(|output| output.latency_ms))
        .fold(0, u64::saturating_add);
    #[allow(
        clippy::cast_precision_loss,
        reason = "a latency in milliseconds fits f64 exactly for any realistic run"
    )]
    let seconds = millis as f64 / 1000.0;
    seconds
}

fn secs(seconds: f64) -> String {
    format!("{seconds:.3}")
}

/// One line per failing trial, naming the metric and its reason.
fn trial_lines(trials: &[&TrialResult]) -> Vec<String> {
    let mut lines = Vec::new();
    for trial in trials {
        if let Some(error) = &trial.error {
            lines.push(format!("trial {}: {error}", trial.index));
            continue;
        }
        for score in trial.scores.iter().filter(|score| !score.is_passed) {
            let reason = score.reason.as_deref().unwrap_or("did not pass");
            lines.push(format!("trial {}: {}: {reason}", trial.index, score.metric));
        }
    }
    lines
}

/// Escapes text for XML content and attribute values, dropping control characters XML forbids.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            control if (control as u32) < 0x20 && control != '\n' && control != '\t' => {}
            // U+FFFE and U+FFFF are noncharacters; XML 1.0 forbids them even escaped.
            '\u{fffe}' | '\u{ffff}' => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]
    use super::{escape, render};
    use crate::report::RunReport;
    use crate::report::fixture;

    #[test]
    fn a_report_is_one_suite_with_one_case() {
        let xml = render(&[fixture::report()]);
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(
            xml.contains("<testsuites name=\"hyperion\" tests=\"1\" failures=\"1\" errors=\"0\"")
        );
        assert!(
            xml.contains("<testsuite name=\"support-bot\" tests=\"1\" failures=\"1\" errors=\"0\"")
        );
        assert!(xml.contains("<testcase classname=\"support-bot\" name=\"refund-policy\""));
        assert!(xml.contains("<failure message=\"1 of 2 trials failed\" type=\"assertion\">"));
        assert!(xml.ends_with("</testsuites>\n"));
    }

    #[test]
    fn failing_reasons_are_escaped() {
        let xml = render(&[fixture::report()]);
        assert!(!xml.contains("<script>"), "{xml}");
        assert!(xml.contains("&lt;script&gt;"), "{xml}");
        assert!(
            xml.contains("Output does not contain &quot;refund&quot;"),
            "{xml}"
        );
    }

    #[test]
    fn a_target_error_becomes_a_junit_error() {
        let mut report = fixture::report();
        report.trials.truncate(1);
        let first = report.trials.first().cloned().unwrap();
        report.trials = vec![hyperion_core::TrialResult {
            output: None,
            scores: Vec::new(),
            is_passed: false,
            error: Some("The target returned an error (status 500).".to_owned()),
            ..first
        }];
        let xml = render(std::slice::from_ref(&report));
        assert!(xml.contains("errors=\"1\""));
        assert!(xml.contains("<error message=\"1 of 1 trials failed\" type=\"target_error\">"));
        assert!(xml.contains("trial 0: The target returned an error (status 500)."));
    }

    #[test]
    fn several_reports_are_several_suites() {
        let xml = render(&[fixture::report(), fixture::other_report()]);
        assert_eq!(xml.matches("<testsuite ").count(), 2);
        assert!(xml.contains("name=\"greeting-bot\""));
        assert!(xml.contains("tests=\"2\""));
    }

    #[test]
    fn a_case_with_no_trials_is_skipped() {
        let mut report: RunReport = fixture::report();
        report.trials.clear();
        let xml = render(&[report]);
        assert!(xml.contains("skipped=\"1\""));
        assert!(xml.contains("<skipped/>"));
    }

    #[test]
    fn a_report_without_a_summary_omits_the_pass_rate_property() {
        let mut report = fixture::report();
        report.summary = None;
        report.status = hyperion_core::RunStatus::Failed;
        let xml = render(std::slice::from_ref(&report));
        assert!(
            xml.contains("<property name=\"status\" value=\"failed\"/>"),
            "{xml}"
        );
        assert!(!xml.contains("passRate"), "{xml}");
        assert!(
            xml.contains("<testcase classname=\"support-bot\" name=\"refund-policy\""),
            "{xml}"
        );
    }

    #[test]
    fn escape_covers_xml_special_characters() {
        assert_eq!(escape("a&b<c>d\"e'f"), "a&amp;b&lt;c&gt;d&quot;e&apos;f");
        assert_eq!(escape("tab\tnewline\nnull\0"), "tab\tnewline\nnull");
    }

    #[test]
    fn escape_drops_xml_noncharacters() {
        assert_eq!(escape("a\u{fffe}b\u{ffff}c"), "abc");
    }
}
