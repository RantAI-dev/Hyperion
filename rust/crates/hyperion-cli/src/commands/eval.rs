//! `hyperion eval run`: load suites, build the target and judge, run, print, write reports.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use clap::Args;
use hyperion_core::{GateSpec, RunStatus, SuiteSpec};
use hyperion_eval::{EvalError, RunPlan, RunReport, Runner, finish};
use hyperion_providers::{
    CachedJudge, CachedTarget, ChatModel, ChatModelConfig, EgressPolicy, EnvSecrets, FsCache,
    Judge, LlmJudge, PriceTable, ResponseCache, Target, TargetConfig, build_client, build_target,
};
use serde::Deserialize;

use crate::exit;
use crate::filter;
use crate::loader::{self, LoadedSuite};
use crate::progress::Progress;
use crate::report::{html, json, junit};

/// Where cached responses live when neither `--cache-dir` nor `--no-cache` is given.
const DEFAULT_CACHE_DIR: &str = ".hyperion/cache";

#[derive(Debug, Args)]
pub struct RunArgs {
    /// Suite files; each file is a run of its own.
    #[arg(required = true, value_name = "SUITE")]
    pub suites: Vec<PathBuf>,
    /// Trials per case, overriding the suite's default.
    #[arg(long, value_name = "N")]
    pub trials: Option<u32>,
    /// Target calls in flight at once, overriding the suite's default.
    #[arg(long, value_name = "N")]
    pub concurrency: Option<u32>,
    /// Hard budget for one run, in US dollars.
    #[arg(long, value_name = "USD")]
    pub budget_usd: Option<f64>,
    /// A JSON report to compare against.
    #[arg(long, value_name = "REPORT")]
    pub baseline: Option<PathBuf>,
    /// Evaluate the gate after the run and exit 1 when it fails.
    #[arg(long)]
    pub gate: bool,
    /// Minimum pass rate for the gate, 0 to 1. Needs --gate.
    #[arg(long, value_name = "RATE")]
    pub min_pass_rate: Option<f64>,
    /// Maximum regressed cases for the gate. Needs --gate.
    #[arg(long, value_name = "N")]
    pub max_regressions: Option<u32>,
    /// Write the JSON report here.
    #[arg(long, value_name = "FILE")]
    pub out: Option<PathBuf>,
    /// Write a JUnit XML report here.
    #[arg(long, value_name = "FILE")]
    pub junit: Option<PathBuf>,
    /// Write a standalone HTML report here.
    #[arg(long, value_name = "FILE")]
    pub html: Option<PathBuf>,
    /// Directory for cached target and judge responses.
    #[arg(long, value_name = "DIR", conflicts_with = "no_cache")]
    pub cache_dir: Option<PathBuf>,
    /// Never reuse a cached target or judge response.
    #[arg(long)]
    pub no_cache: bool,
    /// Run only the cases whose key matches this glob (`*`, `?`).
    #[arg(long, value_name = "GLOB")]
    pub filter: Option<String>,
    /// Block target and judge calls to private networks.
    #[arg(long)]
    pub strict_egress: bool,
}

enum Failure {
    Usage(String),
    Run(String),
}

pub async fn run(args: RunArgs) -> u8 {
    match execute(args).await {
        Ok(code) => code,
        Err(Failure::Usage(message)) => {
            eprintln!("hyperion eval run: {message}");
            exit::USAGE
        }
        Err(Failure::Run(message)) => {
            eprintln!("hyperion eval run: {message}");
            exit::RUN_ERROR
        }
    }
}

async fn execute(args: RunArgs) -> Result<u8, Failure> {
    check_range("--trials", args.trials.map(u64::from), 1, 100)?;
    check_range("--concurrency", args.concurrency.map(u64::from), 1, 64)?;
    let budget_micro_usd = args.budget_usd.map(micros).transpose()?;
    let gate_spec = build_gate(args.gate, args.min_pass_rate, args.max_regressions)?;
    if args.baseline.is_some() && args.suites.len() > 1 {
        return Err(Failure::Usage(
            "--baseline compares one run; pass a single suite".to_owned(),
        ));
    }
    let baseline = match &args.baseline {
        Some(path) => Some(json::read(path).map_err(Failure::Usage)?),
        None => None,
    };

    let policy = egress_policy(args.strict_egress);
    let client = build_client(&policy).map_err(|error| Failure::Usage(error.to_string()))?;
    let prices = Arc::new(PriceTable::builtin());
    let cache = build_cache(args.no_cache, args.cache_dir);

    let mut plans = Vec::new();
    for path in &args.suites {
        let loaded = loader::load(path).map_err(|error| Failure::Usage(error.to_string()))?;
        let (suite, required_case_keys) = apply_filter(loaded, args.filter.as_deref())?;
        plans.push(RunPlan {
            suite,
            required_case_keys,
            trials: args.trials,
            budget_micro_usd,
            concurrency: args.concurrency,
        });
    }

    let mut reports = Vec::new();
    for plan in &plans {
        let target = build_suite_target(&plan.suite, &client, &policy, &prices, cache.clone())?;
        let judge = build_suite_judge(&plan.suite, &client, &policy, &prices, cache.clone())?;
        let runner = Runner::new(target, judge, Arc::clone(&prices));

        let expected: BTreeMap<String, u32> = plan
            .suite
            .cases
            .iter()
            .map(|case| (case.key.clone(), plan.trials_for(case)))
            .collect();
        let progress = Progress::new(expected);
        let mut report = runner.run(plan, &progress).await.map_err(classify)?;
        finish(&mut report, plan, baseline.as_ref(), gate_spec.as_ref());
        print_summary(&report);
        reports.push(report);
    }

    if let Some(path) = &args.out {
        json::write(path, &reports).map_err(Failure::Run)?;
    }
    if let Some(path) = &args.junit {
        json::write_text(path, &junit::render(&reports)).map_err(Failure::Run)?;
    }
    if let Some(path) = &args.html {
        json::write_text(path, &html::render(&reports)).map_err(Failure::Run)?;
    }
    Ok(exit_code(&reports, gate_spec.is_some()))
}

fn egress_policy(strict: bool) -> EgressPolicy {
    if strict {
        EgressPolicy {
            allow_private_networks: false,
            ..EgressPolicy::default()
        }
    } else {
        EgressPolicy::default()
    }
}

fn build_cache(no_cache: bool, dir: Option<PathBuf>) -> Option<Arc<dyn ResponseCache>> {
    if no_cache {
        return None;
    }
    let dir = dir.unwrap_or_else(|| PathBuf::from(DEFAULT_CACHE_DIR));
    Some(Arc::new(FsCache::new(dir)))
}

fn classify(error: EvalError) -> Failure {
    match error {
        EvalError::Config(_) | EvalError::Render(_) => Failure::Usage(error.to_string()),
        EvalError::Observer(_) => Failure::Run(error.to_string()),
    }
}

/// Keeps the case the filter asks for, and the required keys among them: an explicit filter is a
/// choice, not a deletion, so it must not look like a required case went missing.
fn apply_filter(
    loaded: LoadedSuite,
    pattern: Option<&str>,
) -> Result<(SuiteSpec, std::collections::BTreeSet<String>), Failure> {
    let Some(pattern) = pattern else {
        return Ok((loaded.suite, loaded.required_case_keys));
    };
    let mut suite = loaded.suite;
    suite
        .cases
        .retain(|case| filter::matches(pattern, &case.key));
    if suite.cases.is_empty() {
        return Err(Failure::Usage(format!("no case key matches \"{pattern}\"")));
    }
    let required_case_keys = loaded
        .required_case_keys
        .into_iter()
        .filter(|key| suite.cases.iter().any(|case| &case.key == key))
        .collect();
    Ok((suite, required_case_keys))
}

fn build_suite_target(
    suite: &SuiteSpec,
    client: &reqwest::Client,
    policy: &EgressPolicy,
    prices: &Arc<PriceTable>,
    cache: Option<Arc<dyn ResponseCache>>,
) -> Result<Arc<dyn Target>, Failure> {
    let raw = suite.target.clone().ok_or_else(|| {
        Failure::Usage(format!(
            "suite \"{}\" has no target; a local run needs one",
            suite.key
        ))
    })?;
    let config: TargetConfig = serde_json::from_value(raw)
        .map_err(|error| Failure::Usage(format!("suite \"{}\": target: {error}", suite.key)))?;
    let target = build_target(
        &config,
        &EnvSecrets,
        client.clone(),
        policy.clone(),
        Arc::clone(prices),
    )
    .map_err(|error| Failure::Usage(format!("suite \"{}\": target: {error}", suite.key)))?;
    Ok(match cache {
        Some(cache) => Arc::new(CachedTarget::new(target, cache)),
        None => target,
    })
}

/// The judge section of a suite file. It names an environment variable rather than a secret value,
/// so a suite stays safe to commit.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JudgeSpec {
    provider: String,
    model: String,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
}

fn build_suite_judge(
    suite: &SuiteSpec,
    client: &reqwest::Client,
    policy: &EgressPolicy,
    prices: &Arc<PriceTable>,
    cache: Option<Arc<dyn ResponseCache>>,
) -> Result<Option<Arc<dyn Judge>>, Failure> {
    let Some(raw) = suite.judge.clone() else {
        return Ok(None);
    };
    let spec: JudgeSpec = serde_json::from_value(raw)
        .map_err(|error| Failure::Usage(format!("suite \"{}\": judge: {error}", suite.key)))?;
    let api_key = spec
        .api_key_env
        .map(|name| format!("{{{{ secrets.{name} }}}}"));
    let model = ChatModel::new(
        ChatModelConfig {
            provider: spec.provider,
            model: spec.model,
            base_url: spec.base_url,
            api_key,
            temperature: 0.0,
            max_tokens: 1024,
        },
        &EnvSecrets,
        client.clone(),
        policy.clone(),
        Arc::clone(prices),
    )
    .map_err(|error| Failure::Usage(format!("suite \"{}\": judge: {error}", suite.key)))?;
    let judge: Arc<dyn Judge> = Arc::new(LlmJudge::new(model));
    Ok(Some(match cache {
        Some(cache) => Arc::new(CachedJudge::new(judge, cache)),
        None => judge,
    }))
}

fn build_gate(
    enabled: bool,
    min_pass_rate: Option<f64>,
    max_regressions: Option<u32>,
) -> Result<Option<GateSpec>, Failure> {
    if let Some(rate) = min_pass_rate
        && !(0.0..=1.0).contains(&rate)
    {
        return Err(Failure::Usage(
            "--min-pass-rate must be between 0 and 1".to_owned(),
        ));
    }
    if !enabled {
        if min_pass_rate.is_some() || max_regressions.is_some() {
            return Err(Failure::Usage(
                "--min-pass-rate and --max-regressions need --gate".to_owned(),
            ));
        }
        return Ok(None);
    }
    Ok(Some(GateSpec {
        min_pass_rate,
        max_regressions,
        ..GateSpec::default()
    }))
}

fn check_range(name: &str, value: Option<u64>, min: u64, max: u64) -> Result<(), Failure> {
    match value {
        Some(value) if !(min..=max).contains(&value) => Err(Failure::Usage(format!(
            "{name} must be between {min} and {max}"
        ))),
        _ => Ok(()),
    }
}

/// Dollars into micro-USD, the unit every cost in Hyperion uses.
fn micros(usd: f64) -> Result<i64, Failure> {
    if !usd.is_finite() || usd < 0.0 {
        return Err(Failure::Usage(
            "--budget-usd must be a non-negative number".to_owned(),
        ));
    }
    let micro = (usd * 1_000_000.0).round();
    if micro > 9_000_000_000_000_000.0 {
        return Err(Failure::Usage("--budget-usd is too large".to_owned()));
    }
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the value is non-negative and bounded above by i64::MAX below"
    )]
    Ok(micro as i64)
}

fn print_summary(report: &RunReport) {
    println!();
    println!("suite {} · {}", report.suite_key, report.status.as_str());
    println!("{:<28} {:>6} {:>9}  95% CI", "case", "trials", "pass rate");
    for outcome in &report.outcomes {
        println!(
            "{:<28} {:>6} {:>8.0}%  {:.0}%–{:.0}%{}",
            outcome.case_key,
            outcome.trials,
            outcome.pass_rate * 100.0,
            outcome.ci_low * 100.0,
            outcome.ci_high * 100.0,
            if outcome.is_passed { "" } else { "  failed" }
        );
    }
    let summary = &report.summary;
    println!();
    println!(
        "{}/{} cases · {}/{} trials · {} errors · pass rate {:.1}% (95% CI {:.1}%–{:.1}%)",
        summary.cases_passed,
        summary.cases,
        summary.trials_passed,
        summary.trials,
        summary.errors,
        summary.pass_rate * 100.0,
        summary.ci_low * 100.0,
        summary.ci_high * 100.0
    );
    println!(
        "p95 latency {} ms · cost ${:.6}",
        summary.latency_p95_ms,
        summary.cost_micro_usd.0 as f64 / 1_000_000.0
    );
    if let Some(error) = &report.error {
        println!("error: {error}");
    }
    if let Some(gate) = &report.gate {
        println!();
        println!("gate: {}", if gate.is_passed { "passed" } else { "failed" });
        for reason in &gate.reasons {
            println!("  {}", reason.message);
        }
    }
    if let Some(comparison) = &report.comparison {
        println!();
        println!(
            "vs baseline: {} regressed, {} improved, {} unchanged, {} added, {} removed",
            comparison.regressed,
            comparison.improved,
            comparison.unchanged,
            comparison.added,
            comparison.removed
        );
    }
}

/// Exit codes: 3 when a run could not finish or errored, else 1 when the gate failed, else 0.
fn exit_code(reports: &[RunReport], gate_requested: bool) -> u8 {
    if reports
        .iter()
        .any(|report| matches!(report.status, RunStatus::Failed | RunStatus::Cancelled))
    {
        return exit::RUN_ERROR;
    }
    if gate_requested
        && reports
            .iter()
            .any(|report| report.gate.as_ref().is_some_and(|gate| !gate.is_passed))
    {
        return exit::GATE_FAILED;
    }
    exit::OK
}
