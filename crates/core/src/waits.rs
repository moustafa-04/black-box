//! Short interruptions during a match. The pings alone are too few to notice them, but the game's
//! own packets show that something was missing. Then the pings around it are looked at once more, as
//! if the user had felt lag at that time.

use crate::diagnosis::{FaultKind, Level};
use crate::incident::{Change, Incident};
use crate::model::Now;
use crate::moment::{Cause, Explanation};
use crate::stream::Wait;

/// By then all pings around it have been answered or given up, and a fault that goes on has been
/// noticed anyway.
const LOOK_AFTER_MS: i64 = 10_000;
/// Waits with less than this between them are one interruption, as with all other faults.
const SAME_MS: i64 = 10_000;
/// A fault that was noticed by itself covers what happens this close to it.
const NEAR_MS: i64 = 2_000;
/// Longer than any fault stays open that turns out to be none.
const KEEP_MS: i64 = 900_000;

/// One interruption that has not been looked at yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interruption {
    pub from: i64,
    pub to: i64,
    pub longest_ms: i64,
}

#[derive(Debug)]
pub struct Waits {
    /// Keys start here, so that no other fault has the same one.
    first_key: u64,
    count: u64,
    waiting: Vec<Interruption>,
    /// Those that were written down lately.
    written: Vec<Incident>,
}

impl Waits {
    pub fn new(first_key: u64) -> Waits {
        Waits {
            first_key,
            count: 0,
            waiting: Vec::new(),
            written: Vec::new(),
        }
    }

    pub fn push(&mut self, wait: Wait) {
        let longest_ms = wait.to - wait.from;
        match self.waiting.last_mut() {
            Some(last) if wait.from - last.to < SAME_MS => {
                last.to = wait.to;
                last.longest_ms = last.longest_ms.max(longest_ms);
            }
            _ => self.waiting.push(Interruption {
                from: wait.from,
                to: wait.to,
                longest_ms,
            }),
        }
    }

    /// Those that can be looked at now. `faults` are the times of all that was noticed by itself.
    /// What lies in one of them is nothing new.
    pub fn due(&mut self, now: Now, last_chance: bool, faults: &[(i64, i64)]) -> Vec<Interruption> {
        let mut due = Vec::new();
        self.waiting.retain(|w| {
            let covering =
                |(start, end): &&(i64, i64)| w.from - NEAR_MS <= *end && w.to + NEAR_MS >= *start;
            match faults.iter().find(covering) {
                // It may still turn out to be none.
                Some((_, end)) if *end == i64::MAX => !last_chance,
                Some(_) => false,
                None if last_chance || now.mono - w.to >= LOOK_AFTER_MS => {
                    due.push(*w);
                    false
                }
                None => true,
            }
        });
        due
    }

    /// Writes it down if the pings show a fault too. A server that is silent for a moment while all
    /// else is fine may just be like that, and a program on this PC that fills the line does so for
    /// long enough to be noticed anyway.
    pub fn explained(
        &mut self,
        now: Now,
        wait: Interruption,
        explanation: Explanation,
    ) -> Option<Change> {
        let facts = explanation.facts;
        let (segments, hint) = match explanation.cause {
            Cause::Line {
                kind,
                segments,
                hint,
            } if kind != FaultKind::Stall => (segments, hint),
            _ => return None,
        };
        let incident = Incident {
            key: self.first_key + self.count,
            start: now.wall_at(wait.from),
            end: Some(now.wall_at(wait.to)),
            kind: FaultKind::Stall,
            segments,
            level: explanation.level,
            // At least so much, which is what the level stands for.
            confidence: match explanation.level {
                Level::Low => 0.5,
                Level::Medium => 0.94,
                Level::High => 0.98,
            },
            loss_pct: 0.0,
            added_ms: 0.0,
            hint,
            direction: facts.direction,
            stall_ms: Some(wait.longest_ms.min(i64::from(u32::MAX)) as u32),
            usage: facts.usage,
        };
        self.count += 1;
        self.written.push(incident.clone());
        self.written.retain(|i| i.start >= now.wall - KEEP_MS);
        Some(Change::Write(incident))
    }

    /// `changes` are those to the faults that were noticed by themselves. What one of them covers is
    /// part of it after all.
    pub fn give_way(&mut self, changes: &[Change]) -> Vec<Change> {
        let mut taken_back = Vec::new();
        for change in changes {
            let Change::Write(fault) = change else {
                continue;
            };
            self.written.retain(|i| {
                let end = i.end.unwrap_or(i.start);
                let covered = i.start - NEAR_MS <= fault.end.unwrap_or(i64::MAX)
                    && end + NEAR_MS >= fault.start;
                if covered {
                    taken_back.push(Change::Discard(i.key));
                }
                !covered
            });
        }
        taken_back
    }
}
