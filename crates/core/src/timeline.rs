//! What happened between two times, in as many steps as a chart can show.

use crate::baseline;
use crate::diagnosis::{FaultKind, Level, Segment};
use crate::incident::Incident;
use crate::model::{Role, Target, TargetId};
use crate::moment::{Cause, Moment};
use crate::stats;
use crate::store::{Result, Store, DAY_MS};
use crate::text;
use serde::Serialize;
use std::collections::HashMap;

const MINUTE_MS: i64 = 60_000;
/// Steps of a minute or more are put together from the summaries of the minutes.
const STEPS_MS: [i64; 7] = [
    1_000,
    2_000,
    5_000,
    10_000,
    MINUTE_MS,
    2 * MINUTE_MS,
    5 * MINUTE_MS,
];
/// More than anybody can see.
const MOST_STEPS: i64 = 4_000;
/// So long without any measurement is worth showing. A single one may come a little late.
const HOLE_MS: i64 = 15_000;
/// If nothing at all comes back for so long, and it was no fault, then pings were blocked.
const BLOCKED_MS: i64 = 60_000;

/// One step of the time. The reply times are those of the nearest public server. Of the losses,
/// the least count, because trouble that only one server has is not a fault of the line.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Point {
    /// When the step begins.
    pub at: i64,
    /// The usual reply time in it, the one that 19 of 20 stay below, and the longest. They can be
    /// unknown although something came back.
    pub ms: Option<f64>,
    pub high_ms: Option<f64>,
    pub worst_ms: Option<f64>,
    pub sent: u32,
    pub lost: u32,
}

/// A row of the chart: a place where something can go wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    /// The PC itself: it filled the line, or it was too busy.
    Pc,
    PcRouter,
    RouterMiddle,
    MiddleProvider,
    RouterProvider,
    Provider,
    Game,
    Dns,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub lane: Lane,
    pub name: &'static str,
}

/// A fault, or several that the chart cannot show apart.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Span {
    pub start: i64,
    /// `None` while it is going on.
    pub end: Option<i64>,
    /// If there is more than one, it was in one of them.
    pub lanes: Vec<Lane>,
    pub count: u32,
    /// About the longest one.
    pub text: String,
    pub level: Level,
}

/// A moment at which the user felt lag.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Flag {
    pub at: i64,
    /// Empty if nothing was wrong, or if nobody knows.
    pub lanes: Vec<Lane>,
    pub text: String,
    pub level: Option<Level>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Absence {
    /// Nothing was recorded yet.
    Before,
    /// The PC or the app did not run, or the network was not there yet.
    Off,
    /// The network let no pings through.
    Blocked,
}

/// A time of which nothing can be said. It is never an outage.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Void {
    pub start: i64,
    pub end: i64,
    pub kind: Absence,
    pub text: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Period {
    pub start: i64,
    /// `None` while it is going on.
    pub end: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Timeline {
    /// What was asked for, in whole steps.
    pub from: i64,
    pub to: i64,
    pub step_ms: i64,
    /// The steps in which anything was measured, oldest first.
    pub points: Vec<Point>,
    pub usual_ms: Option<f64>,
    pub rows: Vec<Row>,
    pub spans: Vec<Span>,
    pub flags: Vec<Flag>,
    pub voids: Vec<Void>,
    /// When the game ran, and when it talked to a game server, as far as anybody listened.
    pub games: Vec<Period>,
    pub matches: Vec<Period>,
}

/// Everything between these times. The steps are at least as long as wanted, and longer where the
/// records do not say more.
pub fn read(store: &Store, from: i64, to: i64, wanted: i64, now: i64) -> Result<Timeline> {
    let step = allowed_step(store, from, to, wanted)?;
    let (from, to) = (
        floor(from, step),
        ceil(to, step).max(floor(from, step) + step),
    );
    let outside = outside(store)?;
    let usual = usual(store, &outside, to)?;
    let points = points(store, &outside, &usual, from, to, step)?;
    let faults = store.incidents_between(from, to)?;
    let middle = store.targets()?.iter().any(|t| t.role == Role::Middle);
    let period = |(start, end)| Period { start, end };
    let games = store.games_between(from, to)?.into_iter().map(period);
    let matches = store.matches_between(from, to)?;
    let matches = matches.into_iter().map(|m| period((m.start, Some(m.end))));
    // It does not come and go while somebody moves through the last days.
    let names_failed =
        store.names_failed(now - 7 * DAY_MS)? || faults.iter().any(|f| f.kind == FaultKind::Dns);
    Ok(Timeline {
        from,
        to,
        step_ms: step,
        usual_ms: usual_now(store, &usual)?.map(to_ms),
        rows: rows(middle, names_failed),
        // Two steps are about as many points on the screen.
        spans: spans(&faults, middle, 2 * step),
        flags: store
            .moments_between(from, to)?
            .iter()
            .map(|m| flag(m, middle))
            .collect(),
        voids: voids(store, &points, &faults, (from, to.min(now)), step)?,
        points,
        games: games.collect(),
        matches: matches.collect(),
    })
}

/// What is usual on the network of now. On another one it may be something quite different.
fn usual_now(store: &Store, usual: &HashMap<TargetId, u32>) -> Result<Option<u32>> {
    let here = store.targets()?;
    let here = here.iter().filter_map(|t| usual.get(&t.id));
    Ok(here.min().or(usual.values().min()).copied())
}

fn floor(time: i64, step: i64) -> i64 {
    time.div_euclid(step) * step
}

fn ceil(time: i64, step: i64) -> i64 {
    floor(time + step - 1, step)
}

fn allowed_step(store: &Store, from: i64, to: i64, wanted: i64) -> Result<i64> {
    let wanted = wanted.max((to - from) / MOST_STEPS);
    let coarse = from < store.raw_since()?;
    let fits = |step: &i64| *step >= wanted && (*step >= MINUTE_MS || !coarse);
    let longest = STEPS_MS[STEPS_MS.len() - 1];
    Ok(STEPS_MS
        .into_iter()
        .find(fits)
        .unwrap_or_else(|| ceil(wanted, longest)))
}

/// The public servers, also those of earlier times.
fn outside(store: &Store) -> Result<Vec<TargetId>> {
    let targets = store.known_targets()?.into_iter();
    let outside = targets.filter(|t| t.role == Role::Internet);
    Ok(outside.map(|t: Target| t.id).collect())
}

pub(crate) fn to_ms(us: u32) -> f64 {
    (f64::from(us) / 100.0).round() / 10.0
}

// ---- the ping ---------------------------------------------------------------------------------

/// What one target did in one step.
#[derive(Debug, Default)]
struct Tally {
    /// Of whole minutes.
    medians: Vec<u32>,
    /// Single replies, where there is no summary of the minute.
    replies: Vec<u32>,
    high: Option<u32>,
    worst: Option<u32>,
    sent: u32,
    lost: u32,
}

impl Tally {
    fn close(mut self) -> Part {
        let high = self.high.max(stats::percentile(&mut self.replies, 0.95));
        let worst = self.worst.max(self.replies.iter().max().copied());
        self.medians.extend(stats::median(&mut self.replies));
        Part {
            ms: stats::median(&mut self.medians),
            high,
            worst,
            sent: self.sent,
            lost: self.lost,
        }
    }
}

/// The same when the step is over. The times are in microseconds.
#[derive(Debug, Clone, Copy)]
struct Part {
    ms: Option<u32>,
    high: Option<u32>,
    worst: Option<u32>,
    sent: u32,
    lost: u32,
}

impl Part {
    fn share_lost(&self) -> f64 {
        f64::from(self.lost) / f64::from(self.sent.max(1))
    }
}

type Parts = Vec<(TargetId, Part)>;

/// Puts together what comes in the order of the times.
#[derive(Debug)]
struct Steps {
    length: i64,
    /// The step that is not complete yet.
    at: i64,
    tallies: Vec<(TargetId, Tally)>,
    /// The latest step in which each target was asked.
    asked: Vec<(TargetId, i64)>,
    done: Vec<(i64, Parts)>,
}

impl Steps {
    fn tally(&mut self, time: i64, target: TargetId) -> &mut Tally {
        let at = floor(time, self.length);
        if at != self.at {
            self.close();
            self.at = at;
        }
        let known = self.tallies.iter().position(|t| t.0 == target);
        let index = known.unwrap_or_else(|| {
            self.tallies.push((target, Tally::default()));
            self.tallies.len() - 1
        });
        &mut self.tallies[index].1
    }

    fn close(&mut self) {
        self.asked.retain(|(target, at)| {
            let again = self.tallies.iter().any(|t| t.0 == *target);
            !again && self.at - at <= 2 * self.length
        });
        // In short steps not every one of them has its turn.
        let all_asked = self.asked.is_empty();
        let now = self.tallies.iter().map(|t| (t.0, self.at));
        self.asked.extend(now);
        let parts: Parts = self
            .tallies
            .drain(..)
            .map(|(t, y)| (t, y.close()))
            .collect();
        // Another one might have answered, had it been asked.
        let answered = parts.iter().any(|(_, part)| part.lost < part.sent);
        if answered || (all_asked && !parts.is_empty()) {
            self.done.push((self.at, parts));
        }
    }
}

/// One line from what several public servers answered. They are not equally far away, so the line
/// is about the nearest one. It would jump if another one took its place whenever it has no turn.
fn nearest(done: &[(i64, Parts)], usual: &HashMap<TargetId, u32>) -> Vec<Point> {
    /// So long without a reply is nothing special: the page draws the line through.
    const PAUSE_MS: i64 = 10_000;
    let mut usual = usual.clone();
    let mut medians: HashMap<TargetId, Vec<u32>> = HashMap::new();
    for (target, part) in done.iter().flat_map(|(_, parts)| parts) {
        if !usual.contains_key(target) {
            medians.entry(*target).or_default().extend(part.ms);
        }
    }
    // In the first minutes, nothing else is known.
    let early = medians.into_iter();
    usual.extend(early.filter_map(|(target, mut ms)| Some((target, stats::median(&mut ms)?))));
    let near = usual.iter().min_by_key(|(target, ms)| (**ms, **target));

    let answers = |parts: &Parts| {
        let own = parts
            .iter()
            .find(|(target, _)| Some(target) == near.map(|n| n.0));
        own.is_some_and(|(_, part)| part.ms.is_some())
    };
    let replied: Vec<bool> = done.iter().map(|(_, parts)| answers(parts)).collect();
    let soon = |index: usize| {
        let (at, near_by) = (done[index].0, |i: &usize| replied[*i]);
        let close = |i: &usize| (done[*i].0 - at).abs() < PAUSE_MS;
        let before = (0..index).rev().take_while(close).any(|i| near_by(&i));
        before
            || (index + 1..done.len())
                .take_while(close)
                .any(|i| near_by(&i))
    };

    let point = |(index, (at, parts)): (usize, &(i64, Parts))| {
        let least = |of: fn(&Part) -> Option<u32>| match replied[index] {
            true => parts.iter().filter_map(|(_, part)| of(part)).min(),
            false if soon(index) => None,
            // How much longer than usual the others took tells how long this one would have.
            false => {
                let later = |(target, part): &(TargetId, Part)| {
                    Some(of(part)?.saturating_sub(*usual.get(target)?))
                };
                Some(near?.1 + parts.iter().filter_map(later).min()?)
            }
        };
        let shares = parts.iter().map(|(_, part)| part);
        let best = shares.min_by(|a, b| a.share_lost().total_cmp(&b.share_lost()))?;
        Some(Point {
            at: *at,
            ms: least(|p| p.ms).map(to_ms),
            high_ms: least(|p| p.high).map(to_ms),
            worst_ms: least(|p| p.worst).map(to_ms),
            sent: best.sent,
            lost: best.lost,
        })
    };
    done.iter().enumerate().filter_map(point).collect()
}

fn points(
    store: &Store,
    targets: &[TargetId],
    usual: &HashMap<TargetId, u32>,
    from: i64,
    to: i64,
    length: i64,
) -> Result<Vec<Point>> {
    let mut steps = Steps {
        length,
        at: i64::MIN,
        tallies: Vec::new(),
        asked: Vec::new(),
        done: Vec::new(),
    };
    let mut rest = from;
    if length >= MINUTE_MS {
        // The latest minute or two have no summary yet.
        rest = store.summarized_to()?.max(from);
        for minute in store.minutes(from, to)? {
            if targets.contains(&minute.target) {
                let tally = steps.tally(minute.minute * MINUTE_MS, minute.target);
                tally.medians.extend(minute.p50_us);
                tally.high = tally.high.max(minute.p95_us);
                tally.worst = tally.worst.max(minute.max_us);
                tally.sent += minute.sent;
                tally.lost += minute.lost;
            }
        }
    }
    store.each_sample(Some(targets), rest, to, |sample| {
        let tally = steps.tally(sample.ts, sample.target);
        tally.sent += 1;
        match sample.outcome.rtt_us() {
            None => tally.lost += 1,
            // Long packets take longer on slow lines, so they stay out of the reply times.
            Some(_) if sample.large => {}
            Some(rtt_us) => tally.replies.push(rtt_us),
        }
    })?;
    steps.close();
    Ok(nearest(&steps.done, usual))
}

/// How long a ping to each of them usually took on the day before `to`.
fn usual(store: &Store, targets: &[TargetId], to: i64) -> Result<HashMap<TargetId, u32>> {
    let mut found = HashMap::new();
    for target in targets {
        let mut medians = store.medians(*target, to - DAY_MS, to)?;
        found.extend(baseline::usual(&mut medians).map(|us| (*target, us)));
    }
    Ok(found)
}

// ---- faults -----------------------------------------------------------------------------------

fn rows(middle: bool, names_failed: bool) -> Vec<Row> {
    let cable: &[Lane] = match middle {
        true => &[Lane::RouterMiddle, Lane::MiddleProvider],
        false => &[Lane::RouterProvider],
    };
    let lanes = [Lane::Pc, Lane::PcRouter].iter().chain(cable);
    let lanes = lanes.chain(&[Lane::Provider, Lane::Game]);
    let names = [Lane::Dns];
    let lanes = lanes.chain(names.iter().filter(|_| names_failed));
    lanes
        .map(|lane| Row {
            lane: *lane,
            name: text::lane(*lane),
        })
        .collect()
}

/// The same places on the route as it is known now, in its order. The records may be older than
/// what is known about an intermediate router.
pub(crate) fn on_route(segments: &[Segment], middle: bool) -> Vec<Segment> {
    use Segment::{MiddleProvider, RouterMiddle, RouterProvider};
    let now = |segment: Segment| match segment {
        RouterProvider if middle => vec![RouterMiddle, MiddleProvider],
        RouterMiddle | MiddleProvider if !middle => vec![RouterProvider],
        same => vec![same],
    };
    let mut places: Vec<Segment> = segments.iter().copied().flat_map(now).collect();
    places.sort_unstable();
    places.dedup();
    places
}

/// The rows that a place belongs to.
fn lanes(segments: &[Segment], middle: bool) -> Vec<Lane> {
    let lane = |segment| match segment {
        Segment::PcRouter => Lane::PcRouter,
        Segment::RouterMiddle => Lane::RouterMiddle,
        Segment::MiddleProvider => Lane::MiddleProvider,
        Segment::RouterProvider => Lane::RouterProvider,
        Segment::Provider => Lane::Provider,
        Segment::Game => Lane::Game,
        Segment::Dns => Lane::Dns,
    };
    on_route(segments, middle).into_iter().map(lane).collect()
}

/// Faults in the same place with less than `near` between them become one.
fn spans(faults: &[Incident], middle: bool, near: i64) -> Vec<Span> {
    /// A fault that has not ended is longer than all others.
    fn length(start: i64, end: Option<i64>) -> i64 {
        end.map_or(i64::MAX, |end| end - start)
    }
    // Each with the length of its longest fault.
    let mut spans: Vec<(Span, i64)> = Vec::new();
    for fault in faults {
        let (text, level) = text::incident(fault);
        let span = Span {
            start: fault.start,
            end: fault.end,
            lanes: match fault.is_homemade() {
                true => vec![Lane::Pc],
                false => lanes(&fault.segments, middle),
            },
            count: 1,
            text,
            level,
        };
        let length = length(span.start, span.end);
        let alike = |s: &&mut (Span, i64)| {
            s.0.lanes == span.lanes && (s.0.level == Level::Low) == (level == Level::Low)
        };
        let before = spans.iter_mut().rev().find(alike);
        match before.filter(|s| s.0.end.is_none_or(|end| span.start - end <= near)) {
            Some((before, longest)) => {
                before.end = before.end.zip(span.end).map(|(a, b)| a.max(b));
                before.count += 1;
                before.level = before.level.max(level);
                if length > *longest {
                    (*longest, before.text) = (length, span.text);
                }
            }
            None => spans.push((span, length)),
        }
    }
    let mut spans: Vec<Span> = spans.into_iter().map(|(span, _)| span).collect();
    for span in spans.iter_mut().filter(|s| s.count > 1) {
        span.text = text::several_faults(span.count, &span.text);
    }
    spans
}

fn flag(moment: &Moment, middle: bool) -> Flag {
    let verdict = moment.verdict.as_ref();
    Flag {
        at: moment.at,
        lanes: match verdict.map(|v| &v.cause) {
            Some(Cause::Line { segments, .. }) => lanes(segments, middle),
            Some(Cause::OwnTraffic | Cause::Pc) => vec![Lane::Pc],
            Some(Cause::Nothing | Cause::Unknown) | None => Vec::new(),
        },
        text: text::moment(moment),
        level: verdict.and_then(text::sureness_of_moment),
    }
}

// ---- nothing to show --------------------------------------------------------------------------

/// The parts of a time, given by its beginning and end, that none of the others covers.
fn without(time: (i64, i64), others: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut others = others.to_vec();
    others.sort_unstable();
    let mut rest = Vec::new();
    let mut from = time.0;
    for (start, end) in others.into_iter().chain([(time.1, time.1)]) {
        if start.min(time.1) > from {
            rest.push((from, start.min(time.1)));
        }
        from = from.max(end);
    }
    rest
}

fn voids(
    store: &Store,
    points: &[Point],
    faults: &[Incident],
    time: (i64, i64),
    step: i64,
) -> Result<Vec<Void>> {
    let mut voids: Vec<Void> = Vec::new();
    let mut add = |(start, end): (i64, i64), kind, text| {
        let (start, end) = (start.max(time.0), end.min(time.1));
        if start < end {
            voids.push(Void {
                start,
                end,
                kind,
                text,
            });
        }
    };
    let begun = store.first_seen()?.unwrap_or(i64::MAX);
    add((i64::MIN, begun), Absence::Before, text::not_yet());
    let gaps = store.gaps_between(time.0, time.1)?;
    for gap in &gaps {
        let text = text::gap(gap.reason);
        add((gap.start, gap.end), Absence::Off, text);
    }

    // What was lost during a fault was lost for a reason.
    let faults = faults.iter().filter(|f| f.kind != FaultKind::Dns);
    let faults = faults.map(|f| (f.start, f.end.unwrap_or(i64::MAX)));
    let gaps = gaps.iter().map(|gap| (gap.start, gap.end));
    let known = faults.chain(gaps).chain([(i64::MIN, begun)]);
    let known: Vec<(i64, i64)> = known.collect();
    let is_silent = |p: &Point| p.lost == p.sent;
    let alike = points.chunk_by(|a, b| is_silent(a) == is_silent(b));
    for silent in alike.filter(|points| is_silent(&points[0])) {
        let rest = runs(silent, step);
        let rest = rest.into_iter().flat_map(|run| without(run, &known));
        for rest in rest.filter(|(start, end)| end - start >= BLOCKED_MS) {
            add(rest, Absence::Blocked, text::blocked_then());
        }
    }

    let measured = runs(points, step).into_iter();
    let explained = voids.iter().map(|v| (v.start, v.end));
    let covered: Vec<(i64, i64)> = measured.chain(explained).collect();
    // A step with nothing in it can be a matter of luck.
    let worth = |hole: &(i64, i64)| hole.1 - hole.0 >= HOLE_MS.max(2 * step);
    for (start, end) in without(time, &covered).into_iter().filter(worth) {
        voids.push(Void {
            start,
            end,
            kind: Absence::Off,
            text: text::no_data(),
        });
    }
    voids.sort_by_key(|v| v.start);
    Ok(voids)
}

/// The times that these steps cover without a pause worth mentioning.
fn runs(points: &[Point], step: i64) -> Vec<(i64, i64)> {
    // In short steps, some have to do without a ping.
    let pause = step.clamp(3_000, 5_000);
    let mut runs: Vec<(i64, i64)> = Vec::new();
    for point in points {
        match runs.last_mut() {
            Some(run) if point.at - run.1 <= pause => run.1 = point.at + step,
            _ => runs.push((point.at, point.at + step)),
        }
    }
    runs
}
