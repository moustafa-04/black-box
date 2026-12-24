//! Turns the second-by-second verdicts into incidents with a start, an end and one location.

use crate::diagnosis::{FaultKind, Finding, Hint, Level, Segment};
use crate::model::Now;
use serde::{Deserialize, Serialize};

/// Quiet for this long means the incident is finished. Shorter pauses are the same incident.
const CLOSE_AFTER_MS: i64 = 10_000;
/// A doubtful finding is written down, marked as such, only if it does not go away by itself.
const DOUBT_FOR_MS: i64 = 10_000;
/// A verdict that was only fairly sure and lasted less than this was a first guess. What replaces it
/// corrects it, rather than being a second fault.
const FIRST_GUESS_MS: i64 = 20_000;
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
    /// Strength of the verdict that the place was taken from, and where its data begins.
    evidence: f64,
    judged_from: i64,
    /// Everything before this belongs to the incident that it followed.
    not_before: i64,
    /// Whether it was ever certain that there is a fault at all.
    certain: bool,
    /// The fault that it began with has stopped. What is measured now may belong to another one.
    passed: bool,
    last_bad: i64,
    quiet_since: Option<i64>,
    written: i64,
}

impl Open {
    /// Whether this is a fault somewhere else, and not just a new opinion on the same one.
    fn is_followed_by(&self, finding: &Finding) -> bool {
        // Windows knows when the cable is out. That is a fact and not an opinion.
        let known = finding.evidence.is_infinite();
        let elsewhere = |place: &Segment| !self.incident.segments.contains(place);
        (self.passed || known)
            && self.incident.level >= Level::Medium
            && finding.level == Level::High
            && finding.segments.iter().all(elsewhere)
    }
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

    /// Whether the running incident is a fault for certain, wherever it may be.
    pub fn is_certain(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.certain)
    }

    pub fn update(&mut self, now: Now, active: Option<&Finding>, over: &[Finding]) -> Vec<Change> {
        let mut changes = Vec::new();
        let said = self.open.as_ref().map(|o| o.incident.statement());
        for finding in over {
            match &mut self.open {
                Some(open) if finding.first_bad < open.not_before => continue,
                Some(open) => absorb(open, finding, now),
                // It came and went between two evaluations.
                None if finding.is_sure() => self.open = Some(self.begin(now, finding)),
                None => {}
            }
            if let Some(open) = &mut self.open {
                open.passed = true;
            }
        }

        match active {
            Some(finding) => {
                if let Some(open) = &mut self.open {
                    if open.is_followed_by(finding) {
                        let lasted = now.wall_at(finding.first_bad) - open.incident.start;
                        if open.incident.level == Level::High || lasted >= FIRST_GUESS_MS {
                            open.last_bad = open.last_bad.min(finding.first_bad);
                            changes.extend(self.close(now));
                            let mut next = self.begin(now, finding);
                            next.not_before = finding.first_bad;
                            changes.push(Change::Write(next.incident.clone()));
                            self.open = Some(next);
                            return changes;
                        }
                        open.evidence = f64::NEG_INFINITY;
                    }
                }
                if let Some(open) = &mut self.open {
                    absorb(open, finding, now);
                    let resumed = open.quiet_since.take().is_some();
                    let changed = said != Some(open.incident.statement());
                    if resumed || changed || now.mono - open.written >= REFRESH_MS {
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
                    match open.quiet_since {
                        // Written as finished at once, and taken back if it returns soon.
                        None => {
                            open.quiet_since = Some(now.mono);
                            changes.push(Change::Write(finished(open, now)));
                        }
                        Some(quiet) if now.mono - quiet >= CLOSE_AFTER_MS => {
                            changes.extend(self.close(now));
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        changes
    }

    /// Ends the running incident.
    pub fn close(&mut self, now: Now) -> Option<Change> {
        let open = self.open.take()?;
        Some(Change::Write(finished(&open, now)))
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
            judged_from: finding.first_bad,
            not_before: i64::MIN,
            certain: false,
            passed: false,
            last_bad: finding.last_bad,
            quiet_since: None,
            written: now.mono,
        };
        absorb(&mut open, finding, now);
        open
    }
}

/// The incident as it looks when its last bad packet stays the last one.
fn finished(open: &Open, now: Now) -> Incident {
    Incident {
        end: Some(now.wall_at(open.last_bad).max(open.incident.start)),
        ..open.incident.clone()
    }
}

fn absorb(open: &mut Open, finding: &Finding, now: Now) {
    let incident = &mut open.incident;
    open.certain |= finding.is_sure();
    // The same trouble has come back.
    open.passed &= finding.level < Level::High || finding.segments != incident.segments;
    // The place comes from the verdict that rests on the most data, not from the one that
    // happened to sound the most confident. Once a fault has moved, the verdicts on both places
    // together are void.
    let mixed = finding.moved && open.judged_from >= finding.first_bad;
    if finding.evidence >= open.evidence || mixed {
        open.evidence = finding.evidence;
        open.judged_from = finding.first_bad;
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
    let first_bad = finding.first_bad.max(open.not_before);
    incident.start = incident.start.min(now.wall_at(first_bad));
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
            moved: false,
        }
    }

    const CABLE: &[Segment] = &[Segment::RouterProvider];

    #[track_caller]
    fn written(changes: &[Change]) -> Incident {
        let [Change::Write(incident)] = changes else {
            panic!("expected one incident, got {changes:?}");
        };
        incident.clone()
    }

    #[test]
    fn short_pauses_belong_to_the_same_incident() {
        let mut t = Tracker::default();
        let first = written(&t.update(at(5), Some(&finding(2, 5, CABLE, 0.99)), &[]));
        assert_eq!(first.end, None);
        // It looks finished as soon as it is quiet, and goes on when the fault returns.
        let quiet = written(&t.update(at(6), None, &[]));
        assert_eq!((quiet.key, quiet.end), (first.key, Some(at(5).wall)));
        for s in 7..14 {
            assert!(t.update(at(s), None, &[]).is_empty());
        }
        let again = written(&t.update(at(14), Some(&finding(13, 14, CABLE, 0.99)), &[]));
        assert_eq!((again.key, again.end), (first.key, None));
        let last = (15..40).flat_map(|s| t.update(at(s), None, &[])).last();
        let last = written(&[last.expect("the incident never closed")]);
        assert_eq!(last.key, first.key);
        assert_eq!(last.start, at(2).wall);
        assert_eq!(last.end, Some(at(14).wall));
        assert_eq!(last.segments, CABLE);
        assert!(t.current().is_none());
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
        let incident = written(&t.update(at(9), None, &[finding(3, 5, CABLE, 0.99)]));
        assert_eq!(incident.end, Some(at(5).wall));
        let last = written(&t.update(at(20), None, &[]));
        assert_eq!(last, incident);
        assert!(t.current().is_none());
    }

    #[test]
    fn one_bad_moment_is_one_incident_whatever_went_wrong_in_it() {
        let mut t = Tracker::default();
        let slow = Finding {
            kind: FaultKind::Delay,
            ..finding(3, 6, CABLE, 0.99)
        };
        let incident = written(&t.update(at(9), None, &[finding(4, 5, CABLE, 0.99), slow]));
        assert_eq!(incident.kind, FaultKind::Loss);
        assert_eq!(incident.start, at(3).wall);
        assert_eq!(incident.end, Some(at(6).wall));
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

    const PC: &[Segment] = &[Segment::PcRouter];

    #[test]
    fn a_fault_elsewhere_is_an_incident_of_its_own() {
        let mut t = Tracker::default();
        t.update(at(30), Some(&finding(0, 30, PC, 0.99)), &[]);
        // As long as the first fault goes on, another place is only another opinion on it.
        t.update(at(31), Some(&finding(28, 31, CABLE, 0.99)), &[]);
        assert_eq!(t.current().unwrap().segments, PC);

        let over = Finding {
            moved: true,
            ..finding(0, 32, PC, 0.99)
        };
        let next = finding(33, 38, CABLE, 0.99);
        let changes = t.update(at(38), Some(&next), &[over]);
        let [Change::Write(first), Change::Write(second)] = &changes[..] else {
            panic!("expected two incidents, got {changes:?}");
        };
        assert_eq!((&first.segments[..], first.end), (PC, Some(at(32).wall)));
        assert_eq!((&second.segments[..], second.end), (CABLE, None));
        assert_eq!(second.start, at(33).wall);
        assert_ne!(first.key, second.key);
    }

    #[test]
    fn a_first_guess_is_corrected() {
        let mut t = Tracker::default();
        let guess = Finding {
            level: Level::Medium,
            ..finding(0, 5, PC, 0.95)
        };
        t.update(at(5), Some(&guess), &[]);
        t.update(at(9), Some(&finding(6, 9, CABLE, 0.99)), &[guess]);
        let incident = t.current().unwrap();
        assert_eq!(incident.segments, CABLE);
        assert_eq!(incident.start, at(0).wall);
    }

    #[test]
    fn verdicts_on_two_places_at_once_are_void() {
        let mut t = Tracker::default();
        t.update(at(20), Some(&finding(0, 20, PC, 0.99)), &[]);
        let both = finding(0, 24, &[Segment::PcRouter, Segment::RouterProvider], 0.6);
        t.update(at(24), Some(&both), &[]);
        assert_eq!(t.current().unwrap().level, Level::Low);
        let alone = Finding {
            moved: true,
            ..finding(0, 20, PC, 0.99)
        };
        t.update(at(25), None, &[alone]);
        let incident = t.current().unwrap();
        assert_eq!((&incident.segments[..], incident.level), (PC, Level::High));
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
        let incident = written(&t.update(at(5), Some(&outage), &[]));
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
