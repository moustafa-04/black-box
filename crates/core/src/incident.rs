//! Turns the second-by-second verdicts into incidents with a start, an end and one location.

use crate::diagnosis::{FaultKind, Finding, Hint, Level, Segment, DEAD_MS};
use crate::model::Now;
use crate::pc::{self, Usage};
use crate::stream::Direction;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Quiet for this long means the incident is finished. Shorter pauses are the same incident.
const CLOSE_AFTER_MS: i64 = 10_000;
/// A doubtful finding is written down, marked as such, only if it does not go away by itself.
const DOUBT_FOR_MS: i64 = 10_000;
/// A verdict that was only fairly sure and lasted less than this was a first guess. What replaces it
/// corrects it, rather than being a second fault.
const FIRST_GUESS_MS: i64 = 20_000;
/// How often a running incident is refreshed in storage while nobody asks for it.
const REFRESH_MS: i64 = 15_000;
/// Trouble that has stopped and come back within this time is expected to do so again.
const RESTLESS_MS: i64 = 60_000;
/// While it does so, the line is said to be cut off now and then if it was within this time. Many a
/// spell is too short to tell, and the window would keep changing its mind.
const CUT_LATELY_MS: i64 = 300_000;
/// It is said to come and go if nothing was wrong for at least this share of the time. Even on a
/// weak line, every packet gets through for a moment now and then.
const PAUSES: f64 = 0.25;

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
    /// Averages over the whole incident. While the trouble pauses, nothing gets lost, but how much
    /// was added is about the late replies alone.
    pub loss_pct: f64,
    pub added_ms: f64,
    pub hint: Option<Hint>,
    /// Which way the packets got lost, and the longest that the game waited for one.
    pub direction: Option<Direction>,
    pub stall_ms: Option<u32>,
    /// What this PC had to do with it, if it was congestion.
    pub usage: Option<Usage>,
}

impl Incident {
    /// One that is not longer than this can be looked at as a whole.
    pub const FITS_MS: i64 = 40_000;

    /// The moment to look at: the middle, or the beginning if it is too long.
    pub fn focus(&self) -> i64 {
        let whole = self.end.filter(|end| end - self.start <= Self::FITS_MS);
        whole.map_or(self.start, |end| (self.start + end) / 2)
    }

    /// Whether something that this PC did was the reason.
    pub fn is_homemade(&self) -> bool {
        let usage = self.usage.as_ref();
        usage.is_some_and(|u| u.part == pc::Part::Cause)
    }

    /// Names were found all the time, but late.
    pub fn is_slow_dns(&self) -> bool {
        self.kind == FaultKind::Dns && self.added_ms > 0.0 && self.loss_pct == 0.0
    }

    /// What the user is told about it, apart from the numbers.
    fn statement(&self) -> (FaultKind, Vec<Segment>, Level) {
        (self.kind, self.segments.clone(), self.level)
    }
}

/// The times of the faults of the line, in monotonic milliseconds. Those that still go on have no
/// end in sight.
pub fn times<'a>(incidents: impl IntoIterator<Item = &'a Incident>, now: Now) -> Vec<(i64, i64)> {
    let faults = incidents.into_iter().filter(|i| i.kind != FaultKind::Dns);
    let time = |i: &Incident| {
        let end = i.end.map_or(i64::MAX, |end| now.mono_at(end));
        (now.mono_at(i.start), end)
    };
    faults.map(time).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Insert or replace.
    Write(Incident),
    /// It turned out not to be a fault.
    Discard(u64),
}

/// Packets sent at about the same time as the last lost one may already belong to what follows.
const TURN_MS: i64 = 1_000;
/// How far back the log can take what it said. A dead line is only recognized after a moment, and
/// until then it looks as if the weak line that it was had become worse.
const RECALL_MS: i64 = 8_000;
/// What is known about the place of a fault counts for this much evidence when the line goes on
/// being bad in another way.
const KNOWN_PLACE: f64 = 30.0;

/// A spell between a first and a last bad packet, in monotonic milliseconds.
#[derive(Debug, Clone, Copy)]
struct Spell {
    first: i64,
    last: i64,
}

impl Spell {
    fn of(finding: &Finding) -> Spell {
        Spell {
            first: finding.first_bad,
            last: finding.last_bad,
        }
    }

    fn length(self) -> i64 {
        self.last - self.first
    }
}

/// How bad the line was during a part of an incident.
#[derive(Debug, Clone, Copy)]
struct Part {
    spell: Spell,
    /// How bad it was times how long it was so, and how long that is known.
    sum: f64,
    known: f64,
}

/// How bad an incident was in one respect from its beginning to its end, put together from the
/// findings, each of which only knows the last part. What lies between two parts is a pause.
#[derive(Debug, Clone, Default)]
struct Course(VecDeque<Part>);

impl Course {
    /// More parts than there can be findings on the same packets. The oldest ones become one.
    const PARTS: usize = 240;

    fn add(&mut self, spell: Spell, value: Option<f64>) {
        // The latest finding knows best what happened since it began.
        while self.0.back().is_some_and(|p| p.spell.first >= spell.first) {
            self.0.pop_back();
        }
        if let Some(before) = self.0.back_mut().filter(|p| p.spell.last > spell.first) {
            let length = before.spell.length() as f64;
            before.spell.last = spell.first;
            let rest = before.spell.length() as f64 / length;
            before.sum *= rest;
            before.known *= rest;
        }
        let time = spell.length().max(1) as f64;
        self.0.push_back(Part {
            spell,
            sum: value.unwrap_or(0.0) * time,
            known: value.map_or(0.0, |_| time),
        });
        if self.0.len() > Self::PARTS {
            if let (Some(first), Some(second)) = (self.0.pop_front(), self.0.front_mut()) {
                second.spell.first = first.spell.first;
                second.sum += first.sum;
                second.known += first.known;
            }
        }
    }

    /// The share of a time in which nothing was wrong.
    fn pauses(&self, time: Spell) -> f64 {
        let first = self.0.front().map_or(time.last, |p| p.spell.first);
        let from = time.first.max(first);
        let bad = |p: &Part| (p.spell.last.min(time.last) - p.spell.first.max(from)).max(0);
        let bad: i64 = self.0.iter().map(bad).sum();
        1.0 - bad as f64 / (time.last - from).max(1) as f64
    }

    /// The average over a time of which the rest was fine.
    fn over(&self, length: i64) -> f64 {
        self.total(|p| p.sum) / length.max(1) as f64
    }

    /// The average over the time for which it is known.
    fn while_known(&self) -> f64 {
        self.total(|p| p.sum) / self.total(|p| p.known).max(1.0)
    }

    /// `sum` would call nothing at all "-0".
    fn total(&self, of: fn(&Part) -> f64) -> f64 {
        self.0.iter().map(of).fold(0.0, |total, part| total + part)
    }

    /// How long it is from the first to the last thing that either of the two knows.
    fn length_with(&self, other: &Course) -> i64 {
        let both = [self, other];
        let first = both.iter().filter_map(|c| c.0.front());
        let last = both.iter().filter_map(|c| c.0.back());
        let first = first.map(|p| p.spell.first).min();
        let last = last.map(|p| p.spell.last).max();
        last.zip(first).map_or(0, |(last, first)| last - first)
    }
}

#[derive(Debug, Clone)]
struct Open {
    incident: Incident,
    /// The percentage of lost packets, from the findings that know it.
    lost: Course,
    /// By how many milliseconds the replies were late. Every finding has its part here.
    added: Course,
    /// Strength of the verdict that the place was taken from, and where its data begins.
    evidence: f64,
    judged_from: i64,
    /// The number of lost pings that the direction rests on.
    compared: u32,
    /// Whether it was ever certain that there is a fault at all.
    certain: bool,
    /// The fault that it began with has stopped. What is measured now may belong to another one.
    passed: bool,
    noticed: i64,
    lasted: Spell,
    /// Nothing before this counts.
    earliest: i64,
    /// The latest spell without any answer, and how long the ones before it were together.
    silence: Option<Spell>,
    silent_before: i64,
    /// What was wrong while answers still came.
    weakness: Option<FaultKind>,
    /// What may become the next incident, or may turn out to be the end of this one.
    aside: Option<Spell>,
    quiet_since: Option<i64>,
    /// When it last came back after it had been quiet.
    returned: Option<i64>,
    /// When there was last no answer at all.
    dead_at: Option<i64>,
    written: i64,
}

impl Open {
    /// Whether this is a fault somewhere else, and not just a new opinion on the same one.
    fn is_followed_by(&self, finding: &Finding) -> bool {
        // Windows knows when the cable is out. That is a fact and not an opinion.
        let known = finding.evidence.is_infinite();
        (self.passed || known)
            && self.incident.level >= Level::Medium
            && finding.level == Level::High
            && self.is_elsewhere(finding)
    }

    /// Whether `finding` is about another fault that was over before this one began.
    fn came_after(&self, finding: &Finding) -> bool {
        finding.last_bad <= self.lasted.first && self.is_elsewhere(finding)
    }

    fn is_elsewhere(&self, finding: &Finding) -> bool {
        let here = &self.incident.segments;
        finding.segments.iter().all(|place| !here.contains(place))
    }

    /// Whether the line is dead now after it was only weak, or the other way round. Each of the two
    /// is an incident of its own once it has lasted a while. Otherwise a weak evening with one short
    /// outage would be written down as an outage that lasted all evening.
    fn is_apart_from(&self, finding: &Finding) -> bool {
        let was_dead = self.silence.is_some_and(|s| s.length() >= DEAD_MS);
        let later = finding.first_bad > self.lasted.last - TURN_MS;
        match (self.incident.kind, finding.kind) {
            (FaultKind::Outage, FaultKind::Outage) => {
                was_dead && later && Spell::of(finding).length() < DEAD_MS
            }
            (FaultKind::Outage, _) => was_dead && later,
            (_, FaultKind::Outage) => {
                self.noticed < finding.first_bad && finding.first_bad - self.lasted.first >= DEAD_MS
            }
            _ => false,
        }
    }

    /// Whether what is known about the place says more than `finding` does, and does not contradict.
    fn knows_better_than(&self, finding: &Finding) -> bool {
        let place = &self.incident.segments;
        self.incident.level > finding.level && place.iter().all(|s| finding.segments.contains(s))
    }

    /// It is an outage if nothing got through for at least half of the time.
    fn kind(&self) -> FaultKind {
        let silent = self.silent_before + self.silence.map_or(0, Spell::length);
        match self.weakness {
            Some(kind) if silent == 0 || silent * 2 < self.lasted.length() => kind,
            _ => FaultKind::Outage,
        }
    }

    /// The incident as it looks when its last bad packet stays the last one.
    fn finished(&self, now: Now) -> Incident {
        let last = self
            .lasted
            .last
            .max(self.aside.map_or(i64::MIN, |s| s.last));
        Incident {
            end: Some(now.wall_at(last).max(self.incident.start)),
            ..self.incident.clone()
        }
    }

    /// The spell that `finding` belongs to if it may become an incident of its own.
    fn aside_with(&self, finding: &Finding) -> Spell {
        let spell = Spell::of(finding);
        self.aside.map_or(spell, |aside| Spell {
            first: aside.first.min(spell.first),
            last: aside.last.max(spell.last),
        })
    }

    /// Since when it is a different fault, if it has been one for long enough.
    fn has_changed(&self, finding: &Finding) -> Option<i64> {
        let dead = |kind| kind == FaultKind::Outage;
        let aside = self.aside_with(finding);
        (self.is_apart_from(finding)
            && dead(finding.kind) != dead(self.incident.kind)
            && aside.length() >= DEAD_MS)
            .then_some(aside.first)
    }

    fn absorb(&mut self, finding: &Finding, now: Now) {
        self.aside = None;
        let incident = &mut self.incident;
        self.certain |= finding.is_sure();
        // The same trouble has come back.
        self.passed &= finding.level < Level::High || finding.segments != incident.segments;
        // The place comes from the verdict that rests on the most data, not from the one that
        // happened to sound the most confident. Once a fault has moved, the verdicts on both places
        // together are void.
        let mixed = finding.moved && self.judged_from >= finding.first_bad;
        if finding.evidence >= self.evidence || mixed {
            self.evidence = finding.evidence;
            self.judged_from = finding.first_bad;
            // Once a place has been named, it is not taken back while no other one is likely.
            let known = match incident.segments == finding.segments {
                true => incident.level.min(Level::Medium),
                false => Level::Low,
            };
            incident.segments.clone_from(&finding.segments);
            incident.confidence = finding.confidence;
            incident.level = finding.level.max(known);
        }
        let telling = finding.kind == incident.kind && finding.hint.is_some();
        if finding.kind > incident.kind || telling {
            incident.hint = finding.hint;
        }
        // Where the direction is not clear any more after more was lost, it is not told either.
        if let Some(compared) = finding.compared.filter(|c| c.lost >= self.compared) {
            self.compared = compared.lost;
            incident.direction = compared.direction;
        }
        incident.stall_ms = incident.stall_ms.max(finding.stall_ms);

        if finding.kind == FaultKind::Outage {
            // Single packets that were lost earlier have nothing to do with it.
            if self.silence.is_none() && self.noticed >= finding.first_bad {
                self.earliest = self.earliest.max(finding.first_bad);
                self.lasted.first = self.lasted.first.max(finding.first_bad);
            }
            let spell = Spell::of(finding);
            self.silence = Some(match self.silence {
                Some(before) if spell.first <= before.last => Spell {
                    last: spell.last,
                    ..before
                },
                before => {
                    self.silent_before += before.map_or(0, Spell::length);
                    spell
                }
            });
        } else {
            self.weakness = self.weakness.max(Some(finding.kind));
        }
        let first = finding.first_bad.max(self.earliest);
        self.lasted.first = self.lasted.first.min(first);
        // Before it is known that a fault has given way to another one, the two look like one.
        self.lasted.last = match finding.moved {
            true => finding.last_bad,
            false => self.lasted.last.max(finding.last_bad),
        };
        self.incident.start = now.wall_at(self.lasted.first);
        self.incident.kind = self.kind();

        let spell = Spell {
            first,
            last: finding.last_bad.max(first),
        };
        // How much gets lost in a queue is only known from the losses, however long it is slow.
        // Names that are found late are not lost.
        let lost = match finding.kind {
            FaultKind::Delay => false,
            FaultKind::Dns => finding.added_us.is_none(),
            _ => true,
        };
        if lost {
            self.lost.add(spell, Some(finding.rate * 100.0));
        }
        let added = finding.added_us.map(|us| f64::from(us) / 1000.0);
        self.added.add(spell, added);
        self.incident.loss_pct = self.lost.over(self.lost.length_with(&self.added));
        self.incident.added_ms = self.added.while_known();
    }
}

#[derive(Debug, Default)]
pub struct Tracker {
    first_key: u64,
    count: u64,
    open: Option<Open>,
    /// The incident that was closed last, until it is certain that its fault has stopped. A weak
    /// line looks fine for a while now and then, and what it loses next belongs to the same fault.
    closed: Option<Open>,
    /// The incidents that are closed cover what got lost until then. No other one reaches back into
    /// that time.
    told: Option<i64>,
    /// Faults that began before this belong to an incident that is closed.
    not_before: i64,
    /// What was known about the running incident lately, oldest first.
    past: VecDeque<(i64, Open)>,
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

    /// The kind of the fault that may not have stopped although its incident is closed, and when its
    /// first and its last bad packets were sent.
    pub fn closed(&self) -> Option<(FaultKind, i64, i64)> {
        let closed = self.closed.as_ref()?;
        let Spell { first, last } = closed.lasted;
        Some((closed.incident.kind, first, last))
    }

    /// That fault has stopped for certain.
    pub fn settle(&mut self) {
        self.closed = None;
    }

    /// The running incident as it stands now, which may be further than what was written last.
    pub fn progress(&self, now: Now) -> Option<Change> {
        let open = self.open.as_ref()?;
        Some(Change::Write(match open.quiet_since {
            None => open.incident.clone(),
            Some(_) => open.finished(now),
        }))
    }

    /// Adds what this PC has to do with the running incident. Whatever speaks most against it stays:
    /// a download that is over may well be the reason why the line recovers.
    pub fn note_usage(&mut self, usage: Usage) {
        if let Some(open) = &mut self.open {
            let known = open.incident.usage.as_ref();
            if open.quiet_since.is_none() && known.is_none_or(|k| usage.part >= k.part) {
                open.incident.usage = Some(usage);
            }
        }
    }

    /// Whether the running incident is a fault for certain, wherever it may be.
    pub fn is_certain(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.certain)
    }

    /// The certain fault that has stopped, though not long enough ago to call it over.
    pub fn lull(&self, now: Now) -> Option<Incident> {
        let open = self.open.as_ref()?;
        (open.certain && open.quiet_since.is_some()).then(|| open.finished(now))
    }

    /// The certain fault that has stopped and come back lately, and whether it really comes and
    /// goes. As long as that may happen again, there is one thing to say about it, whether it
    /// pauses at the moment or not.
    pub fn restless(&self, now: Now) -> Option<(Incident, bool)> {
        let open = self.open.as_ref()?;
        let lately = |at: i64| now.mono - at < RESTLESS_MS;
        if !open.certain || !open.returned.is_some_and(lately) {
            return None;
        }
        let mut incident = open.incident.clone();
        let was_dead = open.dead_at.is_some_and(|at| now.mono - at < CUT_LATELY_MS);
        if was_dead {
            incident.kind = FaultKind::Outage;
        }
        if open.quiet_since.is_some() {
            let since = (now.mono - open.lasted.first).max(1) as f64;
            incident.loss_pct *= (open.lasted.length() as f64 / since).min(1.0);
        }
        let pauses = open.added.pauses(Spell {
            first: now.mono - RESTLESS_MS,
            last: now.mono,
        });
        Some((incident, was_dead || pauses >= PAUSES))
    }

    /// Since when the line has been as bad as `finding` says, in wall-clock milliseconds, and the
    /// incident that knows its place better, if there is one.
    pub fn background(&self, now: Now, finding: &Finding) -> (i64, Option<&Incident>) {
        match &self.open {
            Some(open) if !open.is_apart_from(finding) => (open.incident.start, self.current()),
            Some(open) if open.knows_better_than(finding) => {
                (now.wall_at(finding.first_bad), self.current())
            }
            _ => (now.wall_at(finding.first_bad), None),
        }
    }

    pub fn update(&mut self, now: Now, active: Option<&Finding>, over: &[Finding]) -> Vec<Change> {
        let mut changes = Vec::new();
        let said = self.open.as_ref().map(|o| o.incident.statement());
        for finding in over {
            match &self.open {
                Some(_) if finding.first_bad < self.not_before => continue,
                Some(open) if open.came_after(finding) => {
                    // Nobody noticed it until something else went wrong.
                    if finding.is_sure() {
                        let missed = self.begin(now, finding).finished(now);
                        changes.push(Change::Write(missed));
                    }
                    continue;
                }
                Some(open) => {
                    let back = open.quiet_since.is_some() && finding.first_bad > open.lasted.last;
                    self.take(now, finding);
                    if let Some(open) = self.open.as_mut().filter(|_| back) {
                        open.quiet_since = None;
                        open.returned = Some(now.mono);
                    }
                }
                // It came and went between two evaluations.
                None if finding.is_sure() => self.open = Some(self.begin_or_reopen(now, finding)),
                None => {}
            }
            if let Some(open) = &mut self.open {
                open.passed = true;
            }
        }

        match active {
            Some(finding) => {
                if let Some(open) = &mut self.open {
                    let moved = open.is_followed_by(finding);
                    let before = finding.first_bad - open.lasted.first;
                    let guess =
                        before <= 0 || open.incident.level < Level::High && before < FIRST_GUESS_MS;
                    let since = match moved && !guess {
                        true => Some(finding.first_bad),
                        false => open.has_changed(finding),
                    };
                    if let Some(since) = since {
                        changes.extend(self.go_on(now, finding, since));
                        return changes;
                    }
                    if moved {
                        open.evidence = f64::NEG_INFINITY;
                    }
                    self.take(now, finding);
                }
                if let Some(open) = &mut self.open {
                    let resumed = open.quiet_since.take().is_some();
                    if resumed {
                        open.returned = Some(now.mono);
                    }
                    let changed = said != Some(open.incident.statement());
                    if resumed || changed || now.mono - open.written >= REFRESH_MS {
                        open.written = now.mono;
                        changes.push(Change::Write(open.incident.clone()));
                    }
                    return changes;
                }
                let since = *self.doubt_since.get_or_insert(now.mono);
                if finding.is_sure() || now.mono - since >= DOUBT_FOR_MS {
                    let open = self.begin_or_reopen(now, finding);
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
                            changes.push(Change::Write(open.finished(now)));
                        }
                        Some(quiet) if now.mono - quiet >= CLOSE_AFTER_MS => {
                            let closed = self.open.clone();
                            changes.extend(self.close(now));
                            self.closed = closed;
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
        self.closed = None;
        self.past.clear();
        self.not_before = i64::MIN;
        let open = self.open.take()?;
        self.told = Some(open.lasted.last);
        Some(Change::Write(open.finished(now)))
    }

    /// Drops the running incident, because it was a false alarm.
    pub fn discard(&mut self) -> Option<Change> {
        self.doubt_since = None;
        self.closed = None;
        self.past.clear();
        self.not_before = i64::MIN;
        self.open.take().map(|o| Change::Discard(o.incident.key))
    }

    /// Adds a finding to the running incident.
    fn take(&mut self, now: Now, finding: &Finding) {
        let Some(open) = &mut self.open else {
            return;
        };
        if finding.kind == FaultKind::Outage {
            open.dead_at = Some(finding.last_bad);
        }
        if !open.is_apart_from(finding) {
            open.absorb(finding, now);
            self.past.push_back((now.mono, open.clone()));
            let recent = now.mono - RECALL_MS;
            while self.past.get(1).is_some_and(|p| p.0 < recent) {
                self.past.pop_front();
            }
            return;
        }
        if finding.kind == FaultKind::Outage && open.aside.is_none() {
            while self.past.back().is_some_and(|p| p.0 > finding.first_bad) {
                self.past.pop_back();
            }
            if let Some((_, before)) = self.past.back() {
                *open = Open {
                    certain: open.certain,
                    passed: open.passed,
                    quiet_since: open.quiet_since,
                    returned: open.returned,
                    dead_at: open.dead_at,
                    written: open.written,
                    ..before.clone()
                };
            }
        }
        open.aside = Some(open.aside_with(finding));
    }

    /// Ends the running incident, and begins another one with what followed without a pause.
    fn go_on(&mut self, now: Now, finding: &Finding, since: i64) -> Vec<Change> {
        let mut next = self.begin(now, finding);
        next.noticed = since;
        next.earliest = since;
        next.lasted.first = since;
        next.incident.start = now.wall_at(since);
        let mut changes = Vec::new();
        if let Some(open) = &mut self.open {
            next.returned = open.returned;
            next.dead_at = next.dead_at.or(open.dead_at);
            if open.knows_better_than(finding) {
                next.incident.segments.clone_from(&open.incident.segments);
                next.incident.level = open.incident.level;
                next.incident.confidence = open.incident.confidence;
                next.evidence += KNOWN_PLACE;
            }
            open.aside = None;
            open.lasted.last = open.lasted.last.min(since);
            changes.extend(self.close(now));
        }
        changes.push(Change::Write(next.incident.clone()));
        self.not_before = since;
        self.open = Some(next);
        changes
    }

    /// Goes on with the incident that was closed last if `finding` rests on the same packets, and
    /// begins another one otherwise.
    fn begin_or_reopen(&mut self, now: Now, finding: &Finding) -> Open {
        let same = |o: &Open| finding.first_bad <= o.lasted.last && !o.is_apart_from(finding);
        let Some(mut open) = self.closed.take().filter(same) else {
            return self.begin(now, finding);
        };
        open.absorb(finding, now);
        open.quiet_since = None;
        open.returned = Some(now.mono);
        open.written = now.mono;
        open
    }

    fn begin(&mut self, now: Now, finding: &Finding) -> Open {
        let key = self.first_key + self.count;
        self.count += 1;
        let earliest = self.told.map_or(i64::MIN, |told| told + 1);
        let first = finding.first_bad.max(earliest);
        let mut open = Open {
            incident: Incident {
                key,
                start: now.wall_at(first),
                end: None,
                kind: finding.kind,
                segments: finding.segments.clone(),
                level: finding.level,
                confidence: finding.confidence,
                loss_pct: 0.0,
                added_ms: 0.0,
                hint: finding.hint,
                direction: None,
                stall_ms: None,
                usage: None,
            },
            lost: Course::default(),
            added: Course::default(),
            evidence: finding.evidence,
            judged_from: finding.first_bad,
            compared: 0,
            certain: false,
            passed: false,
            noticed: now.mono,
            lasted: Spell {
                first,
                last: finding.last_bad.max(first),
            },
            earliest,
            silence: None,
            silent_before: 0,
            weakness: None,
            aside: None,
            quiet_since: None,
            returned: None,
            dead_at: (finding.kind == FaultKind::Outage).then_some(finding.last_bad),
            written: now.mono,
        };
        open.absorb(finding, now);
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::Compared;
    use crate::window::Counts;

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
            pings: Counts::default(),
            compared: None,
            stall_ms: None,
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
    fn the_direction_comes_from_the_most_lost_pings() {
        let mut t = Tracker::default();
        let mut told = |second, compared: Option<(u32, Option<Direction>)>| {
            let seen = Finding {
                compared: compared.map(|(lost, direction)| Compared { lost, direction }),
                ..finding(2, second, CABLE, 0.99)
            };
            t.update(at(second), Some(&seen), &[]);
            t.current().unwrap().direction
        };
        let upload = Some(Direction::Upload);
        assert_eq!(told(5, None), None);
        assert_eq!(told(6, Some((5, upload))), upload);
        // Nothing to compare with, or a look at less than before.
        assert_eq!(told(7, None), upload);
        assert_eq!(told(8, Some((4, None))), upload);
        // It was a coincidence after all.
        assert_eq!(told(9, Some((20, None))), None);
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
    fn a_running_incident_can_be_asked_for_before_its_next_refresh() {
        let mut t = Tracker::default();
        written(&t.update(at(5), Some(&finding(4, 5, CABLE, 0.99)), &[]));
        let mut milder = finding(4, 9, CABLE, 0.99);
        milder.rate = 0.2;
        assert_eq!(t.update(at(9), Some(&milder), &[]), []);
        let now = written(&[t.progress(at(9)).unwrap()]);
        assert_eq!((now.end, now.loss_pct.round()), (None, 20.0));

        // While it pauses, it looks as finished as it was written.
        let paused = t.update(at(10), None, &[]);
        assert_eq!(paused, [t.progress(at(10)).unwrap()]);
        t.update(at(20), None, &[]);
        assert_eq!(t.progress(at(20)), None);
    }

    #[test]
    fn how_much_was_lost_stays_known_while_the_line_is_only_slow() {
        let slow = |from, to| Finding {
            kind: FaultKind::Delay,
            rate: 1.0,
            added_us: Some(60_000),
            ..finding(from, to, CABLE, 0.99)
        };
        let lossy = |from, to| Finding {
            rate: 0.3,
            added_us: Some(60_000),
            ..finding(from, to, CABLE, 0.99)
        };
        let mut t = Tracker::default();
        t.update(at(5), Some(&slow(0, 5)), &[]);
        t.update(at(20), Some(&lossy(5, 20)), &[]);
        // It was slow since before that, and nothing gets lost any more.
        t.update(at(25), Some(&slow(0, 25)), &[]);
        t.update(at(30), Some(&slow(0, 30)), &[]);
        let incident = t.current().unwrap();
        assert_eq!(incident.kind, FaultKind::Loss);
        assert_eq!(incident.loss_pct.round(), 15.0);
        assert_eq!(incident.added_ms.round(), 60.0);

        // The last packet that got lost was sent after the last one that was late.
        let mut t = Tracker::default();
        t.update(at(30), Some(&lossy(0, 30)), &[]);
        t.update(at(31), Some(&slow(0, 20)), &[]);
        assert_eq!(t.current().unwrap().loss_pct.round(), 30.0);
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

    /// Nothing is wrong during these seconds. Returns what was written.
    fn quiet(t: &mut Tracker, seconds: std::ops::Range<i64>) -> Vec<Change> {
        seconds.flat_map(|s| t.update(at(s), None, &[])).collect()
    }

    #[test]
    fn a_fault_that_was_not_over_goes_on_in_its_incident() {
        let mut t = Tracker::default();
        let first = written(&t.update(at(20), Some(&finding(2, 20, CABLE, 0.99)), &[]));
        let closed = quiet(&mut t, 21..40);
        assert_eq!(written(&closed[1..]).end, Some(at(20).wall));
        assert!(t.current().is_none());
        assert_eq!(t.closed(), Some((FaultKind::Loss, 2_000, 20_000)));

        // The next lost packets only mean something together with the ones from before.
        let again = written(&t.update(at(40), Some(&finding(2, 40, CABLE, 0.99)), &[]));
        assert_eq!((again.key, again.end), (first.key, None));
        assert_eq!(again.start, at(2).wall);
        assert_eq!(t.closed(), None);
        // It is still the same one when it is noticed after it stopped again.
        quiet(&mut t, 41..60);
        let once_more = finding(2, 61, CABLE, 0.99);
        let changes = t.update(at(65), None, &[once_more]);
        let last = changes.last().cloned();
        let last = written(&[last.expect("nothing was written")]);
        assert_eq!((last.key, last.end), (first.key, Some(at(61).wall)));
    }

    #[test]
    fn no_incident_reaches_back_into_one_that_is_closed() {
        let mut t = Tracker::default();
        let first = written(&t.update(at(20), Some(&finding(2, 20, CABLE, 0.99)), &[]));
        quiet(&mut t, 21..40);
        let next = written(&t.update(at(41), Some(&finding(38, 41, CABLE, 0.99)), &[]));
        assert_ne!(next.key, first.key);
        assert_eq!(next.start, at(38).wall);
        // Seen as a whole, the line may have been bad all along. The first part has been told.
        t.update(at(60), Some(&finding(2, 60, CABLE, 0.99)), &[]);
        assert_eq!(t.current().unwrap().start, at(20).wall + 1);

        // Once it is certain that the fault has stopped, there is nothing to go on with.
        quiet(&mut t, 61..80);
        t.settle();
        let other = written(&t.update(at(90), Some(&finding(59, 90, CABLE, 0.99)), &[]));
        assert_ne!(other.key, next.key);
        assert_eq!(other.start, at(60).wall + 1);
    }

    #[test]
    fn a_fault_that_shows_only_later_has_an_incident_of_its_own() {
        let mut t = Tracker::default();
        let outage = Finding {
            kind: FaultKind::Outage,
            ..finding(50, 53, PC, 0.99)
        };
        let running = written(&t.update(at(53), Some(&outage), &[]));
        let before = Finding {
            moved: true,
            ..finding(10, 50, &[Segment::Game], 0.99)
        };
        let still = Finding {
            last_bad: 60_000,
            ..outage
        };
        let missed = written(&t.update(at(60), Some(&still), &[before]));
        assert_eq!(missed.segments, [Segment::Game]);
        assert_eq!(missed.start, at(10).wall);
        assert_eq!(missed.end, Some(at(50).wall));
        let now = t.current().unwrap();
        assert_eq!((now.key, &now.segments[..]), (running.key, PC));
        assert_eq!((now.start, now.end), (at(50).wall, None));
    }

    #[test]
    fn a_verdict_on_the_same_time_corrects_the_one_before() {
        let mut t = Tracker::default();
        let first = written(&t.update(at(5), Some(&finding(1, 5, CABLE, 0.99)), &[]));
        // Windows says that it is the cable next to the PC.
        let known = Finding {
            kind: FaultKind::Outage,
            evidence: f64::INFINITY,
            ..finding(1, 6, PC, 0.99)
        };
        let corrected = written(&t.update(at(6), Some(&known), &[]));
        assert_eq!((corrected.key, &corrected.segments[..]), (first.key, PC));
        assert_eq!((corrected.start, corrected.end), (at(1).wall, None));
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
