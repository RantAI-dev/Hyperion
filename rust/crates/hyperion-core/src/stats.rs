//! Statistics used by run summaries: Wilson intervals, percentiles and means.
//!
//! A pass rate alone hides how much a small sample can move, so every rate carries a Wilson 95%
//! interval; comparison and gate rules read the interval, not only the point estimate.

/// The two-sided 95% normal quantile.
const Z_95: f64 = 1.959_963_984_540_054;

/// Wilson score interval for a binomial proportion, at 95%.
///
/// `total == 0` has no estimate, so the interval is the whole range `(0.0, 1.0)`.
#[must_use]
pub fn wilson_interval(passed: u32, total: u32) -> (f64, f64) {
    if total == 0 {
        return (0.0, 1.0);
    }
    let n = f64::from(total);
    let p = f64::from(passed.min(total)) / n;
    let z2 = Z_95 * Z_95;
    let denominator = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denominator;
    let margin = Z_95 * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / denominator;
    (
        (center - margin).clamp(0.0, 1.0),
        (center + margin).clamp(0.0, 1.0),
    )
}

/// Nearest-rank percentile over a sorted copy of `values`.
///
/// The rank is `ceil(p / 100 * n)` clamped to `1..=n`, so `p = 0` returns the smallest value
/// rather than nothing. An empty input has no percentile and returns `0`.
#[must_use]
pub fn percentile(values: &[u64], p: f64) -> u64 {
    if values.is_empty() {
        return 0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let p = p.clamp(0.0, 100.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rank is clamped to 1..=len and len is a slice length"
    )]
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    let index = rank.clamp(1, sorted.len()) - 1;
    sorted.get(index).copied().unwrap_or(0)
}

/// The arithmetic mean, or `None` for an empty slice.
#[must_use]
pub fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "a count of samples above 2^53 is not a realistic evaluation run"
    )]
    Some(values.iter().sum::<f64>() / values.len() as f64)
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

    fn round4(value: f64) -> f64 {
        (value * 10_000.0).round() / 10_000.0
    }

    #[test]
    fn wilson_matches_the_reference_values() {
        let (low, high) = wilson_interval(8, 10);
        assert_eq!(round4(low), 0.4902);
        assert_eq!(round4(high), 0.9433);
    }

    #[test]
    fn wilson_edge_cases() {
        assert_eq!(wilson_interval(0, 0), (0.0, 1.0));
        let (low, high) = wilson_interval(0, 10);
        assert_eq!(low, 0.0);
        assert!(high > 0.0 && high < 0.5);
        let (low, high) = wilson_interval(10, 10);
        assert!(low > 0.5 && low < 1.0);
        assert!((high - 1.0).abs() < 1e-12);
        // More samples narrow the interval.
        let (wide_low, _) = wilson_interval(8, 10);
        let (narrow_low, _) = wilson_interval(80, 100);
        assert!(narrow_low > wide_low);
    }

    #[test]
    fn wilson_clamps_out_of_range_counts() {
        assert_eq!(wilson_interval(20, 10), wilson_interval(10, 10));
    }

    #[test]
    fn percentile_uses_nearest_rank() {
        let values: Vec<u64> = (1..=100).collect();
        assert_eq!(percentile(&values, 95.0), 95);
        assert_eq!(percentile(&values, 50.0), 50);
        assert_eq!(percentile(&values, 100.0), 100);
        assert_eq!(percentile(&values, 0.0), 1);
        assert_eq!(percentile(&[5], 50.0), 5);
    }

    #[test]
    fn percentile_edge_cases() {
        assert_eq!(percentile(&[], 95.0), 0);
        // The input order does not matter.
        assert_eq!(percentile(&[30, 10, 20], 50.0), 20);
        // Out-of-range p is clamped.
        assert_eq!(percentile(&[1, 2], 200.0), 2);
        assert_eq!(percentile(&[1, 2], -10.0), 1);
    }

    #[test]
    fn mean_of_values() {
        assert_eq!(mean(&[]), None);
        assert_eq!(mean(&[1.0]), Some(1.0));
        assert_eq!(mean(&[0.0, 0.5, 1.0]), Some(0.5));
    }
}
