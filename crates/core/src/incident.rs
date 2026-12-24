//! Turns the second-by-second verdicts into incidents with a start, an end and one location.

use crate::diagnosis::{FaultKind, Finding, Hint, Level, Segment};
use crate::model::Now;
use serde::{Deserialize, Serialize};

/// Quiet for this long means the incident is finished. Shorter pauses are the same incident.
const CLOSE_AFTER_MS: i64 = 10_000;
/// A doubtful finding is written down, marked as such, only if it does not go away by itself.
const DOUBT_FOR_MS: i64 = 10_000;
/// How often a running incident is refreshed in storage.
const REFRESH_MS: i64 = 15_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Incident {
    /// Unique within one run of the app.
    pub key: u64,
    /// Wall-clock milliseconds.
    pub start: i64,
    /// `None` while it is still going on.
    pub end: Option<i64>,
    pub kind: FaultKind,
    pub segments: Vec<Segment>,
    pub level: Level,
    pub confidence: f64,
    pub loss_pct: f64,
    pub added_ms: f64,
    pub hint: Option<Hint>,
}

impl Incident {
    /// What the user is told about it, apart from the numbers.
    fn statement(&self) -> (FaultKind, Vec<Segment>, Level) {
        (self.kind, self.segments.clone(), self.level)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Insert or replace.
    Write(Incident),
    /// It turned out not to be a fault.
    Discard(u64),
}

#[derive(Debug)]
struct Open {
    incident: Incident,
    /// Strength of the verdict that the place was taken from.
    evidence: f64,
    last_bad: i64,
    quiet_since: Option<i64>,
    written: i64,
}

#[derive(Debug, Default)]
pub struct Tracker {
    first_key: u64,
    count: u64,
    open: Option<Open>,
    doubt_since: Option<i64>,
}

impl Tracker {
    /// Keys start at `first_key`, so two trackers never hand out the same one.
    pub fn new(first_key: u64) -> Self {
        Tracker {
            first_key,
            ..Tracker::default()
        }
    }

    pub fn current(&self) -> Option<&Incident> {
        self.open.as_ref().map(|o| &o.incident)
    }

    pub fn update(&mut self, now: Now, active: Option<&Finding>, over: &[Finding]) -> Vec<Change> {
        let mut changes = Vec::new();
        let said = self.open.as_ref().map(|o| o.incident.statement());
        for finding in over {
            match &mut self.open {
                Some(open) => absorb(open, finding, now),
                // It came and went between two evaluations.
                None if finding.is_sure() => {
                    let mut open = self.begin(now, finding);
                    open.incident.end = Some(now.wall_at(finding.last_bad));
                    changes.push(Change::Write(open.incident));
                }
                None => {}
            }
        }

        match active {
            Some(finding) => {
                if let Some(open) = &mut self.open {
                    absorb(open, finding, now);
                    open.quiet_since = None;
                    let changed = said.is_some_and(|said| said != open.incident.statement());
                    if changed || now.mono - open.written >= REFRESH_MS {
                        open.written = now.mono;
                        changes.push(Change::Write(open.incident.clone()));
                    }
                    return changes;
                }
                let since = *self.doubt_since.get_or_insert(now.mono);
                if finding.is_sure() || now.mono - since >= DOUBT_FOR_MS {
                    let open = self.begin(now, finding);
                    changes.push(Change::Write(open.incident.clone()));
                    self.open = Some(open);
                    self.doubt_since = None;
                }
            }
            None => {
                self.doubt_since = None;
                if let Some(open) = &mut self.open {
                    let quiet = *open.quiet_since.get_or_insert(now.mono);
                    if now.mono - quiet >= CLOSE_AFTER_MS {
                        changes.extend(self.close(now));
                    }
                }
            }
        }
        changes
    }

    /// Ends the running incident at its last bad packet.
    pub fn close(&mut self, now: Now) -> Option<Change> {
        let mut open = self.open.take()?;
        let end = now.wall_at(open.last_bad);
        open.incident.end = Some(end.max(open.incident.start));
        Some(Change::Write(open.incident))
    }

    /// Drops the running incident, because it was a false alarm.
    pub fn discard(&mut self) -> Option<Change> {
        self.doubt_since = None;
        self.open.take().map(|o| Change::Discard(o.incident.key))
    }

    fn begin(&mut self, now: Now, finding: &Finding) -> Open {
        let key = self.first_key + self.count;
        self.count += 1;
        let mut open = Open {
            incident: Incident {
                key,
                start: now.wall_at(finding.first_bad),
                end: None,
                kind: finding.kind,
                segments: finding.segments.clone(),
                level: finding.level,
                confidence: finding.confidence,
                loss_pct: 0.0,
                added_ms: 0.0,
                hint: finding.hint,
            },
            evidence: finding.evidence,
            last_bad: finding.last_bad,
            quiet_since: None,
            written: now.mono,
        };
        absorb(&mut open, finding, now);
        open
    }
}

fn absorb(open: &mut Open, finding: &Finding, now: Now) {
    let incident = &mut open.incident;
    // The place comes from the verdict that rests on the most data, not from the one that
    // happened to sound the most confident.
    if finding.evidence >= open.evidence {
        open.evidence = finding.evidence;
        incident.segments.clone_from(&finding.segments);
        incident.confidence = finding.confidence;
        incident.level = finding.level;
    }
    if finding.kind >= incident.kind {
        incident.kind = finding.kind;
        incident.hint = finding.hint;
    }
    if finding.kind != FaultKind::Delay && finding.kind != FaultKind::Dns {
        incident.loss_pct = incident.loss_pct.max(finding.rate * 100.0);
    }
    if let Some(added) = finding.added_us {
        incident.added_ms = incident.added_ms.max(f64::from(added) / 1000.0);
    }
    incident.start = incident.start.min(now.wall_at(finding.first_bad));
    open.last_bad = open.last_bad.max(finding.last_bad);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> Now {
        Now {
            mono: seconds * 1_000,
            wall: 1_000_000 + seconds * 1_000,
        }
    }

    fn finding(from: i64, to: i64, segments: &[Segment], p: f64) -> Finding {
        Finding {
            kind: FaultKind::Loss,
            segments: segments.to_vec(),
            p_fault: p,
            confidence: p,
            level: if p > 0.9 { Level::High } else { Level::Low },
            evidence: (to - from) as f64,
            rate: 0.5,
            added_us: None,
            hint: None,
            first_bad: from * 1_000,
            last_bad: to * 1_000,
        }
    }

    const CABLE: &[Segment] = &[Segment::RouterProvider];

    #[test]
    fn short_pauses_belong_to_the_same_incident() {
        let mut t = Tracker::default();
        let first = t.update(at(5), Some(&finding(2, 5, CABLE, 0.99)), &[]);
        assert_eq!(first.len(), 1);
        for s in 6..14 {
            assert!(t.update(at(s), None, &[]).is_empty());
        }
        t.update(at(14), Some(&finding(13, 14, CABLE, 0.99)), &[]);
        let mut closed = None;
        for s in 15..40 {
            for change in t.update(at(s), None, &[]) {
                closed = Some(change);
            }
        }
        let Some(Change::Write(incident)) = closed else {
            panic!("the incident never closed");
        };
        assert_eq!(incident.start, at(2).wall);
        assert_eq!(incident.end, Some(at(14).wall));
        assert_eq!(incident.segments, CABLE);
    }

    #[test]
    fn a_passing_doubt_is_not_written_down() {
        let mut t = Tracker::default();
        for s in 0..5 {
            let doubt = finding(0, s, CABLE, 0.6);
            assert!(t.update(at(s), Some(&doubt), &[]).is_empty());
        }
        assert!(t.update(at(6), None, &[]).is_empty());
        assert!(t.current().is_none());
    }

    #[test]
    fn a_lasting_doubt_is_written_down_as_doubtful() {
        let mut t = Tracker::default();
        for s in 0..=10 {
            t.update(at(s), Some(&finding(0, s, CABLE, 0.6)), &[]);
        }
        assert_eq!(t.current().map(|i| i.level), Some(Level::Low));
    }

    #[test]
    fn a_fault_that_ended_before_it_was_judged_is_still_recorded() {
        let mut t = Tracker::default();
        let changes = t.update(at(9), None, &[finding(3, 5, CABLE, 0.99)]);
        let [Change::Write(incident)] = &changes[..] else {
            panic!("expected one incident, got {changes:?}");
        };
        assert_eq!(incident.end, Some(at(5).wall));
        assert!(t.current().is_none());
    }

    #[test]
    fn the_place_comes_from_the_verdict_with_the_most_data() {
        let mut t = Tracker::default();
        t.update(
            at(3),
            Some(&finding(0, 3, &[Segment::Provider], 0.999)),
            &[],
        );
        t.update(at(60), Some(&finding(0, 60, CABLE, 0.97)), &[]);
        assert_eq!(t.current().unwrap().segments, CABLE);
    }

    #[test]
    fn what_is_said_about_a_running_incident_is_stored_at_once() {
        let mut t = Tracker::default();
        t.update(at(3), Some(&finding(0, 3, CABLE, 0.9)), &[]);
        let same = t.update(at(4), Some(&finding(0, 4, CABLE, 0.9)), &[]);
        assert!(same.is_empty(), "{same:?}");
        let outage = Finding {
            kind: FaultKind::Outage,
            ..finding(0, 5, CABLE, 0.99)
        };
        let changes = t.update(at(5), Some(&outage), &[]);
        let [Change::Write(incident)] = &changes[..] else {
            panic!("expected one change, got {changes:?}");
        };
        assert_eq!(incident.kind, FaultKind::Outage);
        assert_eq!(incident.level, Level::High);
    }

    #[test]
    fn keys_of_two_trackers_do_not_meet() {
        let mut a = Tracker::new(0);
        let mut b = Tracker::new(1 << 32);
        let f = finding(0, 1, CABLE, 0.99);
        a.update(at(1), Some(&f), &[]);
        b.update(at(1), Some(&f), &[]);
        assert_ne!(a.current().unwrap().key, b.current().unwrap().key);
    }
}
