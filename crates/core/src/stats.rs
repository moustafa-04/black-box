//! Small statistics helpers used by the diagnosis.

use std::sync::OnceLock;

const TABLE: usize = 16_384;

/// Natural logarithm of `n!`.
pub fn ln_factorial(n: u32) -> f64 {
    static CACHE: OnceLock<Vec<f64>> = OnceLock::new();
    let table = CACHE.get_or_init(|| {
        let mut values = Vec::with_capacity(TABLE);
        let mut sum = 0.0;
        values.push(0.0);
        for i in 1..TABLE {
            sum += (i as f64).ln();
            values.push(sum);
        }
        values
    });
    match table.get(n as usize) {
        Some(v) => *v,
        // Stirling's series is accurate to well below 1e-9 at this size.
        None => {
            let n = n as f64;
            n * n.ln() - n + 0.5 * (std::f64::consts::TAU * n).ln() + 1.0 / (12.0 * n)
        }
    }
}

/// Log-likelihood of `bad` failures in `total` tries when failures are rare: the rate is somewhere
/// between about nothing and `limit`.
///
/// Assuming exactly `limit` would be wrong. A target that never fails would then look suspicious
/// for being too good, and more so the longer it is watched.
pub fn ln_rare(bad: u32, total: u32, limit: f64) -> f64 {
    let at = |rate: f64| {
        f64::from(bad) * rate.ln() + f64::from(total - bad) * (1.0 - rate).ln() - 3f64.ln()
    };
    ln_add(ln_add(at(limit), at(limit / 5.0)), at(limit / 25.0))
}

/// Log-likelihood of `bad` failures in `total` tries when the failure rate could be anything:
/// the integral of p^k (1-p)^(n-k) over p, which is B(k+1, n-k+1).
pub fn ln_unknown(bad: u32, total: u32) -> f64 {
    ln_factorial(bad) + ln_factorial(total - bad) - ln_factorial(total + 1)
}

/// `ln(e^a + e^b)` without overflow.
pub fn ln_add(a: f64, b: f64) -> f64 {
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    if lo == f64::NEG_INFINITY {
        hi
    } else {
        hi + (lo - hi).exp().ln_1p()
    }
}

/// The value at `fraction` (0..=1) of the sorted data, or `None` when there is none.
pub fn percentile(values: &mut [u32], fraction: f64) -> Option<u32> {
    if values.is_empty() {
        return None;
    }
    let index = ((values.len() - 1) as f64 * fraction).round() as usize;
    Some(*values.select_nth_unstable(index).1)
}

/// Between the two values in the middle if their number is even. Taking the larger one of the two
/// would make a few replies look later than they were.
pub fn median(values: &mut [u32]) -> Option<u32> {
    let middle = values.len() / 2;
    if values.is_empty() {
        return None;
    }
    let is_even = values.len().is_multiple_of(2);
    let (smaller, upper, _) = values.select_nth_unstable(middle);
    let lower = smaller.iter().max().filter(|_| is_even);
    Some(lower.map_or(*upper, |lower| lower.midpoint(*upper)))
}

/// Mean absolute difference between consecutive replies: how unsteady the latency is.
pub fn jitter(rtts: impl IntoIterator<Item = u32>) -> Option<u32> {
    let mut previous: Option<u32> = None;
    let (mut sum, mut count) = (0u64, 0u64);
    for rtt in rtts {
        if let Some(p) = previous {
            sum += u64::from(p.abs_diff(rtt));
            count += 1;
        }
        previous = Some(rtt);
    }
    (count > 0).then(|| (sum / count) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factorials_match_known_values() {
        assert_eq!(ln_factorial(0), 0.0);
        assert!((ln_factorial(5) - 120f64.ln()).abs() < 1e-12);
        // The table and the series must agree where they meet.
        let last = ln_factorial(TABLE as u32 - 1);
        let next = ln_factorial(TABLE as u32);
        assert!((next - last - (TABLE as f64).ln()).abs() < 1e-6);
    }

    #[test]
    fn unknown_rate_is_a_proper_average() {
        // Averaged over every possible rate, each count from 0 to n is equally likely.
        let total: f64 = (0..=10u32)
            .map(|k| {
                let ways = (ln_factorial(10) - ln_factorial(k) - ln_factorial(10 - k)).exp();
                ways * ln_unknown(k, 10).exp()
            })
            .sum();
        assert!((total - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_target_that_never_fails_is_never_suspicious() {
        for total in [10, 300, 3_600, 10_000] {
            let odds = ln_rare(0, total, 0.005) - ln_unknown(0, total);
            assert!(odds > 2.0, "{total} good packets: {odds}");
        }
    }

    #[test]
    fn jitter_is_the_mean_step_between_replies() {
        assert_eq!(jitter([10, 20, 10, 40]), Some((10 + 10 + 30) / 3));
        assert_eq!(jitter([10]), None);
    }

    #[test]
    fn percentiles_pick_real_samples() {
        assert_eq!(percentile(&mut [1, 2, 3, 4, 100], 0.95), Some(100));
        assert_eq!(percentile(&mut [], 0.95), None);
    }

    #[test]
    fn the_median_leans_to_neither_side() {
        assert_eq!(median(&mut [5, 1, 9]), Some(5));
        assert_eq!(median(&mut [9, 1, 5, 100]), Some(7));
        assert_eq!(median(&mut [4]), Some(4));
        assert_eq!(median(&mut []), None);
    }
}
