//! A realistic `RunReport` for the report-format tests, built from its JSON shape so the fixture
//! also proves the wire format round-trips.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

use hyperion_eval::RunReport;

/// One suite, one failing case with two trials, a failed gate and a comparison against a baseline.
pub fn report() -> RunReport {
    serde_json::from_value(serde_json::json!({
        "suiteKey": "support-bot",
        "status": "succeeded",
        "trials": [
            {
                "caseKey": "refund-policy",
                "index": 0,
                "output": {"text": "Refund within 14 days.", "latencyMs": 120, "costMicroUsd": 300},
                "scores": [{"metric": "icontains", "value": 1.0, "isPassed": true, "source": "rule"}],
                "isPassed": true,
                "error": null,
                "judgeCostMicroUsd": 50
            },
            {
                "caseKey": "refund-policy",
                "index": 1,
                "output": {"text": "Your order shipped.", "latencyMs": 90, "costMicroUsd": 300},
                "scores": [{
                    "metric": "icontains",
                    "value": 0.0,
                    "isPassed": false,
                    "source": "rule",
                    "reason": "Output does not contain \"refund\", unlike <script>alert(1)</script>."
                }],
                "isPassed": false,
                "error": null,
                "judgeCostMicroUsd": 0
            }
        ],
        "outcomes": [{
            "caseKey": "refund-policy",
            "trials": 2,
            "passed": 1,
            "passRate": 0.5,
            "ciLow": 0.0945,
            "ciHigh": 0.9055,
            "metricMeans": [["icontains", 0.5]],
            "isPassed": false,
            "isRequired": true
        }],
        "summary": {
            "cases": 1,
            "casesPassed": 0,
            "trials": 2,
            "trialsPassed": 1,
            "passRate": 0.5,
            "ciLow": 0.0945,
            "ciHigh": 0.9055,
            "errors": 0,
            "costMicroUsd": 650,
            "latencyP50Ms": 90,
            "latencyP95Ms": 120,
            "metricMeans": [["icontains", 0.5]]
        },
        "comparison": {
            "cases": [{
                "caseKey": "refund-policy",
                "change": "regressed",
                "basePassRate": 1.0,
                "headPassRate": 0.5,
                "delta": -0.5,
                "isSignificant": true,
                "metricDeltas": [["icontains", -0.5]]
            }],
            "regressed": 1,
            "improved": 0,
            "unchanged": 0,
            "added": 0,
            "removed": 0,
            "passRateDelta": -0.5,
            "costDeltaMicroUsd": 100,
            "latencyP95DeltaMs": 20,
            "metricDeltas": [["icontains", -0.5]]
        },
        "gate": {
            "isPassed": false,
            "reasons": [{
                "code": "pass_rate_below_minimum",
                "message": "Pass rate 50.0% is below the minimum 90.0%."
            }]
        },
        "startedAt": "2026-12-11T08:30:00.000Z",
        "finishedAt": "2026-12-11T08:30:01.250Z",
        "error": null
    }))
    .unwrap()
}

/// A second report, so a multi-suite file can be tested.
pub fn other_report() -> RunReport {
    let mut report = report();
    report.suite_key = "greeting-bot".to_owned();
    report
}
