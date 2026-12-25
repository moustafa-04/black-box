//! A plain-text description of the current state, for sending to whoever helps with a problem.
//! It is only ever produced when the user asks for it.

use crate::model::Role;
use crate::runner::{Monitor, Status};
use crate::store::{Store, DAY_MS};
use crate::stream::Second;
use std::fmt::Write;
use std::path::Path;

const LOG_LINES: usize = 80;
const EVENTS: u32 = 60;

pub fn write(monitor: &Monitor, folder: &Path, about: &str) -> String {
    let mut text = format!("{about}\n");
    match monitor.status() {
        Some(status) => describe(&mut text, &status),
        None => text.push_str("the monitor does not answer\n"),
    }
    let stored = monitor.query(|store| {
        let mut text = String::new();
        let result = history(&mut text, store);
        (text, result.err().map(|e| e.to_string()))
    });
    match stored {
        Some((history, error)) => {
            text += &history;
            if let Some(error) = error {
                let _ = writeln!(text, "storage error: {error}");
            }
        }
        None => text.push_str("the storage does not answer\n"),
    }
    if let Ok(size) = folder.join("blackbox.db").metadata() {
        let _ = writeln!(text, "database: {:.1} MB", size.len() as f64 / 1e6);
    }
    let log = std::fs::read_to_string(folder.join("blackbox.log")).unwrap_or_default();
    let lines: Vec<&str> = log.lines().collect();
    text.push_str("\nlog:\n");
    for line in &lines[lines.len().saturating_sub(LOG_LINES)..] {
        let _ = writeln!(text, "{line}");
    }
    text
}

fn describe(text: &mut String, status: &Status) {
    let s = &status.snapshot;
    let _ = writeln!(text, "now: {} | {:?} | {:?}", s.at, s.mode, s.state);
    let _ = writeln!(text, "said: {}", status.headline.title);
    let _ = writeln!(text, "finding: {:?}", s.finding);
    let _ = writeln!(text, "notes: {:?}", s.notes);
    let _ = writeln!(
        text,
        "link: {:?}, gateway changed: {}",
        s.link, s.gateway_changed
    );
    let _ = writeln!(text, "dns: {:?}", s.dns);
    let _ = writeln!(text, "game: {:?}", status.game);
    let _ = writeln!(
        text,
        "service: {:?}, server: {:?}",
        status.listening, s.server
    );
    let _ = writeln!(text, "load: {:?}", s.load);
    if let Some(error) = &status.storage_error {
        let _ = writeln!(text, "storage error: {error}");
    }
    let _ = writeln!(text, "route confirmed: {}", status.route_confirmed);
    if let Some(route) = &status.route {
        for hop in &route.hops {
            let _ = writeln!(text, "  hop {hop:?}");
        }
    }
    text.push_str("\ntargets, last minute:\n");
    for station in &s.stations {
        let t = &station.target;
        let _ = writeln!(
            text,
            "  #{} {} {} via {:?} | usual {:?} silent {} | {:?}",
            t.id,
            t.role.as_str(),
            t.address,
            t.via_ttl,
            station.baseline_us,
            station.silent,
            station.figures
        );
    }
}

fn history(text: &mut String, store: &mut Store) -> crate::store::Result<()> {
    let now = store.last_seen()?.unwrap_or(0) + 1;
    text.push_str("\nlast 24 hours:\n");
    let minutes = store.minutes(now - DAY_MS, now)?;
    for target in store.targets()? {
        let own = || minutes.iter().filter(|m| m.target == target.id);
        let (sent, lost) = own().fold((0, 0), |(s, l), m| (s + m.sent, l + m.lost));
        let _ = writeln!(
            text,
            "  #{} {}: {} minutes, {lost} of {sent} lost, slowest {:?} us, worst jitter {:?} us",
            target.id,
            target.role.as_str(),
            own().count(),
            own().filter_map(|m| m.max_us).max(),
            own().filter_map(|m| m.jitter_us).max(),
        );
        debug_assert_ne!(target.role, Role::Dns);
    }
    text.push_str("\nincidents:\n");
    for i in store.incidents(EVENTS)? {
        let _ = writeln!(
            text,
            "  {}..{:?} {:?} {:?} {:?} p={:.3} loss={:.1}% +{:.0}ms {:?} {:?} {:?} stall={:?}",
            i.start,
            i.end,
            i.kind,
            i.segments,
            i.level,
            i.confidence,
            i.loss_pct,
            i.added_ms,
            i.hint,
            i.usage,
            i.direction,
            i.stall_ms
        );
    }
    text.push_str("\nmoments of lag:\n");
    for moment in store.moments(EVENTS)? {
        let _ = writeln!(text, "  {} {:?}", moment.at, moment.verdict);
    }
    text.push_str("\ngames:\n");
    for (start, end) in store.games(EVENTS)? {
        let _ = writeln!(text, "  {start}..{end:?}");
    }
    text.push_str("\nmatches:\n");
    for m in store.matches(EVENTS)? {
        let seconds = store.traffic(m.start, m.end)?;
        let count = seconds.len().max(1) as f64;
        let mean = |of: fn(&Second) -> u32| {
            let sum: u32 = seconds.iter().map(of).sum();
            f64::from(sum) / count
        };
        let gap = |of: fn(&Second) -> u32| {
            let worst = seconds.iter().map(of).max().unwrap_or(0);
            let long = seconds.iter().filter(|s| of(s) >= 100).count();
            format!("{worst} ms, {long} s with 100 or more")
        };
        let _ = writeln!(
            text,
            "  {}..{} {} | {count} s: in {:.0}/s, out {:.0}/s | longest wait in {}; out {}",
            m.start,
            m.end,
            m.server,
            mean(|s| s.received),
            mean(|s| s.sent),
            gap(|s| s.receive_gap_ms),
            gap(|s| s.send_gap_ms),
        );
    }
    text.push_str("\ngaps:\n");
    for gap in store.gaps(EVENTS)? {
        let _ = writeln!(text, "  {}..{} {}", gap.start, gap.end, gap.reason.as_str());
    }
    Ok(())
}
