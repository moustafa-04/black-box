//! Recent results of one target, kept in memory for the diagnosis.

use crate::stats;
use serde::Serialize;
use std::collections::VecDeque;

/// Slightly longer than the longest diagnosis window.
const KEEP_MS: i64 = 905_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Monotonic send time.
    pub at: i64,
    /// `None` when the packet was lost.
    pub rtt_us: Option<u32>,
    /// Clearly slower than this target usually is.
    pub late: bool,
    pub large: bool,
    pub shows: Shows,
}

/// What a result can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shows {
    #[default]
    Everything,
    /// Whether something came, but not how long that took.
    Arrival,
    /// How long it took, but not whether anything gets lost.
    Delay,
    /// Nothing that could be told from this one alone.
    Nothing,
}

/// A device that shows only the delay answers when it has nothing better to do, and passes on
/// everything else in time all the while. So this many of its answers make one result, which is as
/// late as the quickest of them.
pub const ANSWERS_IN_ONE: usize = 3;

/// The kinds of trouble that are located separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Loss,
    Late,
    LargeLoss,
    /// Lost or late. A short interruption does both to the packets that it meets.
    Trouble,
}

impl Kind {
    /// Whether `entry` shows this trouble, or `None` when it says nothing about it.
    pub fn is_bad(self, entry: &Entry) -> Option<bool> {
        let lost = entry.rtt_us.is_none();
        let shows = |what| entry.shows == Shows::Everything || entry.shows == what;
        match self {
            Kind::Loss => (!entry.large && shows(Shows::Arrival)).then_some(lost),
            Kind::Late => (!entry.large && shows(Shows::Delay) && !lost).then_some(entry.late),
            Kind::LargeLoss => (entry.large && shows(Shows::Arrival)).then_some(lost),
            Kind::Trouble => {
                let tells = !entry.large && entry.shows != Shows::Nothing;
                tells.then_some(lost || entry.late)
            }
        }
    }
}

/// `bad` results out of `total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub total: u32,
    pub bad: u32,
}

impl Counts {
    pub fn of(results: impl Iterator<Item = bool>) -> Counts {
        let mut counts = Counts::default();
        for bad in results {
            counts.total += 1;
            counts.bad += u32::from(bad);
        }
        counts
    }

    pub fn add(&mut self, other: Counts) {
        self.total += other.total;
        self.bad += other.bad;
    }

    /// What is left of these when `part` of them is taken out.
    pub fn without(self, part: Counts) -> Counts {
        Counts {
            total: self.total - part.total,
            bad: self.bad - part.bad,
        }
    }

    pub fn share(&self) -> f64 {
        f64::from(self.bad) / f64::from(self.total.max(1))
    }
}

/// Figures shown to the user for one target.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Figures {
    pub sent: u32,
    pub lost: u32,
    pub last_us: Option<u32>,
    pub median_us: Option<u32>,
    /// 19 of 20 replies took no longer.
    pub high_us: Option<u32>,
    pub jitter_us: Option<u32>,
}

#[derive(Debug, Default)]
pub struct Window {
    entries: VecDeque<Entry>,
}

impl Window {
    /// Results arrive in the order they finish, not the order they were sent, so each one is
    /// placed by its send time.
    pub fn push(&mut self, entry: Entry) {
        let mut index = self.entries.len();
        while index > 0 && self.entries[index - 1].at > entry.at {
            index -= 1;
        }
        self.entries.insert(index, entry);
        let cutoff = self.entries.back().map_or(0, |e| e.at) - KEEP_MS;
        while self.entries.front().is_some_and(|e| e.at < cutoff) {
            self.entries.pop_front();
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// What took no longer than this was not late after all.
    pub fn forgive(&mut self, us: u32) {
        for entry in &mut self.entries {
            entry.late &= entry.rtt_us.is_none_or(|rtt| rtt > us);
        }
    }

    /// What got lost after `from` and was left out of the judgement counts after all.
    pub fn count_lost(&mut self, from: i64) {
        for entry in self.entries.iter_mut().filter(|e| e.at > from) {
            if entry.rtt_us.is_none() && entry.shows == Shows::Nothing {
                entry.shows = Shows::Everything;
            }
        }
    }

    /// How many short packets sent after `from` got lost, whether that is judged or not.
    pub fn lost_since(&self, from: i64) -> Counts {
        let short = self.between(from, i64::MAX).filter(|e| !e.large);
        Counts::of(short.map(|e| e.rtt_us.is_none()))
    }

    /// Drops what was sent from `from` up to `to` and got lost.
    pub fn forget_lost(&mut self, from: i64, to: i64) {
        self.entries
            .retain(|e| e.rtt_us.is_some() || !(from..=to).contains(&e.at));
    }

    /// Entries sent after `from` and no later than `to`, oldest first.
    pub fn between(&self, from: i64, to: i64) -> impl DoubleEndedIterator<Item = &Entry> + Clone {
        let start = self.entries.partition_point(|e| e.at <= from);
        let end = self.entries.partition_point(|e| e.at <= to).max(start);
        self.entries.range(start..end)
    }

    pub fn counts(&self, kind: Kind, from: i64, to: i64) -> Counts {
        Counts::of(self.between(from, to).filter_map(|e| kind.is_bad(e)))
    }

    /// The counts for several windows that all end at `to`, in one pass. `starts` must go from the
    /// latest to the earliest.
    pub fn tally<const N: usize>(&self, kind: Kind, starts: [i64; N], to: i64) -> [Counts; N] {
        let mut result = [Counts::default(); N];
        let mut running = Counts::default();
        let mut filled = 0;
        for entry in self.between(starts[N - 1], to).rev() {
            while entry.at <= starts[filled] {
                result[filled] = running;
                filled += 1;
            }
            if let Some(bad) = kind.is_bad(entry) {
                running.total += 1;
                running.bad += u32::from(bad);
            }
        }
        result[filled..].fill(running);
        result
    }

    pub fn figures(&self, from: i64, to: i64) -> Figures {
        let mut figures = Figures::default();
        let mut rtts = Vec::new();
        let pings = self.between(from, to);
        for entry in pings.filter(|e| e.shows != Shows::Arrival) {
            figures.sent += 1;
            match entry.rtt_us {
                None => figures.lost += 1,
                // Large packets take longer on slow lines, so they stay out of the latency.
                Some(rtt) if !entry.large => rtts.push(rtt),
                Some(_) => {}
            }
        }
        figures.last_us = rtts.last().copied();
        figures.jitter_us = stats::jitter(rtts.iter().copied());
        figures.median_us = stats::median(&mut rtts);
        figures.high_us = stats::percentile(&mut rtts, 0.95);
        figures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(at: i64, rtt_us: u32) -> Entry {
        Entry {
            at,
            rtt_us: Some(rtt_us),
            late: false,
            large: false,
            shows: Shows::Everything,
        }
    }

    fn lost(at: i64) -> Entry {
        Entry {
            rtt_us: None,
            ..reply(at, 0)
        }
    }

    #[test]
    fn late_results_are_filed_by_send_time() {
        let mut w = Window::default();
        w.push(reply(1_000, 5));
        w.push(reply(3_000, 5));
        w.push(lost(2_000)); // known only after its timeout
        let order: Vec<i64> = w.between(0, 9_999).map(|e| e.at).collect();
        assert_eq!(order, vec![1_000, 2_000, 3_000]);
    }

    #[test]
    fn figures_report_latency_jitter_and_loss() {
        let mut w = Window::default();
        for (i, rtt) in [10_000, 14_000, 10_000].into_iter().enumerate() {
            w.push(reply(i as i64 * 1_000, rtt));
        }
        w.push(lost(3_000));
        let f = w.figures(-1, 10_000);
        assert_eq!((f.sent, f.lost), (4, 1));
        assert_eq!(f.median_us, Some(10_000));
        assert_eq!(f.last_us, Some(10_000));
        assert_eq!(f.jitter_us, Some(4_000));
    }

    #[test]
    fn a_tally_equals_separate_counts() {
        let mut w = Window::default();
        for i in 0..100 {
            w.push(if i % 7 == 0 {
                lost(i * 100)
            } else {
                reply(i * 100, 5)
            });
        }
        let starts = [9_500, 9_000, 9_000, 4_321, -50];
        let tally = w.tally(Kind::Loss, starts, 9_800);
        for (start, counts) in starts.into_iter().zip(tally) {
            assert_eq!(counts, w.counts(Kind::Loss, start, 9_800), "{start}");
        }
    }

    #[test]
    fn old_entries_are_dropped() {
        let mut w = Window::default();
        w.push(reply(0, 5));
        w.push(reply(KEEP_MS + 1, 5));
        assert_eq!(w.between(-1, i64::MAX).count(), 1);
    }
}
