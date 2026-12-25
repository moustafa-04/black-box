//! Explains the moments at which the user felt lag, from everything measured around them.

use crate::diagnosis::{self, FaultKind, Finding, Hint, Level, Segment, Station, Witnesses};
use crate::incident::{self, Incident};
use crate::model::{Now, Role};
use crate::pc::{self, History, Load, Part, Usage};
use crate::stats;
use crate::stream::{Direction, Stream};
use crate::window::Shows;
use serde::{Deserialize, Serialize};

/// Everything measured this long before and after a moment is kept with it.
pub const AROUND_MS: i64 = 30_000;
/// What was felt has most likely happened between these two, seen from the moment.
const BEFORE_MS: i64 = 15_000;
const AFTER_MS: i64 = 2_000;
/// Without measurements for at least this long before the moment, nothing can be ruled out.
const SEEN_MS: i64 = 8_000;
/// A game that sends nothing for so long has stood still itself.
pub(crate) const HANG_MS: u32 = 200;
/// Shorter waits for the server are bridged by the game. Longer ones are felt.
const WAIT_MS: u32 = 200;

/// A moment at which the user said that it lags.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    /// Wall-clock milliseconds. No two moments have the same.
    pub at: i64,
    /// `None` until there has been time to look.
    pub verdict: Option<Explanation>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Explanation {
    pub cause: Cause,
    pub level: Level,
    pub facts: Facts,
}

impl Explanation {
    /// For a moment that nobody could look at.
    pub const NONE: Explanation = Explanation {
        cause: Cause::Unknown,
        level: Level::Low,
        facts: Facts {
            sent: 0,
            lost: 0,
            lost_in_row: 0,
            usual_ms: None,
            worst_ms: None,
            jitter_ms: None,
            receive_gap_ms: None,
            send_gap_ms: None,
            direction: None,
            load: None,
            usage: None,
        },
    };
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Cause {
    /// Something on the way to the game server, or the server itself.
    Line {
        kind: FaultKind,
        segments: Vec<Segment>,
        hint: Option<Hint>,
    },
    /// A program on this PC filled the line.
    OwnTraffic,
    /// This PC was too busy, or stood still.
    Pc,
    /// Whatever was measured was fine.
    Nothing,
    /// Hardly anything was measured.
    Unknown,
}

/// What was measured around the moment, whether it explains anything or not.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    /// Pings to the far end: the game server if it answers, and otherwise the internet.
    pub sent: u32,
    pub lost: u32,
    pub lost_in_row: u32,
    pub usual_ms: Option<f64>,
    pub worst_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    /// The longest that the game waited for a packet from its server, and the server for one from
    /// the game, if anybody listened to that.
    pub receive_gap_ms: Option<u32>,
    pub send_gap_ms: Option<u32>,
    /// Which way the packets got lost.
    pub direction: Option<Direction>,
    /// The most that this PC did.
    pub load: Option<Load>,
    /// What this PC has to do with a slow line.
    pub usage: Option<Usage>,
}

/// Everything there is to go by.
#[derive(Debug, Clone, Copy)]
pub struct Evidence<'a> {
    pub witnesses: &'a Witnesses<'a>,
    pub stream: &'a Stream,
    pub loads: &'a History,
    /// The faults that were noticed without anybody asking.
    pub incidents: &'a [Incident],
}

/// Something that was wrong between this PC and the game server.
struct Line {
    kind: FaultKind,
    segments: Vec<Segment>,
    hint: Option<Hint>,
    direction: Option<Direction>,
    level: Level,
    /// Monotonic.
    since: i64,
}

impl Line {
    fn found(finding: Finding, evidence: &Evidence, now: Now) -> Line {
        let (from, to) = (finding.first_bad, finding.last_bad);
        let compare = || {
            let troubles = incident::times(evidence.incidents, now);
            let stream = evidence.stream;
            stream.compare(finding.pings, from, to, &troubles)
        };
        let compared = (finding.kind == FaultKind::Loss).then(compare).flatten();
        Line {
            direction: compared.and_then(|c| c.direction),
            hint: (finding.kind == FaultKind::Delay).then_some(Hint::Congestion),
            kind: finding.kind,
            segments: finding.segments,
            level: finding.level,
            since: finding.first_bad,
        }
    }

    fn known(incident: &Incident, now: Now) -> Line {
        Line {
            kind: incident.kind,
            segments: incident.segments.clone(),
            hint: incident.hint,
            direction: incident.direction,
            level: incident.level,
            since: now.mono_at(incident.start),
        }
    }
}

/// `until` is the time up to which all results are in.
pub fn explain(evidence: &Evidence, at: Now, until: i64) -> Explanation {
    let until = until.min(at.mono + AROUND_MS);
    let (from, to) = (at.mono - BEFORE_MS, until.min(at.mono + AFTER_MS));
    let mut facts = facts(evidence, from, to);
    let hung = facts.send_gap_ms.is_some_and(|ms| ms >= HANG_MS);
    let own_fault = hung || evidence.loads.strain(from, to).is_some();

    let (cause, level) = match on_the_way(evidence, at, until) {
        Some(line) => {
            facts.direction = line.direction;
            let alone = |segment| line.segments[..] == [segment];
            if line.hint == Some(Hint::Congestion) && !alone(Segment::Game) {
                facts.usage = evidence.loads.usage(line.since, to);
            }
            let filled = facts.usage.as_ref().is_some_and(|u| u.part == Part::Cause);
            // A PC that has no time to look sees every answer late.
            let only_seen_late = line.kind == FaultKind::Delay && alone(Segment::PcRouter);
            if own_fault && (only_seen_late || line.level == Level::Low) {
                (Cause::Pc, Level::Medium)
            } else if filled {
                (Cause::OwnTraffic, line.level.min(Level::Medium))
            } else {
                let cause = Cause::Line {
                    kind: line.kind,
                    segments: line.segments,
                    hint: line.hint,
                };
                (cause, line.level)
            }
        }
        None if own_fault => (Cause::Pc, Level::Medium),
        // Too short to be sure, but whatever was asked at that time answered.
        None if facts.receive_gap_ms.is_some_and(|ms| ms >= WAIT_MS) => {
            let server = Cause::Line {
                kind: FaultKind::Stall,
                segments: vec![Segment::Game],
                hint: None,
            };
            (server, Level::Low)
        }
        None => {
            let stations = evidence.witnesses.stations.iter();
            let outside = stations.filter(|s| s.role == Role::Internet);
            let first = outside.filter_map(|s| s.window.between(from, to).next());
            match first.map(|e| e.at).min() {
                Some(first) if first <= at.mono - SEEN_MS => (Cause::Nothing, Level::Medium),
                _ => (Cause::Unknown, Level::Low),
            }
        }
    };
    Explanation {
        cause,
        level,
        facts,
    }
}

fn on_the_way(evidence: &Evidence, at: Now, until: i64) -> Option<Line> {
    let from = at.mono - AROUND_MS;
    let found = diagnosis::look_back(evidence.witnesses, from, at.mono, until);
    let found = found.map(|finding| Line::found(finding, evidence, at));
    // A fault that has been going on for a while is known better than half a minute can show it.
    let known = evidence
        .incidents
        .iter()
        .filter(|i| i.kind != FaultKind::Dns && i.start <= at.wall + AFTER_MS)
        .filter(|i| i.end.is_none_or(|end| end >= at.wall - BEFORE_MS))
        .max_by_key(|i| i.level)
        .map(|i| Line::known(i, at));
    match (found, known) {
        (Some(found), Some(known))
            if known.level >= found.level
                && (found.level == Level::Low || found.segments == known.segments) =>
        {
            Some(Line {
                kind: found.kind,
                direction: known.direction.or(found.direction),
                ..known
            })
        }
        // No ping was lost just then, though the line was bad all the time.
        (None, Some(known)) => Some(Line {
            level: known.level.min(Level::Medium),
            ..known
        }),
        (found, _) => found,
    }
}

fn facts(evidence: &Evidence, from: i64, to: i64) -> Facts {
    let gaps = evidence.stream.longest_gaps(from, to);
    let mut facts = Facts {
        load: most(evidence.loads, from, to),
        receive_gap_ms: gaps.map(|(receive, _)| receive),
        send_gap_ms: gaps.map(|(_, send)| send),
        ..Facts::default()
    };
    let ms = |us: u32| f64::from(us) / 1000.0;
    let stations = &evidence.witnesses.stations;
    let pings = |station: &Station| {
        let all = station.window.between(from, to).copied();
        let small = all.filter(|e| !e.large);
        small.collect::<Vec<_>>()
    };
    // What stands in for the game server says nothing about loss.
    for station in far_end(stations, |s| s.shows == Shows::Everything) {
        let mut in_row = 0;
        for ping in pings(station) {
            facts.sent += 1;
            if ping.rtt_us.is_none() {
                facts.lost += 1;
                in_row += 1;
                facts.lost_in_row = facts.lost_in_row.max(in_row);
            } else {
                in_row = 0;
            }
        }
    }
    for station in far_end(stations, |_| true) {
        let pings = pings(station);
        let replies = || pings.iter().filter_map(|e| e.rtt_us);
        let worst = replies().max().map(ms);
        if worst > facts.worst_ms {
            facts.worst_ms = worst;
            facts.usual_ms = station.baseline_us.map(ms);
        }
        let jitter = stats::jitter(replies()).map(ms);
        if jitter > facts.jitter_ms {
            facts.jitter_ms = jitter;
        }
    }
    facts
}

/// The game server if it answers and is good enough, and otherwise the public servers.
fn far_end<'a>(
    stations: &'a [Station<'a>],
    good_enough: fn(&Station) -> bool,
) -> impl Iterator<Item = &'a Station<'a>> {
    let answers = move |s: &Station, role| {
        s.role == role && !s.silent && s.baseline_us.is_some() && good_enough(s)
    };
    let game = stations.iter().any(|s| answers(s, Role::Game));
    let role = if game { Role::Game } else { Role::Internet };
    stations.iter().filter(move |s| answers(s, role))
}

/// The worst of each thing that this PC did in this time.
fn most(loads: &History, from: i64, to: i64) -> Option<Load> {
    let looks = || loads.between(from, to);
    let busiest = looks().max_by(|a, b| a.cpu_pct.total_cmp(&b.cpu_pct))?;
    let heaviest = pc::heaviest(looks());
    Some(Load {
        late_ms: looks().map(|l| l.late_ms).max().unwrap_or(0),
        down_kbps: looks().map(|l| l.down_kbps).fold(0.0, f64::max),
        up_kbps: looks().map(|l| l.up_kbps).fold(0.0, f64::max),
        heaviest: heaviest.and_then(|l| l.heaviest.clone()),
        exact: heaviest.is_some_and(|l| l.exact),
        ..busiest.clone()
    })
}
