//! `hyperion gate`: re-evaluate a saved run against thresholds, offline, with the same exit codes.
use std::path::PathBuf;

use clap::Args;
use hyperion_core::{GateReasonCode, GateSpec, compare, evaluate_gate};

use crate::exit;
use hyperion_eval::report::json;

#[derive(Debug, Args)]
pub struct GateArgs {
    /// A JSON report written by `hyperion eval run --out`.
    #[arg(value_name = "REPORT")]
    pub report: PathBuf,
    /// A report to compare against; defaults to the comparison saved in the report.
    #[arg(long, value_name = "REPORT")]
    pub baseline: Option<PathBuf>,
    /// Minimum trial pass rate, 0 to 1.
    #[arg(long, value_name = "RATE")]
    pub min_pass_rate: Option<f64>,
    /// Maximum number of regressed cases.
    #[arg(long, value_name = "N")]
    pub max_regressions: Option<u32>,
}

pub fn run(args: GateArgs) -> u8 {
    match execute(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("hyperion gate: {message}");
            exit::USAGE
        }
    }
}

fn execute(args: &GateArgs) -> Result<u8, String> {
    if let Some(rate) = args.min_pass_rate
        && !(0.0..=1.0).contains(&rate)
    {
        return Err("--min-pass-rate must be between 0 and 1".to_owned());
    }
    let report = json::read(&args.report)?;
    let comparison = match &args.baseline {
        Some(path) => {
            let base = json::read(path)?;
            let (Some(base_summary), Some(head_summary)) = (&base.summary, &report.summary) else {
                return Err(format!(
                    "{}: a report to compare has no summary",
                    args.report.display()
                ));
            };
            Some(compare(
                base_summary,
                &base.outcomes,
                head_summary,
                &report.outcomes,
            ))
        }
        None => report.comparison.clone(),
    };
    let spec = GateSpec {
        min_pass_rate: args.min_pass_rate,
        max_regressions: args.max_regressions,
        ..GateSpec::default()
    };
    let required = hyperion_eval::required_keys(&report);
    // The status decides first: a run that did not succeed cannot pass a gate, summary or not.
    if report.status != hyperion_core::RunStatus::Succeeded {
        println!("gate: failed");
        println!(
            "  run_not_successful  The run {} before it finished, so the gate cannot pass.",
            report.status.as_str()
        );
        return Ok(exit::GATE_FAILED);
    }
    let Some(summary) = &report.summary else {
        println!("gate: failed");
        println!(
            "  run_not_successful  The run finished without a summary, so the gate cannot pass."
        );
        return Ok(exit::GATE_FAILED);
    };
    let result = evaluate_gate(
        &spec,
        summary,
        &report.outcomes,
        &required,
        comparison.as_ref(),
    );
    if let Some(comparison) = &comparison {
        println!(
            "comparison: {} regressed, {} improved, {} unchanged, {} added, {} removed",
            comparison.regressed,
            comparison.improved,
            comparison.unchanged,
            comparison.added,
            comparison.removed
        );
    }
    if result.is_passed {
        println!("gate: passed");
        return Ok(exit::OK);
    }
    println!("gate: failed");
    for reason in &result.reasons {
        println!("  {}  {}", code_name(reason.code), reason.message);
    }
    Ok(exit::GATE_FAILED)
}

/// The `snake_case` name of a reason code, as the JSON report spells it.
fn code_name(code: GateReasonCode) -> &'static str {
    match code {
        GateReasonCode::NoGate => "no_gate",
        GateReasonCode::RunNotSuccessful => "run_not_successful",
        GateReasonCode::PassRateBelowMinimum => "pass_rate_below_minimum",
        GateReasonCode::TooManyRegressions => "too_many_regressions",
        GateReasonCode::RequiredCaseFailed => "required_case_failed",
        GateReasonCode::CostAboveMaximum => "cost_above_maximum",
        GateReasonCode::LatencyAboveMaximum => "latency_above_maximum",
        GateReasonCode::MetricBelowMinimum => "metric_below_minimum",
        GateReasonCode::MetricMissing => "metric_missing",
        GateReasonCode::TemplateChanged => "template_changed",
    }
}
