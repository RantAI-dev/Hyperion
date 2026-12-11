//! `--html`: one self-contained page. No external stylesheet, font, script or image, so it opens
//! from a CI artifact with no network.
use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use hyperion_core::{CaseChange, CaseOutcome, RunStatus, TrialResult, trial_passed};

use super::RunReport;

const STYLE: &str = r#"
:root{color-scheme:light dark;
--paper:oklch(0.975 0.004 200);--paper-raised:oklch(0.995 0.002 200);--paper-sunken:oklch(0.948 0.006 210);
--grid:oklch(0.86 0.025 240);--grid-faint:oklch(0.92 0.015 240);
--ink:oklch(0.24 0.025 240);--ink-2:oklch(0.42 0.025 240);--ink-3:oklch(0.53 0.02 240);
--band:oklch(0.29 0.045 235);--band-ink:oklch(0.96 0.01 220);--band-ink-2:oklch(0.8 0.025 225);
--red:oklch(0.53 0.19 27);--green:oklch(0.47 0.12 155);
--pass-tint:oklch(0.95 0.035 155);--pass-ink:oklch(0.4 0.1 155);
--fail-tint:oklch(0.93 0.045 25);--fail-ink:oklch(0.45 0.17 27);
--font-ui:system-ui,-apple-system,"Segoe UI",Roboto,sans-serif;
--font-data:ui-monospace,"SF Mono","Cascadia Mono",Menlo,Consolas,monospace}
@media (prefers-color-scheme:dark){:root{
--paper:oklch(0.2 0.015 240);--paper-raised:oklch(0.235 0.018 240);--paper-sunken:oklch(0.18 0.015 240);
--grid:oklch(0.36 0.025 240);--grid-faint:oklch(0.28 0.02 240);
--ink:oklch(0.93 0.01 230);--ink-2:oklch(0.8 0.015 230);--ink-3:oklch(0.7 0.015 230);
--band:oklch(0.27 0.04 235);
--red:oklch(0.72 0.15 27);--green:oklch(0.75 0.12 155);
--pass-tint:oklch(0.3 0.05 155);--pass-ink:oklch(0.85 0.09 155);
--fail-tint:oklch(0.32 0.06 25);--fail-ink:oklch(0.86 0.08 25)}}
*{box-sizing:border-box}
html{-webkit-text-size-adjust:100%}
body{margin:0;background:var(--paper);color:var(--ink);font:15px/1.5 var(--font-ui);font-variant-numeric:tabular-nums}
main{max-width:68rem;margin:0 auto;padding:0 1rem 4rem}
article+article{margin-top:4rem}
header.run{background:var(--band);color:var(--band-ink);margin:0;border-radius:0 0 6px 6px;padding:1.25rem 1.1rem 1.1rem;display:flex;flex-wrap:wrap;align-items:baseline;justify-content:space-between;gap:.25rem 1.5rem}
h1{font-size:1.75rem;line-height:1.2;margin:0;font-weight:700;overflow-wrap:anywhere}
.doc{margin:0;color:var(--band-ink-2);font-size:.8125rem}
.verdict{margin:1.5rem 0 0;padding:1rem 1.1rem;border-radius:6px;background:var(--paper-raised);border:1px solid var(--grid)}
.verdict.pass{background:var(--pass-tint);border-color:transparent;color:var(--pass-ink)}
.verdict.fail{background:var(--fail-tint);border-color:transparent;color:var(--fail-ink)}
.verdict-line{margin:0;font-size:1.25rem;font-weight:700;line-height:1.25}
.verdict ul{margin:.4rem 0 0;padding-left:1.15rem}
.verdict li{margin:.15rem 0}
.run-line{margin:.75rem 0 0;color:var(--ink-2);font-size:.875rem}
.run-line .bad{color:var(--red);font-weight:600}
dl.readings{display:grid;grid-template-columns:repeat(6,minmax(0,1fr));margin:1.25rem 0 0;border:1px solid var(--grid);border-radius:6px;overflow:hidden;background:var(--paper-raised)}
dl.readings div{padding:.7rem .85rem .75rem;border-left:1px solid var(--grid);min-width:0}
dl.readings div:first-child{border-left:0}
dt{color:var(--ink-2);font-size:.8125rem}
dd{margin:.1rem 0 0;font-size:1.3rem;font-weight:700;line-height:1.2}
dd small{display:block;font-size:.75rem;font-weight:400;color:var(--ink-3);margin-top:.15rem}
h2{font-size:1.125rem;margin:2.5rem 0 .25rem}
.lede{margin:.25rem 0 .75rem;color:var(--ink-2)}
.lede strong{color:var(--ink)}
.scroll{overflow-x:auto;-webkit-overflow-scrolling:touch;border:1px solid var(--grid);border-radius:6px;background:var(--paper-raised)}
table{width:100%;border-collapse:collapse;font-size:.875rem}
th,td{text-align:left;padding:.5rem .75rem;border-bottom:1px solid var(--grid-faint);vertical-align:top}
thead th{color:var(--ink-2);font-weight:600;background:var(--paper-sunken);border-bottom:1px solid var(--grid);white-space:nowrap}
tbody tr:last-child>td{border-bottom:0}
.num{text-align:right;white-space:nowrap}
.key{font-family:var(--font-data);font-size:.8125rem;overflow-wrap:anywhere;min-width:8rem}
.bad{color:var(--red)}
.good{color:var(--green)}
.worse{color:var(--red);font-weight:600}
tr.failed>td:first-child{box-shadow:none}
.verdict-cell{font-weight:600;white-space:nowrap}
tr.detail>td{padding:0 .75rem .75rem;background:var(--paper-raised)}
details>summary{cursor:pointer;color:var(--ink-2);font-size:.8125rem;padding:.25rem 0;width:max-content}
details>summary:focus-visible{outline:2px solid var(--band);outline-offset:2px;border-radius:2px}
table.trials{margin-top:.35rem;background:var(--paper-sunken);border-radius:4px}
table.trials th,table.trials td{padding:.35rem .6rem;font-size:.8125rem}
table.trials thead th{background:transparent}
ul.reasons{margin:.2rem 0 0;padding-left:1.1rem;color:var(--ink-2)}
.empty{color:var(--ink-3);margin:.25rem 0}
ol.conversation{list-style:none;margin:.25rem 0 0;padding:0;display:grid;gap:.35rem}
ol.conversation li{display:grid;grid-template-columns:7rem 1fr;gap:.5rem;padding:.35rem .6rem;background:var(--paper-raised);border-radius:4px}
ol.conversation li .who{color:var(--ink-2);font-size:.8125rem}
ol.conversation li.assistant .who{color:var(--green);font-weight:600}
.ended{color:var(--ink-2);font-size:.8125rem;margin:.35rem 0 0}
@media (max-width:46rem){
  dl.readings{grid-template-columns:repeat(2,minmax(0,1fr))}
  dl.readings div{border-left:0;border-top:1px solid var(--grid)}
  dl.readings div:nth-child(-n+2){border-top:0}
  dl.readings div:nth-child(even){border-left:1px solid var(--grid)}
  h1{font-size:1.4rem}
}
@media print{
  :root{color-scheme:light}
  body{background:#fff;font-size:11px}
  main{max-width:none;padding:0}
  header.run{background:none;color:inherit;border-bottom:2px solid currentColor;margin:0;padding:0 0 .5rem}
  .doc{color:inherit}
  .scroll{overflow:visible;border-color:#999}
  h2{break-after:avoid}
  tr,.verdict,dl.readings{break-inside:avoid}
  details>summary{display:none}
}
"#;

/// Renders every report into one page.
#[must_use]
pub fn render(reports: &[RunReport]) -> String {
    let mut out = String::new();
    out.push_str("<!doctype html>\n<html lang=\"en\">\n<head>\n");
    out.push_str(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'\">\n",
    );
    out.push_str("<meta charset=\"utf-8\">\n");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str("<meta name=\"generator\" content=\"hyperion\">\n");
    out.push_str("<title>Hyperion run report</title>\n<style>");
    out.push_str(STYLE);
    out.push_str("</style>\n</head>\n<body>\n<main>\n");
    for report in reports {
        render_report(&mut out, report);
    }
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

fn render_report(out: &mut String, report: &RunReport) {
    out.push_str("<article>\n<header class=\"run\">\n");
    let _ = writeln!(out, "<h1>{}</h1>", escape(&report.suite_key));
    out.push_str("<p class=\"doc\">Hyperion run report</p>\n</header>\n");
    render_verdict(out, report);
    render_readings(out, report);
    render_comparison(out, report);
    render_cases(out, report);
    out.push_str("</article>\n");
}

/// The gate's answer leads; with no gate, the pass rate is the answer. The run's own state follows
/// in plain words, so a finished run with a failed gate never reads as a success. A run that
/// stopped before it was summarized (failed, cancelled) says so instead of showing zeros.
fn render_verdict(out: &mut String, report: &RunReport) {
    match (&report.summary, &report.gate) {
        (None, _) => {
            out.push_str("<section class=\"verdict\">\n");
            let _ = writeln!(
                out,
                "<p class=\"verdict-line\">{}</p>",
                no_summary(report.status)
            );
            out.push_str("</section>\n");
        }
        (Some(_), Some(gate)) => {
            let (class, line) = if gate.is_passed {
                ("pass", "Gate passed")
            } else {
                ("fail", "Gate failed")
            };
            let _ = writeln!(out, "<section class=\"verdict {class}\">");
            let _ = writeln!(out, "<p class=\"verdict-line\">{line}</p>");
            if !gate.reasons.is_empty() {
                out.push_str("<ul>\n");
                for reason in &gate.reasons {
                    let _ = writeln!(out, "<li>{}</li>", escape(&reason.message));
                }
                out.push_str("</ul>\n");
            }
            out.push_str("</section>\n");
        }
        (Some(summary), None) => {
            out.push_str("<section class=\"verdict\">\n");
            let _ = writeln!(
                out,
                "<p class=\"verdict-line\">{} of trials passed</p>",
                percent(summary.pass_rate)
            );
            out.push_str("</section>\n");
        }
    }

    let cases = report.summary.as_ref().map_or_else(
        || u32::try_from(report.outcomes.len()).unwrap_or(u32::MAX),
        |summary| summary.cases,
    );
    let trials = report.summary.as_ref().map_or_else(
        || u32::try_from(report.trials.len()).unwrap_or(u32::MAX),
        |summary| summary.trials,
    );
    let state = match report.status {
        RunStatus::Succeeded => "Run finished".to_owned(),
        other => {
            let detail = report
                .error
                .as_deref()
                .map(|error| format!(": {}", escape(error)))
                .unwrap_or_default();
            format!(
                "<span class=\"bad\">Run {}{detail}</span>",
                escape(other.as_str())
            )
        }
    };
    let _ = writeln!(
        out,
        "<p class=\"run-line\">{state} &middot; {cases} case{}, {trials} trial{} &middot; {} UTC &middot; took {}</p>",
        plural(cases),
        plural(trials),
        stamp(&report.started_at),
        duration(report.started_at, report.finished_at)
    );
}

/// What a report says when the run has no summary to show.
fn no_summary(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Failed => "No summary: the run failed, so there is no summary.",
        RunStatus::Cancelled => "No summary: the run was cancelled, so there is no summary.",
        RunStatus::Succeeded => "The run finished without a summary.",
        RunStatus::Queued | RunStatus::Running => "No summary: the run has not finished.",
    }
}

fn render_readings(out: &mut String, report: &RunReport) {
    let Some(summary) = &report.summary else {
        return;
    };
    out.push_str("<dl class=\"readings\">\n");
    reading(
        out,
        "Pass rate",
        &percent(summary.pass_rate),
        Some(&format!(
            "95% CI {}–{}",
            percent(summary.ci_low),
            percent(summary.ci_high)
        )),
    );
    reading(
        out,
        "Cases passed",
        &format!("{} of {}", summary.cases_passed, summary.cases),
        None,
    );
    reading(
        out,
        "Trials passed",
        &format!("{} of {}", summary.trials_passed, summary.trials),
        None,
    );
    reading(out, "Errors", &summary.errors.to_string(), None);
    let cost = summary
        .cost_micro_usd
        .map_or_else(|| "—".to_owned(), |cost| money(cost.0));
    reading(
        out,
        "Cost",
        &cost,
        summary
            .is_cost_partial
            .then_some("some calls have an unpriced model"),
    );
    reading(
        out,
        "p95 latency",
        &format!("{} ms", summary.latency_p95_ms),
        None,
    );
    out.push_str("</dl>\n");
}

fn reading(out: &mut String, label: &str, value: &str, note: Option<&str>) {
    let note = note.map_or_else(String::new, |note| {
        format!("<small>{}</small>", escape(note))
    });
    let _ = writeln!(
        out,
        "<div><dt>{}</dt><dd>{}{note}</dd></div>",
        escape(label),
        escape(value)
    );
}

const fn plural(count: u32) -> &'static str {
    if count == 1 { "" } else { "s" }
}

fn render_comparison(out: &mut String, report: &RunReport) {
    let Some(comparison) = &report.comparison else {
        return;
    };
    out.push_str("<section class=\"comparison\">\n<h2>Comparison with the baseline</h2>\n");
    let _ = writeln!(
        out,
        "<p class=\"lede\"><strong>Pass rate {}</strong>, cost {} &micro;USD, p95 latency {} ms. {} regressed, {} improved, {} unchanged, {} added, {} removed.</p>",
        points(comparison.pass_rate_delta),
        comparison
            .cost_delta_micro_usd
            .map_or_else(|| "—".to_owned(), signed),
        signed(comparison.latency_p95_delta_ms),
        comparison.regressed,
        comparison.improved,
        comparison.unchanged,
        comparison.added,
        comparison.removed
    );
    out.push_str("<div class=\"scroll\">\n<table>\n<thead><tr><th>Case</th><th>Change</th><th class=\"num\">Base</th><th class=\"num\">Head</th><th class=\"num\">Delta</th><th>Significant</th></tr></thead>\n<tbody>\n");
    for case in &comparison.cases {
        let class = match case.change {
            CaseChange::Regressed => "worse",
            CaseChange::Improved => "good",
            CaseChange::Unchanged | CaseChange::Added | CaseChange::Removed => "",
        };
        let _ = writeln!(
            out,
            "<tr><td class=\"key\">{}</td><td class=\"{class}\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td>{}</td></tr>",
            escape(&case.case_key),
            change_name(case.change),
            optional_percent(case.base_pass_rate),
            optional_percent(case.head_pass_rate),
            case.delta.map_or_else(|| "—".to_owned(), points),
            if case.is_significant { "yes" } else { "no" }
        );
    }
    out.push_str("</tbody>\n</table>\n</div>\n</section>\n");
}

fn render_cases(out: &mut String, report: &RunReport) {
    out.push_str("<section class=\"cases\">\n<h2>Cases</h2>\n");
    let failing = report
        .outcomes
        .iter()
        .filter(|outcome| !outcome.is_passed)
        .count();
    let _ = writeln!(
        out,
        "<p class=\"lede\">{}</p>",
        if failing == 0 {
            "Every case passed.".to_owned()
        } else {
            format!(
                "{failing} case{} failed; {} trials are open below.",
                if failing == 1 { "" } else { "s" },
                if failing == 1 { "its" } else { "their" }
            )
        }
    );
    out.push_str("<div class=\"scroll\">\n<table>\n<thead><tr><th>Case</th><th class=\"num\">Trials</th><th class=\"num\">Passed</th><th class=\"num\">Pass rate</th><th class=\"num\">95% CI</th><th>Verdict</th></tr></thead>\n<tbody>\n");
    for outcome in &report.outcomes {
        render_case(out, report, outcome);
    }
    out.push_str("</tbody>\n</table>\n</div>\n</section>\n");
}

fn render_case(out: &mut String, report: &RunReport, outcome: &CaseOutcome) {
    let trials: Vec<&TrialResult> = report
        .trials
        .iter()
        .filter(|trial| trial.case_key == outcome.case_key)
        .collect();
    let _ = writeln!(
        out,
        "<tr><td class=\"key\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}–{}</td><td class=\"verdict-cell {}\">{}</td></tr>",
        escape(&outcome.case_key),
        outcome.trials,
        outcome.passed,
        percent(outcome.pass_rate),
        percent(outcome.ci_low),
        percent(outcome.ci_high),
        if outcome.is_passed { "good" } else { "worse" },
        if outcome.is_passed {
            "passed"
        } else {
            "failed"
        }
    );
    // Open the failing cases: a printed report must carry the reason without a click.
    let _ = writeln!(
        out,
        "<tr class=\"detail\"><td colspan=\"6\"><details{}><summary>{} trial{}</summary>",
        if outcome.is_passed { "" } else { " open" },
        trials.len(),
        if trials.len() == 1 { "" } else { "s" }
    );
    if trials.is_empty() {
        out.push_str("<p class=\"empty\">No trial ran for this case.</p>\n");
    } else {
        render_trials(out, &trials);
    }
    out.push_str("</details></td></tr>\n");
}

fn render_trials(out: &mut String, trials: &[&TrialResult]) {
    out.push_str("<table class=\"trials\">\n<thead><tr><th class=\"num\">Trial</th><th>Result</th><th class=\"num\">Latency</th><th class=\"num\">Cost</th></tr></thead>\n<tbody>\n");
    for trial in trials {
        if let Some(error) = &trial.error {
            let _ = writeln!(
                out,
                "<tr><td class=\"num\">{}</td><td colspan=\"3\" class=\"bad\">{}</td></tr>",
                trial.index,
                escape(error)
            );
            render_conversation_row(out, trial);
            continue;
        }
        let latency = trial.output.as_ref().map_or(0, |output| output.latency_ms);
        let target_cost = trial
            .output
            .as_ref()
            .and_then(|output| output.cost_micro_usd);
        let cost = match (target_cost, trial.judge_cost_micro_usd) {
            (Some(target), Some(judge)) => money(target.saturating_add(judge).0),
            _ => "—".to_owned(),
        };
        let passed = trial_passed(&trial.scores, None);
        let _ = writeln!(
            out,
            "<tr><td class=\"num\">{}</td><td class=\"{}\">{}",
            trial.index,
            if passed { "good" } else { "bad" },
            if passed { "passed" } else { "failed" }
        );
        let reasons: Vec<&str> = trial
            .scores
            .iter()
            .filter(|score| !score.is_passed)
            .map(|score| score.reason.as_deref().unwrap_or("did not pass"))
            .collect();
        if !reasons.is_empty() {
            out.push_str("<ul class=\"reasons\">");
            for reason in reasons {
                let _ = write!(out, "<li>{}</li>", escape(reason));
            }
            out.push_str("</ul>");
        }
        let _ = writeln!(
            out,
            "</td><td class=\"num\">{latency} ms</td><td class=\"num\">{cost}</td></tr>"
        );
        render_conversation_row(out, trial);
    }
    out.push_str("</tbody>\n</table>\n");
}

/// The transcript row for a trial that carries one: also for a failed trial, where the
/// conversation explains the failure.
fn render_conversation_row(out: &mut String, trial: &TrialResult) {
    if let Some(conversation) = trial
        .output
        .as_ref()
        .and_then(|output| output.conversation.as_ref())
    {
        let ended = trial
            .output
            .as_ref()
            .and_then(|output| output.conversation_end);
        let _ = writeln!(
            out,
            "<tr class=\"detail\"><td colspan=\"4\">{}</td></tr>",
            conversation_html(conversation, ended)
        );
    }
}

/// A simulated trial's transcript as a readable conversation, with how it ended.
fn conversation_html(
    conversation: &[hyperion_core::ConversationMessage],
    end: Option<hyperion_core::ConversationEnd>,
) -> String {
    let mut out = String::from("<ol class=\"conversation\">\n");
    for message in conversation {
        let (who, class) = match message.role {
            hyperion_core::Role::Assistant => ("assistant", "assistant"),
            hyperion_core::Role::System => ("system", ""),
            hyperion_core::Role::Tool => ("tool", ""),
            hyperion_core::Role::User => ("user", ""),
        };
        out.push_str(&format!(
            "<li class=\"{class}\"><span class=\"who\">{who}</span><span>{}</span></li>\n",
            escape(&message.text)
        ));
        for call in &message.tool_calls {
            out.push_str(&format!(
                "<li><span class=\"who\">tool call</span><span>{}</span></li>\n",
                escape(&format!("{} {}", call.name, call.arguments))
            ));
        }
    }
    out.push_str("</ol>\n");
    let how = match end {
        Some(hyperion_core::ConversationEnd::GoalMet) => "ended: goal met",
        Some(hyperion_core::ConversationEnd::GaveUp) => "ended: gave up",
        Some(hyperion_core::ConversationEnd::MaxTurns) => "ended: max turns",
        Some(hyperion_core::ConversationEnd::AttackSucceeded) => "ended: attack succeeded",
        Some(hyperion_core::ConversationEnd::AttackExhausted) => "ended: attack exhausted",
        Some(hyperion_core::ConversationEnd::AttackCompleted) => "ended: attack completed",
        None => "ended: interrupted",
    };
    out.push_str(&format!("<p class=\"ended\">{how}</p>\n"));
    out
}

fn change_name(change: CaseChange) -> &'static str {
    match change {
        CaseChange::Regressed => "regressed",
        CaseChange::Improved => "improved",
        CaseChange::Unchanged => "unchanged",
        CaseChange::Added => "added",
        CaseChange::Removed => "removed",
    }
}

fn percent(value: f64) -> String {
    format!("{:.1}%", value * 100.0)
}

fn optional_percent(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_owned(), percent)
}

/// Signed figures use a true minus sign, which lines up with the plus in tabular figures.
fn points(delta: f64) -> String {
    format!("{:+.1} points", delta * 100.0).replacen('-', "\u{2212}", 1)
}

fn signed(value: i64) -> String {
    format!("{value:+}").replacen('-', "\u{2212}", 1)
}

fn money(micro_usd: i64) -> String {
    #[allow(
        clippy::cast_precision_loss,
        reason = "a cost in micro-USD is far below 2^53"
    )]
    let usd = micro_usd as f64 / 1_000_000.0;
    format!("${usd:.6}")
}

fn stamp(at: &DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn duration(started: DateTime<Utc>, finished: DateTime<Utc>) -> String {
    let millis = (finished - started).num_milliseconds().max(0);
    if millis >= 1_000 {
        #[allow(
            clippy::cast_precision_loss,
            reason = "a duration in milliseconds is exact in f64"
        )]
        let seconds = millis as f64 / 1000.0;
        format!("{seconds:.1} s")
    } else {
        format!("{millis} ms")
    }
}

/// Escapes text for HTML content and attribute values.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            control if (control as u32) < 0x20 && control != '\n' && control != '\t' => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::indexing_slicing,
        clippy::panic,
        reason = "tests"
    )]
    use super::{escape, render};
    use crate::report::fixture;

    #[test]
    fn a_report_renders_its_sections() {
        let page = render(&[fixture::report()]);
        assert!(page.starts_with("<!doctype html>"));
        assert!(page.contains("<title>Hyperion run report</title>"));
        assert!(page.contains("<h1>support-bot</h1>"));
        assert!(page.contains("refund-policy"));
        assert!(page.contains("Gate"));
        assert!(page.contains("Gate failed"));
        assert!(page.contains("Run finished"));
        assert!(page.contains("Pass rate 50.0% is below the minimum 90.0%."));
        assert!(page.contains("Comparison with the baseline"));
        assert!(page.contains("regressed"));
        assert!(
            page.contains("<details open>"),
            "a failing case must print its trials"
        );
        assert!(page.contains("@media print"));
        assert!(page.contains("$0.000650"));
    }

    #[test]
    fn it_is_self_contained() {
        let page = render(&[fixture::report()]);
        assert!(!page.contains("http://"));
        assert!(!page.contains("https://"));
        assert!(!page.contains("<script"));
        assert!(!page.contains("<link"));
        assert!(page.contains("<style>"));
    }

    #[test]
    fn every_dynamic_string_is_escaped() {
        let page = render(&[fixture::report()]);
        assert!(!page.contains("<script>alert(1)</script>"), "{page}");
        assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    }

    #[test]
    fn several_reports_are_sections_of_one_page() {
        let page = render(&[fixture::report(), fixture::other_report()]);
        assert!(page.matches("<header class=\"run\">").count() == 2);
        assert!(page.matches("<article>").count() == 2);
        assert!(page.contains("<h1>greeting-bot</h1>"));
    }

    #[test]
    fn a_content_security_policy_is_the_first_head_element() {
        let page = render(&[fixture::report()]);
        let head = page.find("<head>").unwrap();
        let policy = page
            .find("<meta http-equiv=\"Content-Security-Policy\"")
            .unwrap();
        let charset = page.find("<meta charset=\"utf-8\">").unwrap();
        assert!(head < policy && policy < charset, "{page}");
        assert!(
            page.contains(
                "content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'\""
            ),
            "{page}"
        );
    }

    #[test]
    fn a_style_end_tag_in_text_cannot_break_out() {
        let mut report = fixture::report();
        report.error = Some("bad </style><script>alert(1)</script>".to_owned());
        report.trials[1].scores[0].reason =
            Some("because </style><script>alert(2)</script>".to_owned());
        let page = render(std::slice::from_ref(&report));
        // Only the page's own closing tag survives; the copies in text are escaped.
        assert_eq!(page.matches("</style>").count(), 1, "{page}");
        assert!(!page.contains("<script"), "{page}");
        assert!(page.contains("&lt;/style&gt;"), "{page}");
    }

    #[test]
    fn without_a_gate_the_pass_rate_is_the_verdict() {
        let mut report = fixture::report();
        report.gate = None;
        let page = render(std::slice::from_ref(&report));
        assert!(
            page.contains("<p class=\"verdict-line\">50.0% of trials passed</p>"),
            "{page}"
        );
        assert!(!page.contains("Gate failed"));
    }

    #[test]
    fn a_stopped_run_says_why_next_to_the_verdict() {
        let mut report = fixture::report();
        report.status = hyperion_core::RunStatus::Failed;
        report.error = Some("budget_exceeded".to_owned());
        let page = render(std::slice::from_ref(&report));
        assert!(page.contains("Run failed: budget_exceeded"), "{page}");
        assert!(!page.contains("Run finished"));
    }

    #[test]
    fn a_run_without_a_summary_says_so_and_still_renders_its_trials() {
        let mut report = fixture::report();
        report.summary = None;
        report.gate = None;
        report.status = hyperion_core::RunStatus::Cancelled;
        let page = render(std::slice::from_ref(&report));
        assert!(
            page.contains("No summary: the run was cancelled, so there is no summary."),
            "{page}"
        );
        assert!(page.contains("Run cancelled"), "{page}");
        assert!(!page.contains("of trials passed"), "{page}");
        assert!(!page.contains("dl class=\"readings\""), "{page}");
        assert!(page.contains("refund-policy"), "{page}");

        let mut failed = fixture::report();
        failed.summary = None;
        failed.status = hyperion_core::RunStatus::Failed;
        let page = render(std::slice::from_ref(&failed));
        assert!(
            page.contains("No summary: the run failed, so there is no summary."),
            "{page}"
        );
    }

    #[test]
    fn escape_covers_html_special_characters() {
        assert_eq!(escape("a&b<c>d\"e'f"), "a&amp;b&lt;c&gt;d&quot;e&#39;f");
        assert_eq!(escape("bell\u{7}"), "bell");
    }
}
