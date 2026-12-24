//! What latency is normal for a target, learned from its own last 24 hours.

use crate::stats;
use std::collections::VecDeque;

const KEEP_MINUTES: usize = 24 * 60;
/// Until this many minutes are known, the first samples of the run stand in.
const ENOUGH_MINUTES: usize = 3;
const ENOUGH_EARLY: usize = 10;
const KEEP_EARLY: usize = 200;
/// A low percentile: hours of congestion must not teach the app that congestion is normal.
const FRACTION: f64 = 0.2;

#[derive(Debug, Default)]
pub struct Baseline {
    minutes: VecDeque<u32>,
    early: Vec<u32>,
    value: Option<u32>,
}

impl Baseline {
    /// Starts from the per-minute medians already stored, oldest first.
    pub fn seed(&mut self, medians: impl IntoIterator<Item = u32>) {
        for median in medians {
            self.push_minute(median);
        }
    }

    /// Nothing learned from whole minutes yet.
    pub fn is_new(&self) -> bool {
        self.minutes.is_empty()
    }

    pub fn push_sample(&mut self, rtt_us: u32) {
        if self.minutes.len() < ENOUGH_MINUTES && self.early.len() < KEEP_EARLY {
            self.early.push(rtt_us);
            if self.early.len() >= ENOUGH_EARLY {
                self.value = stats::percentile(&mut self.early.clone(), FRACTION);
            }
        }
    }

    pub fn push_minute(&mut self, median_us: u32) {
        self.minutes.push_back(median_us);
        if self.minutes.len() > KEEP_MINUTES {
            self.minutes.pop_front();
        }
        if self.minutes.len() >= ENOUGH_MINUTES {
            self.early = Vec::new();
            let mut minutes: Vec<u32> = self.minutes.iter().copied().collect();
            self.value = stats::percentile(&mut minutes, FRACTION);
        }
    }

    pub fn value(&self) -> Option<u32> {
        self.value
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
        b.seed([40_000; 12 * 60]);
        b.seed([140_000; 8 * 60]); // a full evening of congestion
        assert_eq!(b.value(), Some(40_000));
    }
}
