//! `--html`: one self-contained page. No external stylesheet, font, script or image, so it opens
//! from a CI artifact with no network.
use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use hyperion_core::{CaseChange, CaseOutcome, RunStatus, TrialResult, trial_passed};

use super::RunReport;

const STYLE: &str = r#"
:root{--ink:#1b1b1f;--muted:#5b5b66;--line:#d9d9e0;--surface:#ffffff;--sunken:#f6f6f8;--good:#1a7f37;--bad:#b42318}
*{box-sizing:border-box}
body{margin:0;background:var(--surface);color:var(--ink);font:14px/1.5 ui-sans-serif,system-ui,-apple-system,"Segoe UI",sans-serif}
main{max-width:72rem;margin:0 auto;padding:2rem 1.5rem 4rem}
h1{font-size:1.6rem;margin:.1rem 0 .3rem}
h2{font-size:1.1rem;margin:2.25rem 0 .75rem;padding-bottom:.35rem;border-bottom:1px solid var(--line)}
h3{font-size:.95rem;margin:1rem 0 .35rem}
p{margin:.35rem 0}
.meta,.eyebrow,dt{color:var(--muted)}
.eyebrow{font-size:.75rem;letter-spacing:.08em;text-transform:uppercase;margin:0}
.badge{display:inline-block;padding:.1rem .55rem;border-radius:999px;font-size:.78rem;font-weight:600}
.badge.pass{background:#e6f4ea;color:var(--good)}
.badge.fail{background:#fdecea;color:var(--bad)}
.good{color:var(--good)}
.bad{color:var(--bad)}
.stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(9.5rem,1fr));gap:.75rem;margin:1.25rem 0 0;padding:0}
.stats div{background:var(--sunken);border:1px solid var(--line);border-radius:.5rem;padding:.6rem .75rem}
.stats dt{font-size:.72rem;letter-spacing:.04em;text-transform:uppercase}
.stats dd{margin:.15rem 0 0;font-size:1.05rem;font-weight:600;font-variant-numeric:tabular-nums}
table{width:100%;border-collapse:collapse;margin:.5rem 0 0;font-variant-numeric:tabular-nums}
th,td{text-align:left;padding:.4rem .5rem;border-bottom:1px solid var(--line);vertical-align:top}
th{font-size:.75rem;letter-spacing:.04em;text-transform:uppercase;color:var(--muted);font-weight:600}
td.num,th.num{text-align:right}
tr.detail>td{padding:0 .5rem .6rem;border-bottom:1px solid var(--line)}
details{margin:.2rem 0}
summary{cursor:pointer;color:var(--muted);padding:.15rem 0}
table.trials{margin-top:.35rem;background:var(--sunken);border-radius:.4rem}
table.trials th,table.trials td{border-bottom:1px solid #e7e7ec;padding:.3rem .5rem;font-size:.85rem}
ul.reasons{margin:.2rem 0 0;padding-left:1.1rem}
ul.reasons li{font-size:.85rem}
ul.gate{margin:.35rem 0 0;padding-left:1.1rem}
section.gate{border-left:3px solid var(--line);padding-left:.9rem;margin-top:1.5rem}
section.gate.pass{border-left-color:var(--good)}
section.gate.fail{border-left-color:var(--bad)}
@media print{
  body{font-size:11px}
  main{max-width:none;padding:0}
  h2{break-after:avoid}
  tr,section{break-inside:avoid}
  details>summary{display:none}
  details>*{display:block}
  .no-print{display:none}
}
"#;

/// Renders every report into one page.
#[must_use]
pub fn render(reports: &[RunReport]) -> String {
    let mut out = String::new();
    out.push_str("<!doctype html>\n<html lang=\"en\">\n<head>\n");
    out.push_str(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:\">\n",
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
    let suite = escape(&report.suite_key);
    let status = report.status.as_str();
    let _ = writeln!(out, "<header class=\"run\">");
    let _ = writeln!(out, "<p class=\"eyebrow\">Hyperion run report</p>");
    let _ = writeln!(out, "<h1>{suite}</h1>");
    let _ = writeln!(
        out,
        "<p class=\"meta\"><span class=\"badge {}\">{}</span> started {} &middot; finished {} &middot; took {}</p>",
        if report.status == RunStatus::Succeeded {
            "pass"
        } else {
            "fail"
        },
        escape(&capitalise(status)),
        stamp(&report.started_at),
        stamp(&report.finished_at),
        duration(report.started_at, report.finished_at)
    );
    if let Some(error) = &report.error {
        let _ = writeln!(out, "<p class=\"bad\">Run error: {}</p>", escape(error));
    }
    out.push_str("</header>\n");

    render_stats(out, report);
    render_gate(out, report);
    render_comparison(out, report);
    render_cases(out, report);
}

fn render_stats(out: &mut String, report: &RunReport) {
    let summary = &report.summary;
    out.push_str("<dl class=\"stats\">\n");
    stat(
        out,
        "Cases passed",
        &format!("{} / {}", summary.cases_passed, summary.cases),
    );
    stat(
        out,
        "Trials passed",
        &format!("{} / {}", summary.trials_passed, summary.trials),
    );
    stat(
        out,
        "Pass rate",
        &format!(
            "{} ({}–{})",
            percent(summary.pass_rate),
            percent(summary.ci_low),
            percent(summary.ci_high)
        ),
    );
    stat(out, "Errors", &summary.errors.to_string());
    stat(out, "Cost", &money(summary.cost_micro_usd.0));
    stat(
        out,
        "p95 latency",
        &format!("{} ms", summary.latency_p95_ms),
    );
    out.push_str("</dl>\n");
}

fn stat(out: &mut String, label: &str, value: &str) {
    let _ = writeln!(
        out,
        "<div><dt>{}</dt><dd>{}</dd></div>",
        escape(label),
        escape(value)
    );
}

fn render_gate(out: &mut String, report: &RunReport) {
    let Some(gate) = &report.gate else {
        return;
    };
    let _ = writeln!(
        out,
        "<section class=\"gate {}\">",
        if gate.is_passed { "pass" } else { "fail" }
    );
    out.push_str("<h2>Gate</h2>\n");
    let verdict = if gate.is_passed { "Passed" } else { "Failed" };
    let _ = writeln!(
        out,
        "<p><span class=\"badge {}\">{verdict}</span></p>",
        if gate.is_passed { "pass" } else { "fail" }
    );
    if !gate.reasons.is_empty() {
        out.push_str("<ul class=\"gate\">\n");
        for reason in &gate.reasons {
            let _ = writeln!(out, "<li>{}</li>", escape(&reason.message));
        }
        out.push_str("</ul>\n");
    }
    out.push_str("</section>\n");
}

fn render_comparison(out: &mut String, report: &RunReport) {
    let Some(comparison) = &report.comparison else {
        return;
    };
    out.push_str("<section class=\"comparison\">\n<h2>Comparison with the baseline</h2>\n");
    let _ = writeln!(
        out,
        "<p>Pass rate {} &middot; cost {} &micro;USD &middot; p95 latency {} ms</p>",
        points(comparison.pass_rate_delta),
        signed(comparison.cost_delta_micro_usd),
        signed(comparison.latency_p95_delta_ms)
    );
    let _ = writeln!(
        out,
        "<p class=\"meta\">{} regressed &middot; {} improved &middot; {} unchanged &middot; {} added &middot; {} removed</p>",
        comparison.regressed,
        comparison.improved,
        comparison.unchanged,
        comparison.added,
        comparison.removed
    );
    out.push_str("<table>\n<thead><tr><th>Case</th><th>Change</th><th class=\"num\">Base</th><th class=\"num\">Head</th><th class=\"num\">Delta</th><th>Significant</th></tr></thead>\n<tbody>\n");
    for case in &comparison.cases {
        let class = match case.change {
            CaseChange::Regressed => "bad",
            CaseChange::Improved => "good",
            CaseChange::Unchanged | CaseChange::Added | CaseChange::Removed => "",
        };
        let _ = writeln!(
            out,
            "<tr><td>{}</td><td class=\"{class}\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td>{}</td></tr>",
            escape(&case.case_key),
            change_name(case.change),
            optional_percent(case.base_pass_rate),
            optional_percent(case.head_pass_rate),
            case.delta.map_or_else(|| "—".to_owned(), points),
            if case.is_significant { "yes" } else { "no" }
        );
    }
    out.push_str("</tbody>\n</table>\n</section>\n");
}

fn render_cases(out: &mut String, report: &RunReport) {
    out.push_str("<section class=\"cases\">\n<h2>Cases</h2>\n");
    out.push_str("<table>\n<thead><tr><th>Case</th><th class=\"num\">Trials</th><th class=\"num\">Passed</th><th class=\"num\">Pass rate</th><th>95% CI</th><th>Verdict</th></tr></thead>\n<tbody>\n");
    for outcome in &report.outcomes {
        render_case(out, report, outcome);
    }
    out.push_str("</tbody>\n</table>\n</section>\n");
}

fn render_case(out: &mut String, report: &RunReport, outcome: &CaseOutcome) {
    let trials: Vec<&TrialResult> = report
        .trials
        .iter()
        .filter(|trial| trial.case_key == outcome.case_key)
        .collect();
    let _ = writeln!(
        out,
        "<tr><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td><td>{}–{}</td><td><span class=\"badge {}\">{}</span></td></tr>",
        escape(&outcome.case_key),
        outcome.trials,
        outcome.passed,
        percent(outcome.pass_rate),
        percent(outcome.ci_low),
        percent(outcome.ci_high),
        if outcome.is_passed { "pass" } else { "fail" },
        if outcome.is_passed {
            "passed"
        } else {
            "failed"
        }
    );
    // Open the failing cases: a printed report must carry the reason without a click.
    let _ = writeln!(
        out,
        "<tr class=\"detail\"><td colspan=\"6\"><details{}><summary>{} trial(s)</summary>",
        if outcome.is_passed { "" } else { " open" },
        trials.len()
    );
    if trials.is_empty() {
        out.push_str("<p class=\"meta\">No trial ran for this case.</p>\n");
    } else {
        render_trials(out, &trials);
    }
    out.push_str("</details></td></tr>\n");
}

fn render_trials(out: &mut String, trials: &[&TrialResult]) {
    out.push_str("<table class=\"trials\">\n<thead><tr><th class=\"num\">#</th><th>Result</th><th class=\"num\">Latency</th><th class=\"num\">Cost</th></tr></thead>\n<tbody>\n");
    for trial in trials {
        if let Some(error) = &trial.error {
            let _ = writeln!(
                out,
                "<tr><td class=\"num\">{}</td><td colspan=\"3\" class=\"bad\">{}</td></tr>",
                trial.index,
                escape(error)
            );
            continue;
        }
        let latency = trial.output.as_ref().map_or(0, |output| output.latency_ms);
        let target_cost = trial
            .output
            .as_ref()
            .map_or(0, |output| output.cost_micro_usd.0);
        let cost = target_cost.saturating_add(trial.judge_cost_micro_usd.0);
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
            "</td><td class=\"num\">{latency} ms</td><td class=\"num\">{}</td></tr>",
            money(cost)
        );
    }
    out.push_str("</tbody>\n</table>\n");
}

fn capitalise(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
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

fn points(delta: f64) -> String {
    format!("{:+.1} points", delta * 100.0)
}

fn signed(value: i64) -> String {
    format!("{value:+}")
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
    at.format("%Y-%m-%d %H:%M:%S UTC").to_string()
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
        assert!(page.contains("Failed"));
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
                "content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:\""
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
    fn escape_covers_html_special_characters() {
        assert_eq!(escape("a&b<c>d\"e'f"), "a&amp;b&lt;c&gt;d&quot;e&#39;f");
        assert_eq!(escape("bell\u{7}"), "bell");
    }
}
