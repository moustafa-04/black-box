//! What latency is normal for a target, learned from its own last 24 hours.

use crate::stats;
use std::collections::VecDeque;

const KEEP_MINUTES: usize = 24 * 60;
/// Until this many minutes are known, the first samples of the run stand in.
const ENOUGH_MINUTES: usize = 3;
const ENOUGH_EARLY: usize = 20;
const KEEP_EARLY: usize = 200;
/// A low percentile: hours of congestion must not teach the app that congestion is normal.
const FRACTION: f64 = 0.2;

/// The usual latency of a target, from its medians of whole minutes.
pub fn usual(medians: &mut [u32]) -> Option<u32> {
    stats::percentile(medians, FRACTION)
}

/// How a target answered during one minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Minute {
    pub median_us: u32,
    /// How much longer one answer in 20 took.
    pub wavers_us: u32,
}

impl Minute {
    /// 19 of 20 answers took no longer than `high_us`, and one differed from the next by
    /// `jitter_us` on average.
    ///
    /// What wavers does so from one answer to the next. A line that is crowded for some seconds is
    /// slow for many answers in a row, so they hardly differ. It must not get used to that.
    pub fn new(median_us: u32, high_us: u32, jitter_us: u32) -> Minute {
        Minute {
            median_us,
            wavers_us: high_us.saturating_sub(median_us).min(2 * jitter_us),
        }
    }

    /// Always just as fast.
    pub fn steady(us: u32) -> Minute {
        Minute::new(us, us, 0)
    }
}

/// What is normal for a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usual {
    pub us: u32,
    /// How much longer one answer in 20 takes. Over the air, that is a lot.
    pub wavers_us: u32,
}

/// The same from whole minutes. The wavering is that of an ordinary minute. An evening of
/// congestion is shorter than the rest of the day, so it does not count as ordinary.
pub fn from_minutes(minutes: impl Iterator<Item = Minute> + Clone) -> Option<Usual> {
    let mut medians: Vec<u32> = minutes.clone().map(|m| m.median_us).collect();
    let mut wavers: Vec<u32> = minutes.map(|m| m.wavers_us).collect();
    Some(Usual {
        us: usual(&mut medians)?,
        wavers_us: stats::median(&mut wavers)?,
    })
}

const LEAST_MARGIN_US: u32 = 20_000;
/// Nobody would call a second normal, whatever the line is used to.
const MOST_MARGIN_US: u32 = 250_000;
/// On a healthy line at most 3 answers in 100 may be late, but one in 20 takes longer than what is
/// measured of the wavering. So the limit lies further out, by this many halves of it.
const BEYOND_WAVERING: u32 = 5;

/// How far above its usual latency a reply must be to count as late. It is the same for every
/// target, because a delay on one link adds the same time to everything behind it. `outside` is
/// what is usual for the public servers. What only one of them does is not the line. What wavers on
/// the way to the router already is no habit to put up with, but bad Wi-Fi.
pub fn late_margin_us(outside: impl Iterator<Item = Usual>, router: Option<Usual>) -> u32 {
    let at_home = router.map_or(0, |usual| usual.wavers_us);
    let least = |a: Usual, b: Usual| Usual {
        us: a.us.min(b.us),
        wavers_us: a.wavers_us.min(b.wavers_us),
    };
    outside.reduce(least).map_or(LEAST_MARGIN_US, |usual| {
        let far = (usual.us / 4).clamp(LEAST_MARGIN_US, 50_000);
        let wavers = usual.wavers_us.saturating_sub(at_home);
        far.max((wavers / 2 * BEYOND_WAVERING).min(MOST_MARGIN_US))
    })
}

#[derive(Debug, Default)]
pub struct Baseline {
    minutes: VecDeque<Minute>,
    early: Vec<u32>,
    usual: Option<Usual>,
}

impl Baseline {
    /// Starts from the minutes already stored, oldest first.
    pub fn seed(&mut self, minutes: impl IntoIterator<Item = Minute>) {
        self.minutes.extend(minutes);
        self.learn();
    }

    /// Nothing learned from whole minutes yet.
    pub fn is_new(&self) -> bool {
        self.minutes.is_empty()
    }

    pub fn push_sample(&mut self, rtt_us: u32) {
        if self.minutes.len() < ENOUGH_MINUTES && self.early.len() < KEEP_EARLY {
            self.early.push(rtt_us);
            if self.early.len() >= ENOUGH_EARLY {
                let jitter_us = stats::jitter(self.early.iter().copied()).unwrap_or(0);
                let mut all = self.early.clone();
                let high_us = stats::percentile(&mut all, 0.95);
                let minute = stats::median(&mut all).zip(high_us);
                let minute = minute.map(|(median, high)| Minute::new(median, high, jitter_us));
                self.usual = usual(&mut all).zip(minute).map(|(us, minute)| Usual {
                    us,
                    wavers_us: minute.wavers_us,
                });
            }
        }
    }

    pub fn push_minute(&mut self, minute: Minute) {
        self.minutes.push_back(minute);
        self.learn();
    }

    fn learn(&mut self) {
        let old = self.minutes.len().saturating_sub(KEEP_MINUTES);
        self.minutes.drain(..old);
        if self.minutes.len() >= ENOUGH_MINUTES {
            self.early = Vec::new();
            self.usual = from_minutes(self.minutes.iter().copied());
        }
    }

    pub fn value(&self) -> Option<u32> {
        self.usual.map(|usual| usual.us)
    }

    pub fn usual(&self) -> Option<Usual> {
        self.usual
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_until_there_is_enough_data() {
        let mut b = Baseline::default();
        for _ in 0..ENOUGH_EARLY - 1 {
            b.push_sample(40_000);
        }
        assert_eq!(b.value(), None);
        b.push_sample(40_000);
        assert_eq!(b.value(), Some(40_000));
    }

    #[test]
    fn hours_of_congestion_do_not_become_normal() {
        let mut b = Baseline::default();
        b.seed([Minute::steady(40_000); 12 * 60]);
        let crowded = Minute {
            median_us: 140_000,
            wavers_us: 120_000,
        };
        b.seed([crowded; 8 * 60]); // a full evening of congestion
        let usual = Usual {
            us: 40_000,
            wavers_us: 0,
        };
        assert_eq!(b.usual(), Some(usual));
    }

    #[test]
    fn a_line_that_always_wavers_may_do_so() {
        let usual = |us, wavers_us| Usual { us, wavers_us };
        let margin = |all: &[Usual]| late_margin_us(all.iter().copied(), None);
        assert_eq!(margin(&[]), 20_000);
        assert_eq!(margin(&[usual(40_000, 1_000)]), 20_000);
        assert_eq!(
            margin(&[usual(70_000, 45_000), usual(75_000, 48_000)]),
            112_500
        );
        // One server alone may be busy.
        assert_eq!(
            margin(&[usual(40_000, 1_000), usual(48_000, 60_000)]),
            20_000
        );
        assert_eq!(margin(&[usual(600_000, 900_000)]), 250_000);
        let bad_wifi = Some(usual(3_000, 40_000));
        let outside = [usual(43_000, 41_000)].into_iter();
        assert_eq!(late_margin_us(outside, bad_wifi), 20_000);
    }
}
