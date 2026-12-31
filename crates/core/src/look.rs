//! Everything that is known about one moment: what was wrong, what every device answered around it,
//! and what this PC did.

use crate::advice::{advise, Advice, Source};
use crate::baseline::{self, Minute, Usual};
use crate::diagnosis::{FaultKind, Level};
use crate::incident::Incident;
use crate::model::{Role, Sample, Target, TargetId};
use crate::moment::{Moment, AROUND_MS};
use crate::pc;
use crate::stats;
use crate::store::{MinuteSummary, Result, Store, DAY_MS};
use crate::text::{self, Tone};
use crate::timeline::{to_ms, Period};
use serde::Serialize;
use std::collections::HashMap;

const MINUTE_MS: i64 = 60_000;
/// Fewer lost packets than this are nothing that a healthy line does not know.
const FEW: u32 = 3;
/// Every device is asked more often than this.
const NEAR_MS: i64 = 5_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Look {
    pub at: i64,
    pub title: String,
    pub tone: Tone,
    /// How sure the title is, where that is a question.
    pub level: Option<Level>,
    pub details: Vec<String>,
    /// What can be done about it, or against the next time.
    pub advice: Option<Advice>,
    /// The fault that it is about, or the time without data.
    pub period: Option<Period>,
    /// The time that the rest is about.
    pub from: i64,
    pub to: i64,
    /// In the order of the path.
    pub devices: Vec<Device>,
    /// How long the game waited for a packet from its server in each second, if anybody listened.
    pub waits: Vec<Wait>,
    /// What this PC did.
    pub pc: Option<String>,
    /// Where the nearest faults and felt moments are on both sides.
    pub previous: Option<i64>,
    pub next: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Device {
    pub name: String,
    pub role: Role,
    pub sent: u32,
    pub lost: u32,
    pub median_ms: Option<f64>,
    pub worst_ms: Option<f64>,
    /// Empty when only the summary of the minute is left.
    pub pings: Vec<Ping>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Ping {
    pub at: i64,
    /// `None` if it got lost.
    pub ms: Option<f64>,
    /// Clearly slower than this device usually is.
    pub late: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Wait {
    pub at: i64,
    pub ms: u32,
}

/// What is said about the moment, without the numbers.
#[derive(Debug)]
struct Said {
    title: String,
    tone: Tone,
    level: Option<Level>,
    details: Vec<String>,
    period: Option<Period>,
}

pub fn look(store: &Store, at: i64, now: i64) -> Result<Look> {
    let at = at.min(now);
    let (from, to) = (at - AROUND_MS, at + AROUND_MS);
    let devices = devices(store, at)?;
    let loads = store.loads(from, to)?;
    let moment = store.moments_between(at, at + 1)?.pop();
    let faults = store.incidents_between(from, to)?;
    let fault = most_telling(&faults, at);
    let said = match (&moment, fault) {
        (Some(moment), fault) => at_moment(moment, fault),
        (None, Some(fault)) => at_fault(fault),
        (None, None) => at_rest(store, at, &devices, &faults)?,
    };
    let source = match (&moment, fault) {
        (Some(moment), fault) => Source::of_moment(moment).or(fault.map(Source::of_incident)),
        (None, fault) => fault.map(Source::of_incident),
    };
    // Whoever looks at a fault wants to go on to another one.
    let own = fault.filter(|_| moment.is_none()).map(|f| f.focus());
    let (previous, next) = store.neighbours(at, own, Incident::FITS_MS)?;
    let waits = store.traffic(from, to)?.into_iter().map(|second| Wait {
        at: second.at,
        ms: second.receive_gap_ms,
    });
    Ok(Look {
        at,
        title: said.title,
        tone: said.tone,
        level: said.level,
        details: said.details,
        advice: source.map(|source| advise(&source)),
        period: said.period,
        from,
        to,
        waits: waits.collect(),
        pc: pc::most(loads.iter().map(|(_, load)| load)).map(|load| text::pc_then(&load)),
        previous,
        next,
        devices,
    })
}

// ---- in words ---------------------------------------------------------------------------------

/// The fault that says most about this moment.
fn most_telling(faults: &[Incident], at: i64) -> Option<&Incident> {
    // While the line is down, no name can be looked up either. And a short outage on a weak evening
    // says more about its moment than the evening does.
    let length = |i: &Incident| i.end.map_or(i64::MAX, |end| end - i.start);
    let only_names = |i: &Incident| i.kind == FaultKind::Dns;
    let there = faults.iter().filter(|i| covers(i, at));
    // Whoever asks for exactly this place comes from its entry in the list.
    there.min_by_key(|i| (i.focus() != at, only_names(i), length(i)))
}

fn covers(fault: &Incident, at: i64) -> bool {
    fault.start <= at && fault.end.is_none_or(|end| at <= end)
}

fn tone(level: Option<Level>) -> Tone {
    match level {
        Some(Level::Medium | Level::High) => Tone::Bad,
        Some(Level::Low) | None => Tone::Doubt,
    }
}

fn period(incident: &Incident) -> Period {
    Period {
        start: incident.start,
        end: incident.end,
    }
}

fn at_moment(moment: &Moment, fault: Option<&Incident>) -> Said {
    let verdict = moment.verdict.as_ref();
    let level = verdict.and_then(text::sureness_of_moment);
    Said {
        title: text::moment(moment),
        tone: tone(level),
        level,
        details: verdict.map(text::facts).unwrap_or_default(),
        period: fault.map(period),
    }
}

fn at_fault(fault: &Incident) -> Said {
    let (title, level) = text::incident(fault);
    Said {
        title,
        tone: tone(Some(level)),
        level: Some(level),
        details: text::aftermath(fault),
        period: Some(period(fault)),
    }
}

/// Neither a fault nor a felt moment.
fn at_rest(store: &Store, at: i64, devices: &[Device], faults: &[Incident]) -> Result<Said> {
    let absent = |title: &str, tone, period| Said {
        title: title.to_owned(),
        tone,
        level: None,
        details: vec![text::not_counted().to_owned()],
        period,
    };
    if store.first_seen()?.is_none_or(|first| at < first) {
        return Ok(absent(text::not_yet(), Tone::Waiting, None));
    }
    // It begins with the last thing that was measured before it.
    if let Some(gap) = store.gaps_between(at, at + 1)?.pop() {
        let period = Period {
            start: gap.start,
            end: Some(gap.end),
        };
        let title = text::gap(gap.reason);
        return Ok(absent(title, Tone::Waiting, Some(period)));
    }
    // What was lost in a fault nearby has nothing to do with this moment.
    let apart = |p: &&Ping| !faults.iter().any(|f| covers(f, p.at));
    let quiet = |device: &Device| match device.pings.is_empty() {
        true => (device.sent, device.lost),
        false => {
            let pings = device.pings.iter().filter(apart);
            let lost = pings.clone().filter(|p| p.ms.is_none());
            (pings.count() as u32, lost.count() as u32)
        }
    };
    let outside = devices.iter().filter(|d| d.role == Role::Internet);
    let outside = outside.map(|device| {
        let (sent, lost) = quiet(device);
        let name = &device.name[..];
        text::Lost { name, sent, lost }
    });
    let mut outside: Vec<text::Lost> = outside.filter(|o| o.sent > 0).collect();
    outside.sort_by(|a, b| a.share().total_cmp(&b.share()));
    let (Some(best), Some(worst)) = (outside.first(), outside.last()) else {
        return Ok(absent(text::no_data(), Tone::Waiting, None));
    };
    if best.lost == best.sent {
        return Ok(absent(text::blocked_then(), Tone::Doubt, None));
    }
    // The line of the timeline is about the nearest one too.
    let medians = devices.iter().filter(|d| d.role == Role::Internet);
    let nearest = medians.filter_map(|d| d.median_ms).min_by(f64::total_cmp);
    let (title, tone) = match best.lost {
        0..FEW => (text::was_fine(), Tone::Good),
        _ => (text::no_clear_fault(), Tone::Doubt),
    };
    let detail = match (best.lost, worst.lost) {
        (_, 0) => text::none_lost(nearest),
        (0..FEW, FEW..) => text::one_server_lost(nearest, worst),
        (0..FEW, _) => text::a_few_lost(nearest, worst),
        _ => text::a_few_lost(nearest, best),
    };
    Ok(Said {
        title: title.to_owned(),
        tone,
        level: None,
        details: vec![detail],
        period: None,
    })
}

// ---- in numbers -------------------------------------------------------------------------------

fn devices(store: &Store, at: i64) -> Result<Vec<Device>> {
    let (from, to) = (at - AROUND_MS, at + AROUND_MS);
    let mut samples = store.samples(from, to)?;
    // Of older times, only what surrounds a felt moment is still there. The end of that tells
    // nothing about the time after it.
    let near = |s: &Sample| (s.ts - at).abs() <= NEAR_MS;
    if from < store.raw_since()? && !samples.iter().any(near) {
        samples.clear();
    }
    let day = store.minutes(from - DAY_MS, to + MINUTE_MS)?;
    let targets = store.known_targets()?;
    let mut usual: HashMap<TargetId, Vec<Minute>> = HashMap::new();
    for minute in &day {
        let minutes = usual.entry(minute.target).or_default();
        minutes.extend(minute.p50_us.map(|median| {
            let high = minute.p95_us.unwrap_or(median);
            Minute::new(median, high, minute.jitter_us.unwrap_or(0))
        }));
    }
    let usual: HashMap<TargetId, Usual> = usual
        .into_iter()
        .filter_map(|(id, all)| Some((id, baseline::from_minutes(all.into_iter())?)))
        .collect();
    let outside = targets.iter().filter(|t| t.role == Role::Internet);
    let outside = outside.filter_map(|t| usual.get(&t.id).copied());
    // Every network has its own router. The one that was there then counts.
    let there = |t: &&Target| samples.iter().any(|s| s.target == t.id);
    let routers = || targets.iter().filter(|t| t.role == Role::Router);
    let router = routers().find(there).or_else(|| routers().next());
    let router = router.and_then(|t| usual.get(&t.id).copied());
    let margin = baseline::late_margin_us(outside, router);

    let minute = at.div_euclid(MINUTE_MS);
    let mut devices = Vec::new();
    for target in &targets {
        let own: Vec<&Sample> = samples.iter().filter(|s| s.target == target.id).collect();
        let slow = usual.get(&target.id).map(|usual| usual.us + margin);
        let summary = day
            .iter()
            .find(|m| m.minute == minute && m.target == target.id);
        if !own.is_empty() {
            devices.push(in_detail(target, &own, slow));
        } else if let Some(summary) = summary.filter(|_| samples.is_empty()) {
            devices.push(in_short(target, summary));
        }
    }
    devices.sort_by_key(|d| d.role);
    Ok(devices)
}

fn in_detail(target: &Target, samples: &[&Sample], slow: Option<u32>) -> Device {
    let small = || samples.iter().filter(|s| !s.large);
    let over = |s: &Sample| {
        let rtt_us = s.outcome.rtt_us();
        rtt_us.zip(slow).is_some_and(|(rtt, slow)| rtt > slow)
    };
    // Long packets take longer on slow lines anyway, so one of them alone tells nothing.
    let late = |index: usize| {
        let around = &samples[index.saturating_sub(1)..samples.len().min(index + 2)];
        let others = around.iter().any(|s| !s.large && over(s));
        over(samples[index]) && (!samples[index].large || others)
    };
    let mut replies: Vec<u32> = small().filter_map(|s| s.outcome.rtt_us()).collect();
    let lost = samples.iter().filter(|s| s.outcome.rtt_us().is_none());
    Device {
        name: target.name.clone(),
        role: target.role,
        sent: samples.len() as u32,
        lost: lost.count() as u32,
        worst_ms: replies.iter().max().copied().map(to_ms),
        median_ms: stats::median(&mut replies).map(to_ms),
        pings: samples
            .iter()
            .enumerate()
            .map(|(index, sample)| Ping {
                at: sample.ts,
                ms: sample.outcome.rtt_us().map(to_ms),
                late: late(index),
            })
            .collect(),
    }
}

fn in_short(target: &Target, minute: &MinuteSummary) -> Device {
    Device {
        name: target.name.clone(),
        role: target.role,
        sent: minute.sent,
        lost: minute.lost,
        median_ms: minute.p50_us.map(to_ms),
        worst_ms: minute.max_us.map(to_ms),
        pings: Vec::new(),
    }
}
