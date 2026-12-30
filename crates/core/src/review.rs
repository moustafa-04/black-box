//! What a match was like: every moment of lag with its likely cause, and one conclusion.

use crate::advice::{advise, Advice, Source};
use crate::diagnosis::{FaultKind, Level, Segment};
use crate::incident::Incident;
use crate::model::Role;
use crate::moment::{Cause, Moment, AFTER_MS, BEFORE_MS, HANG_MS};
use crate::stats;
use crate::store::{Result, Store};
use crate::stream::{Direction, FELT_MS};
use crate::text::{self, Tone};
use crate::timeline::on_route;
use serde::Serialize;
use std::collections::BTreeMap;

/// If less than this was played and nothing happened, there is nothing to say.
const WORTH_MS: i64 = 60_000;
/// A match is written down once a minute while it goes on.
const GOES_ON_MS: i64 = 90_000;
/// Where there is a weak spot, it is behind this share of all lags.
const SHARE: f64 = 0.85;
/// How likely it is from the outset that there is none.
const NO_WEAK_SPOT: f64 = 0.3;
/// A place that is less likely than this is not worth naming.
const WORTH_NAMING: f64 = 0.6;
const MEDIUM: f64 = 0.94;
const HIGH: f64 = 0.98;
/// If this PC was busy for a larger share of the time, that is worth a word.
const OFTEN_BUSY: f64 = 0.1;
const BUSY_PCT: f64 = 90.0;
/// A server that falls silent now and then may just be like that.
const OFTEN_SILENT: u32 = 3;

/// What a lag can be blamed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Culprit {
    Line(Segment),
    /// A program on this PC filled the line.
    OwnTraffic,
    /// This PC was too busy, or stood still.
    Pc,
}

/// One moment of lag.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Lag {
    /// The time to look at.
    pub at: i64,
    pub start: i64,
    /// `None` while it is going on.
    pub end: Option<i64>,
    /// Whether the user pressed the key. Otherwise only the measurements tell of it.
    pub felt: bool,
    pub text: String,
    pub level: Option<Level>,
    /// The conclusion is about this one, among others.
    pub counted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Review {
    pub start: i64,
    /// `None` while it is going on.
    pub end: Option<i64>,
    /// Nobody listened to the game's packets, so this is about the whole time that it ran.
    pub whole_session: bool,
    pub conclusion: String,
    pub details: Vec<String>,
    /// What to do before the next match, once this one is over and if most of the lags have the same reason.
    pub advice: Option<Advice>,
    pub tone: Tone,
    /// How sure the conclusion is, where that is a question.
    pub level: Option<Level>,
    /// Oldest first.
    pub lags: Vec<Lag>,
}

/// So many lags come from each of these. `None` is for those without a visible cause.
pub type Origins = Vec<(Option<Culprit>, u32)>;

/// What all the lags have in common.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Nothing was felt, and nothing measured.
    Quiet,
    /// It was felt, but all measurements were fine, or there were hardly any.
    Unexplained {
        measured: bool,
    },
    /// The only one, and where it may come from.
    Single(Vec<Culprit>, Level),
    /// Most of those that have a visible cause come from one place.
    Mostly {
        culprit: Culprit,
        count: u32,
        level: Level,
        /// Some of these would be doubtful on their own.
        weak: bool,
        others: Origins,
    },
    Various(Origins),
    /// There is trouble, but hardly a clue where.
    Unclear,
}

/// A match, or a whole time that the game ran.
#[derive(Debug, Clone, Copy)]
struct Stretch {
    start: i64,
    /// `None` while it is going on.
    end: Option<i64>,
    until: i64,
    whole_session: bool,
}

/// The latest matches, newest first.
pub fn reviews(store: &Store, now: i64, limit: u32) -> Result<Vec<Review>> {
    let limit = limit as usize;
    let stretches = stretches(store, now, limit)?;
    let times: Vec<(i64, i64)> = stretches.iter().map(|s| (s.start, s.until)).collect();
    let faults = store.incidents_in_each(&times)?;
    let mut reviews = Vec::new();
    for (stretch, faults) in stretches.into_iter().zip(faults) {
        if reviews.len() == limit {
            break;
        }
        reviews.extend(review(store, stretch, faults)?);
    }
    Ok(reviews)
}

/// Enough of them for so many reviews, newest first.
fn stretches(store: &Store, now: i64, limit: usize) -> Result<Vec<Stretch>> {
    let stretch = |start, end: Option<i64>, whole_session| Stretch {
        start,
        end,
        until: end.unwrap_or(now),
        whole_session,
    };
    let mut stretches = Vec::new();
    for (began, closed) in store.games(limit as u32)? {
        let mut matches = store.matches_between(began, closed.unwrap_or(now))?;
        matches.sort_by_key(|m| std::cmp::Reverse(m.start));
        for (i, played) in matches.iter().enumerate() {
            let goes_on = i == 0 && closed.is_none() && now - played.end < GOES_ON_MS;
            let end = (!goes_on).then_some(played.end);
            stretches.push(stretch(played.start, end, false));
        }
        if matches.is_empty() {
            stretches.push(stretch(began, closed, true));
        }
        // There may be nothing to say about the short ones.
        let sure = stretches.iter().filter(|s| s.until - s.start >= WORTH_MS);
        if sure.count() >= limit {
            break;
        }
    }
    Ok(stretches)
}

/// `None` if there is nothing to say.
fn review(store: &Store, stretch: Stretch, faults: Vec<Incident>) -> Result<Option<Review>> {
    let Stretch {
        start,
        end,
        until,
        whole_session,
    } = stretch;
    let targets = store.targets()?;
    let middle = targets.iter().any(|t| t.role == Role::Middle);
    let moments = store.moments_between(start, until + 1)?;
    let mut events = events(faults, moments, middle);
    if events.is_empty() && until - start < WORTH_MS {
        return Ok(None);
    }
    events.sort_by_key(|e| e.lag.start);

    let name = |role| {
        let device = targets.iter().find(|t| t.role == role);
        let mut name = device.map_or(text::role(role), |t| &t.name).to_owned();
        text::rename(&mut name);
        name
    };
    let (outcome, counted) = conclude(&events, middle);
    let mut details = text::more_on_lags(&outcome, one_way(&events, &counted), name);
    details.extend(remarks(store, start, until, &events)?);
    if whole_session {
        details.push(text::whole_session().to_owned());
    }
    // While it goes on, what is wrong right now matters more.
    let over = end.is_some();
    let source = over.then(|| remedy(&events, &outcome, &counted)).flatten();
    let advice = source.map(|source| advise(&source));
    let total = events.len() as u32;
    let (tone, level) = outcome.sureness();
    let lags = events.into_iter().zip(counted);
    Ok(Some(Review {
        start,
        end,
        whole_session,
        conclusion: text::conclusion(total, &outcome, name),
        details,
        advice,
        tone,
        level,
        lags: lags.map(|(e, counted)| Lag { counted, ..e.lag }).collect(),
    }))
}

/// What to get rid of: the most common trouble among the lags that the conclusion is about.
fn remedy(events: &[Event], outcome: &Outcome, counted: &[bool]) -> Option<Source> {
    let counted = events.iter().zip(counted).filter(|(_, counted)| **counted);
    let sources: Vec<&Source> = counted.filter_map(|(e, _)| e.source.as_ref()).collect();
    let single = |source: &Source| match (source, outcome) {
        // The other lags have shown where it is, even if this one alone did not.
        (
            Source::Line {
                kind, hint, others, ..
            },
            Outcome::Mostly {
                culprit: Culprit::Line(place),
                level,
                ..
            },
        ) => Source::Line {
            kind: *kind,
            segments: vec![*place],
            hint: *hint,
            level: *level,
            others: *others,
        },
        _ => source.clone(),
    };
    let sources: Vec<Source> = match outcome {
        Outcome::Single(..) => sources.into_iter().cloned().collect(),
        Outcome::Mostly { culprit, .. } => {
            let fits = |s: &&Source| match culprit {
                Culprit::Line(_) => matches!(s, Source::Line { .. }),
                Culprit::OwnTraffic => matches!(s, Source::OwnTraffic(_)),
                Culprit::Pc => matches!(s, Source::Pc(_)),
            };
            sources.into_iter().filter(fits).map(single).collect()
        }
        _ => return None,
    };
    let times = |source: &Source| {
        sources
            .iter()
            .filter(|s| advise(s) == advise(source))
            .count()
    };
    sources.iter().rev().max_by_key(|s| times(s)).cloned()
}

// ---- one by one -------------------------------------------------------------------------------

/// What is thought about one lag, before the others are considered.
#[derive(Debug, Clone, PartialEq)]
struct Opinion {
    /// It is one of these, in the order of the path. Empty if nothing speaks for anything.
    culprits: Vec<Culprit>,
    level: Level,
    /// Only the server's packets stopped. The pings may have been too few to be hit.
    server_alone: bool,
    direction: Option<Direction>,
}

#[derive(Debug, Clone)]
struct Event {
    lag: Lag,
    opinion: Opinion,
    source: Option<Source>,
    /// Whether anything was measured at that time.
    measured: bool,
}

impl Opinion {
    fn on_line(segments: &[Segment], middle: bool, level: Level) -> Opinion {
        let places = on_route(segments, middle).into_iter();
        Opinion {
            culprits: places.map(Culprit::Line).collect(),
            level,
            server_alone: false,
            direction: None,
        }
    }

    fn of_incident(incident: &Incident, middle: bool) -> Opinion {
        let mut opinion = match incident.is_homemade() {
            true => Opinion {
                culprits: vec![Culprit::OwnTraffic],
                ..Opinion::on_line(&[], middle, incident.level.min(Level::Medium))
            },
            false => Opinion::on_line(&incident.segments, middle, incident.level),
        };
        opinion.direction = incident.direction;
        opinion
    }

    fn of_moment(moment: &Moment, middle: bool) -> Opinion {
        let Some(verdict) = &moment.verdict else {
            return Opinion::on_line(&[], middle, Level::Low);
        };
        let mut opinion = match &verdict.cause {
            Cause::Line { segments, .. } => Opinion::on_line(segments, middle, verdict.level),
            _ => Opinion::on_line(&[], middle, verdict.level),
        };
        match &verdict.cause {
            Cause::Line { kind, .. } => opinion.server_alone = *kind == FaultKind::Stall,
            Cause::OwnTraffic => opinion.culprits = vec![Culprit::OwnTraffic],
            Cause::Pc => opinion.culprits = vec![Culprit::Pc],
            Cause::Nothing | Cause::Unknown => {}
        }
        opinion.direction = verdict.facts.direction;
        opinion
    }

    /// How likely each of these is, going by this lag alone. Measured with a pretend network: what
    /// is called unsure is right more often than it sounds, and a short cut far away looks like one
    /// that is even further away more often than like one that is closer.
    fn shares(&self, all: &[Culprit]) -> Vec<f64> {
        let place = |c: &Culprit| all.iter().position(|a| a == c);
        let named: Vec<usize> = self.culprits.iter().filter_map(place).collect();
        let (Some(first), Some(last)) = (named.first().copied(), named.last().copied()) else {
            return vec![1.0 / all.len() as f64; all.len()];
        };
        let on_line = |i: usize| matches!(all[i], Culprit::Line(_));
        let share = |i: usize| match self.level {
            _ if i == last => 1.0,
            Level::High => 0.003,
            Level::Medium => 0.01,
            Level::Low if !on_line(i) || !on_line(last) => 0.02,
            Level::Low if self.server_alone => match last.abs_diff(i) {
                1 => 0.45,
                2 => 0.2,
                _ => 0.05,
            },
            Level::Low if named.contains(&i) => 0.35,
            Level::Low if i == last + 1 => match first == last {
                true => 0.05,
                false => 0.35,
            },
            Level::Low if i + 1 == first => 0.1,
            Level::Low => 0.03,
        };
        let shares: Vec<f64> = (0..all.len()).map(share).collect();
        let sum: f64 = shares.iter().sum();
        shares.iter().map(|s| s / sum).collect()
    }
}

/// Every press of the key is a lag, and so is every fault without one.
fn events(faults: Vec<Incident>, moments: Vec<Moment>, middle: bool) -> Vec<Event> {
    // Neither lookups of names nor long packets matter to a game.
    let matters = |i: &Incident| !matches!(i.kind, FaultKind::Dns | FaultKind::LargeLoss);
    let faults: Vec<Incident> = faults.into_iter().filter(matters).collect();
    let mut felt = vec![false; faults.len()];
    let mut events = Vec::new();
    for moment in &moments {
        let reaches = |i: &Incident| {
            let end = i.end.unwrap_or(i64::MAX);
            i.start - AFTER_MS <= moment.at && moment.at - BEFORE_MS <= end
        };
        // The one that has just been.
        let fault = (0..faults.len()).rev().find(|i| reaches(&faults[*i]));
        if let Some(i) = fault {
            felt[i] = true;
        }
        events.push(felt_lag(moment, fault.map(|i| &faults[i]), middle));
    }
    let unfelt = faults.iter().zip(felt).filter(|(_, felt)| !felt);
    events.extend(unfelt.map(|(fault, _)| {
        let (text, level) = text::incident(fault);
        Event {
            lag: Lag {
                at: fault.focus(),
                start: fault.start,
                end: fault.end,
                felt: false,
                text,
                level: Some(level),
                counted: false,
            },
            opinion: Opinion::of_incident(fault, middle),
            source: Some(Source::of_incident(fault)),
            measured: true,
        }
    }));
    events
}

fn felt_lag(moment: &Moment, fault: Option<&Incident>, middle: bool) -> Event {
    let own = Opinion::of_moment(moment, middle);
    // Of two opinions on the same thing, the one that is more certain counts.
    let fault = fault
        .map(|fault| (fault, Opinion::of_incident(fault, middle)))
        .filter(|(_, known)| own.culprits.is_empty() || known.level >= own.level);
    let verdict = moment.verdict.as_ref();
    let unknown = verdict.is_none_or(|v| v.cause == Cause::Unknown);
    let (text, level) = match &fault {
        Some((fault, _)) => {
            let (text, level) = text::incident(fault);
            (text, Some(level))
        }
        None => (
            text::felt(verdict),
            verdict.and_then(text::sureness_of_moment),
        ),
    };
    let measured = fault.is_some() || !unknown;
    let source = match &fault {
        Some((fault, _)) => Some(Source::of_incident(fault)),
        None => Source::of_moment(moment),
    };
    Event {
        lag: Lag {
            at: moment.at,
            start: moment.at,
            end: Some(moment.at),
            felt: true,
            text,
            level,
            counted: false,
        },
        opinion: fault.map_or(own, |(_, known)| known),
        source,
        measured,
    }
}

// ---- all together -----------------------------------------------------------------------------

impl Outcome {
    fn sureness(&self) -> (Tone, Option<Level>) {
        match self {
            Outcome::Quiet => (Tone::Good, None),
            Outcome::Unexplained { .. } => (Tone::Doubt, None),
            Outcome::Unclear => (Tone::Doubt, Some(Level::Low)),
            Outcome::Various(_) => (Tone::Bad, None),
            Outcome::Single(_, level) | Outcome::Mostly { level, .. } => match level {
                Level::Low => (Tone::Doubt, Some(Level::Low)),
                sure => (Tone::Bad, Some(*sure)),
            },
        }
    }
}

/// The conclusion, and which of the lags it is about.
fn conclude(events: &[Event], middle: bool) -> (Outcome, Vec<bool>) {
    let none = vec![false; events.len()];
    let blamed: Vec<usize> = (0..events.len())
        .filter(|i| !events[*i].opinion.culprits.is_empty())
        .collect();
    let opinion = |i: usize| &events[i].opinion;
    match (&events, &blamed[..]) {
        ([], _) => return (Outcome::Quiet, none),
        (all, []) => {
            let measured = all.iter().any(|e| e.measured);
            return (Outcome::Unexplained { measured }, none);
        }
        ([only], _) => {
            let opinion = &only.opinion;
            let outcome = Outcome::Single(opinion.culprits.clone(), opinion.level);
            return (outcome, vec![true]);
        }
        _ => {}
    }

    let all = candidates(middle);
    let shares: Vec<Vec<f64>> = blamed.iter().map(|i| opinion(*i).shares(&all)).collect();
    let mut places: BTreeMap<Culprit, Vec<(usize, f64)>> = BTreeMap::new();
    for (lag, (place, p)) in blamed.iter().zip(together(&shares)) {
        places.entry(all[place]).or_default().push((*lag, p));
    }
    let mean = |lags: &[(usize, f64)]| lags.iter().map(|l| l.1).sum::<f64>() / lags.len() as f64;
    let mut places: Vec<(Culprit, Vec<(usize, f64)>)> = places.into_iter().collect();
    places.sort_by(|a, b| {
        let more = b.1.len().cmp(&a.1.len());
        more.then(mean(&b.1).total_cmp(&mean(&a.1)))
    });
    let mut origins: Origins = places
        .iter()
        .map(|(culprit, lags)| (Some(*culprit), lags.len() as u32))
        .collect();
    let without = (events.len() - blamed.len()) as u32;
    origins.extend((without > 0).then_some((None, without)));

    let (culprit, lags) = &places[0];
    if lags.len() * 2 < blamed.len() || (lags.len() == 1 && blamed.len() > 1) {
        return (Outcome::Various(origins), none);
    }
    let level = match mean(lags) {
        ..WORTH_NAMING => return (Outcome::Unclear, none),
        HIGH.. => Level::High,
        MEDIUM.. => Level::Medium,
        _ => Level::Low,
    };
    let mut counted = none;
    for (lag, _) in lags {
        counted[*lag] = true;
    }
    let outcome = Outcome::Mostly {
        culprit: *culprit,
        count: lags.len() as u32,
        level: match culprit {
            Culprit::Line(_) => level,
            // It was busy each time, but that does not prove that it was the reason.
            Culprit::OwnTraffic | Culprit::Pc => level.min(Level::Medium),
        },
        weak: lags.iter().any(|(i, _)| opinion(*i).level == Level::Low),
        others: origins.split_off(1),
    };
    (outcome, counted)
}

/// In the order of the path.
fn candidates(middle: bool) -> Vec<Culprit> {
    use Segment::{Game, MiddleProvider, PcRouter, Provider, RouterMiddle, RouterProvider};
    let cable: &[Segment] = match middle {
        true => &[RouterMiddle, MiddleProvider],
        false => &[RouterProvider],
    };
    let line = [PcRouter].into_iter().chain(cable.iter().copied());
    let line = line.chain([Provider, Game]).map(Culprit::Line);
    line.chain([Culprit::OwnTraffic, Culprit::Pc]).collect()
}

/// The most likely origin of each lag, and how likely it is. A line usually has one weak spot, so
/// what one of them leaves open can be decided by the others.
fn together(lags: &[Vec<f64>]) -> Vec<(usize, f64)> {
    let places = lags.first().map_or(0, Vec::len);
    let even = 1.0 / places as f64;
    // Where a lag comes from if the weak spot is there, or if there is none.
    let origin = |spot: Option<usize>, place: usize| match spot {
        Some(spot) if spot == place => SHARE,
        Some(_) => (1.0 - SHARE) / (places - 1) as f64,
        None => even,
    };
    let chance = |spot: Option<usize>, lag: &[f64]| {
        let each = lag.iter().enumerate();
        each.map(|(place, share)| origin(spot, place) * share)
            .sum::<f64>()
    };
    let spots: Vec<Option<usize>> = (0..places).map(Some).chain([None]).collect();
    let scores: Vec<f64> = spots
        .iter()
        .map(|spot| {
            let before = match spot {
                Some(_) => (1.0 - NO_WEAK_SPOT) * even,
                None => NO_WEAK_SPOT,
            };
            before.ln() + lags.iter().map(|lag| chance(*spot, lag).ln()).sum::<f64>()
        })
        .collect();
    let sum = scores
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, stats::ln_add);
    let likely = |lag: &Vec<f64>, place: usize| {
        let by_spot = spots.iter().zip(&scores);
        by_spot
            .map(|(spot, score)| {
                (score - sum).exp() * origin(*spot, place) * lag[place] / chance(*spot, lag)
            })
            .sum::<f64>()
    };
    lags.iter()
        .map(|lag| {
            let each = (0..places).map(|place| (place, likely(lag, place)));
            each.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0))
        })
        .collect()
}

/// The way that got lost, if most of the counted lags show it, and none of them the other.
fn one_way(events: &[Event], counted: &[bool]) -> Option<Direction> {
    let counted = events.iter().zip(counted).filter(|(_, counted)| **counted);
    let ways: Vec<Option<Direction>> = counted.map(|(e, _)| e.opinion.direction).collect();
    let known: Vec<Direction> = ways.iter().copied().flatten().collect();
    let first = *known.first()?;
    let agree = known.iter().all(|way| *way == first);
    (agree && known.len() * 2 > ways.len()).then_some(first)
}

// ---- what else there is to say ----------------------------------------------------------------

fn remarks(store: &Store, start: i64, until: i64, events: &[Event]) -> Result<Vec<String>> {
    let mut remarks = Vec::new();
    let near = |at: i64| {
        let covers = |e: &Event| {
            let end = e.lag.end.unwrap_or(i64::MAX);
            e.lag.start - BEFORE_MS <= at && at <= end.saturating_add(AFTER_MS)
        };
        events.iter().any(covers)
    };
    let silent = store.silences(start, until, FELT_MS, HANG_MS)?;
    let silent = silent.into_iter().filter(|at| !near(*at)).count() as u32;
    if silent >= OFTEN_SILENT {
        remarks.push(text::silent_server(silent));
    }

    let share = store.share_busy(start, until, BUSY_PCT)?;
    if share >= OFTEN_BUSY {
        remarks.push(text::busy_pc(share));
    }

    let gaps = store.gaps_between(start, until)?;
    let missing: i64 = gaps
        .iter()
        .map(|g| g.end.min(until) - g.start.max(start))
        .sum();
    if missing >= WORTH_MS {
        remarks.push(text::missing(missing));
    }
    Ok(remarks)
}
