//! How often each target is probed, and how the probes are spread.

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

/// The probes follow a pattern that repeats after this long.
const CYCLE: i64 = 1_000;

/// When a probe is sent that has its turn so many milliseconds after the beginning.
///
/// Some lines have a beat: once a second, say, everything is kept back for a moment. Probes that
/// keep time as well meet it again and again while those to the next target never do, which looks
/// like a fault of the first one. So the probes take a little longer for some seconds, until they
/// have moved through a whole cycle, and then a little less until they are back. That way every
/// target is asked equally often at each point of the beat, and as often as it should be.
pub fn sent_after(turn: i64) -> i64 {
    // No multiple of anything, so that they come by at other points every time.
    const THROUGH: i64 = 6_191;
    let at = turn.rem_euclid(2 * THROUGH);
    turn + at.min(2 * THROUGH - at) * CYCLE / THROUGH
}

/// First turn of each target.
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
    fn probes_keep_their_order_and_almost_their_distance() {
        let at: Vec<i64> = (0..10_000).map(|i| sent_after(i * 50)).collect();
        for pair in at.windows(2) {
            assert!((41..=59).contains(&(pair[1] - pair[0])), "{pair:?}");
        }
        // They never get further away from their turns than one cycle.
        let behind = at.iter().zip(0..).map(|(at, i)| at - i * 50);
        assert!(behind.clone().min() == Some(0) && behind.max() <= Some(CYCLE));
    }

    #[test]
    fn a_beat_meets_every_target_equally_often() {
        // It keeps everything back during this share of the time.
        const HELD: f64 = 0.05;
        for beat in [500.0, 999.2, 1_000.0, 1_002.0, 1_014.0, 2_000.0, 5_000.0] {
            for periods in [&[1_000; 4][..], &[250, 250, 500, 500, 500]] {
                for (period, turn) in periods.iter().zip(stagger(periods)) {
                    let sent = (0..600_000 / period).map(|i| sent_after(turn + i * period) as f64);
                    let phases: Vec<f64> = sent.map(|at| at / beat % 1.0).collect();
                    for begins in [0.0, 0.2, 0.4, 0.6, 0.8] {
                        let held = |phase: &&f64| (begins..begins + HELD).contains(*phase);
                        let met = phases.iter().filter(held).count() as f64 / phases.len() as f64;
                        assert!((met - HELD).abs() < 0.015, "{beat} {period} {begins} {met}");
                    }
                }
            }
        }
    }

    #[test]
    fn no_targets_is_fine() {
        assert!(stagger(&[]).is_empty());
    }
}
