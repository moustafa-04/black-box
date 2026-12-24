//! How often each target is probed, and how the probes are spread inside a second.

use crate::model::Role;
use serde::{Deserialize, Serialize};

pub const DNS_PERIOD_MS: i64 = 30_000;

/// Every n-th probe of a target carries a large payload. A weak cable drops long packets long
/// before it drops short ones, so ordinary small pings can look perfect on a bad cable.
pub const LARGE_EVERY: u32 = 5;
pub const SMALL_PAYLOAD: u16 = 32;
/// Large, but still below the limit of a PPPoE line, so it is never split.
pub const LARGE_PAYLOAD: u16 = 1400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Normal,
    Match,
}

impl Mode {
    pub fn period_ms(self, role: Role) -> i64 {
        match self {
            Mode::Normal => 1_000,
            Mode::Match if role.is_chain() => 250,
            Mode::Match => 500,
        }
    }

    /// A reply slower than this counts as lost. For a game it is just as useless.
    pub fn timeout_ms(self) -> i64 {
        match self {
            Mode::Normal => 1_500,
            Mode::Match => 1_000,
        }
    }

    pub fn evaluate_every_ms(self) -> i64 {
        match self {
            Mode::Normal => 1_000,
            Mode::Match => 500,
        }
    }
}

/// First send offset for each target.
///
/// Every probe to a far target also crosses the near part of the path. Spreading the probes
/// evenly therefore samples the shared links several times more often than one burst per second
/// would, without sending anything extra.
pub fn stagger(periods: &[i64]) -> Vec<i64> {
    let Some(&first) = periods.first() else {
        return Vec::new();
    };
    if periods.iter().all(|p| *p == first) {
        let n = periods.len() as i64;
        return (0..n).map(|i| i * first / n).collect();
    }

    const CYCLE: i64 = 1_000;
    let mut order: Vec<usize> = (0..periods.len()).collect();
    order.sort_by_key(|i| periods[*i]);

    let mut taken: Vec<i64> = Vec::new();
    let mut offsets = vec![0; periods.len()];
    for i in order {
        let period = periods[i];
        let sends = |offset: i64| (0..CYCLE / period).map(move |k| offset + k * period);
        let spacing = |offset: i64| {
            sends(offset)
                .flat_map(|a| {
                    taken.iter().map(move |b| {
                        let d = (a - b).rem_euclid(CYCLE);
                        d.min(CYCLE - d)
                    })
                })
                .min()
                .unwrap_or(CYCLE)
        };
        // Largest gap to anything already placed; the earliest offset wins a tie.
        let best = (0..period)
            .max_by_key(|offset| (spacing(*offset), -offset))
            .unwrap_or(0);
        offsets[i] = best;
        let placed: Vec<i64> = sends(best).collect();
        taken.extend(placed);
    }
    offsets
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smallest_gap(periods: &[i64]) -> i64 {
        let offsets = stagger(periods);
        let mut sends: Vec<i64> = periods
            .iter()
            .zip(&offsets)
            .flat_map(|(p, o)| (0..1_000 / p).map(move |k| o + k * p))
            .collect();
        sends.sort_unstable();
        let wrap = sends[0] + 1_000 - sends[sends.len() - 1];
        sends
            .windows(2)
            .map(|w| w[1] - w[0])
            .chain([wrap])
            .min()
            .unwrap()
    }

    #[test]
    fn normal_mode_spreads_targets_evenly() {
        assert_eq!(stagger(&[1_000; 5]), vec![0, 200, 400, 600, 800]);
        assert_eq!(smallest_gap(&[1_000; 4]), 250);
    }

    #[test]
    fn match_mode_never_sends_two_probes_together() {
        // Router, provider, two comparison servers, game.
        assert!(smallest_gap(&[250, 250, 500, 500, 500]) >= 60);
        // The same with a visible intermediate router.
        assert!(smallest_gap(&[250, 250, 250, 500, 500, 500]) >= 30);
    }

    #[test]
    fn no_targets_is_fine() {
        assert!(stagger(&[]).is_empty());
    }
}
