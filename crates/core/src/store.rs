//! SQLite storage: raw samples for a week, per-minute summaries, incidents and gaps for a year.
//!
//! Records are collected in memory and written together every few seconds, so the disk can rest.

use crate::engine::{Effect, Record};
use crate::incident::{Change, Incident};
use crate::model::*;
use crate::stats;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub type Result<T> = std::result::Result<T, rusqlite::Error>;

pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;
pub const KEEP_RAW_MS: i64 = 7 * DAY_MS;
pub const KEEP_SUMMARY_MS: i64 = 365 * DAY_MS;
const MINUTE_MS: i64 = 60_000;
/// How many minutes of a past that never was the simulation starts with.
const PRETEND_MINUTES: i64 = 10;

/// Results of a minute can still arrive, or be taken back, for this long after its end.
const SETTLE_MS: i64 = 10_000;
/// Old raw samples go in slices, so that no single write takes long.
const PRUNE_SLICE_MS: i64 = 60 * MINUTE_MS;
/// If the disk refuses writes, keep about an hour in memory and drop the oldest after that.
const MAX_PENDING: usize = 50_000;

/// Name resolution is stored like a target, under this id.
pub const DNS_TARGET: TargetId = 1;

const SCHEMA: [&str; 1] = ["
    CREATE TABLE targets (
        id           INTEGER PRIMARY KEY,
        role         TEXT NOT NULL,
        name         TEXT NOT NULL,
        address      TEXT NOT NULL,
        via_ttl      INTEGER,
        answers_ping INTEGER NOT NULL,
        position     INTEGER NOT NULL,
        active       INTEGER NOT NULL
    );
    INSERT INTO targets VALUES (1, 'dns', 'DNS', '0.0.0.0', NULL, 1, 0, 0);

    -- Times are Unix milliseconds (UTC). rtt_us is NULL when the packet was lost.
    CREATE TABLE samples (
        ts     INTEGER NOT NULL,
        target INTEGER NOT NULL,
        rtt_us INTEGER,
        cause  INTEGER,
        large  INTEGER NOT NULL,
        PRIMARY KEY (ts, target)
    ) WITHOUT ROWID;

    -- minute counts from the Unix epoch. sent and lost include the long packets.
    CREATE TABLE minutes (
        minute     INTEGER NOT NULL,
        target     INTEGER NOT NULL,
        sent       INTEGER NOT NULL,
        lost       INTEGER NOT NULL,
        large_sent INTEGER NOT NULL,
        large_lost INTEGER NOT NULL,
        min_us     INTEGER,
        avg_us     INTEGER,
        p50_us     INTEGER,
        p95_us     INTEGER,
        max_us     INTEGER,
        jitter_us  INTEGER,
        PRIMARY KEY (minute, target)
    ) WITHOUT ROWID;

    CREATE TABLE gaps (
        id     INTEGER PRIMARY KEY,
        start  INTEGER NOT NULL,
        end    INTEGER NOT NULL,
        reason TEXT NOT NULL
    );
    CREATE INDEX gaps_by_end ON gaps (end);

    CREATE TABLE incidents (
        id         INTEGER PRIMARY KEY,
        start      INTEGER NOT NULL,
        end        INTEGER,
        kind       TEXT NOT NULL,
        segments   TEXT NOT NULL,
        level      TEXT NOT NULL,
        confidence REAL NOT NULL,
        loss_pct   REAL NOT NULL,
        added_ms   REAL NOT NULL,
        hint       TEXT
    );
    CREATE INDEX incidents_by_start ON incidents (start);

    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) WITHOUT ROWID;
"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MinuteSummary {
    pub minute: i64,
    pub target: TargetId,
    pub sent: u32,
    pub lost: u32,
    pub large_sent: u32,
    pub large_lost: u32,
    pub min_us: Option<u32>,
    pub avg_us: Option<u32>,
    pub p50_us: Option<u32>,
    pub p95_us: Option<u32>,
    pub max_us: Option<u32>,
    pub jitter_us: Option<u32>,
}

#[derive(Debug)]
enum Write {
    Record(Record),
    Retract { since: i64 },
}

#[derive(Debug)]
pub struct Store {
    conn: Connection,
    pending: Vec<Write>,
    /// Row of every incident written during this run.
    rows: HashMap<u64, i64>,
    /// Minutes that have samples but no final summary yet.
    unfinished: BTreeSet<i64>,
    last_prune: i64,
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let mut store = Store::prepare(Connection::open(path)?)?;
        store.recover()?;
        Ok(store)
    }

    /// Opens the database. A damaged file is moved aside, because a monitor that refuses to start
    /// is worse than one that lost its history. Returns where the damaged file went, if any.
    pub fn open_or_replace(path: &Path, now: i64) -> Result<(Store, Option<PathBuf>)> {
        match Store::open(path) {
            Ok(store) => Ok((store, None)),
            Err(error) if is_damage(&error) => {
                let aside = path.with_extension(format!("damaged-{now}.db"));
                for suffix in ["-wal", "-shm"] {
                    let mut name = path.as_os_str().to_owned();
                    name.push(suffix);
                    let _ = std::fs::remove_file(PathBuf::from(name));
                }
                if std::fs::rename(path, &aside).is_err() {
                    return Err(error);
                }
                Ok((Store::open(path)?, Some(aside)))
            }
            Err(error) => Err(error),
        }
    }

    pub fn in_memory() -> Result<Store> {
        Store::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut conn: Connection) -> Result<Store> {
        conn.busy_timeout(Duration::from_secs(5))?;
        // NORMAL cannot corrupt a WAL database. A power cut may only cost the last few seconds.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "cache_size", -2_000)?;
        let version: usize = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        for (i, step) in SCHEMA.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(step)?;
            tx.pragma_update(None, "user_version", i + 1)?;
            tx.commit()?;
        }
        Ok(Store {
            conn,
            pending: Vec::new(),
            rows: HashMap::new(),
            unfinished: BTreeSet::new(),
            last_prune: 0,
        })
    }

    /// Finishes what a crash or a power cut left open.
    fn recover(&mut self) -> Result<()> {
        if let Some(last) = self.last_seen()? {
            self.conn.execute(
                "UPDATE incidents SET end = max(start, ?1) WHERE end IS NULL",
                [last],
            )?;
        }
        let rolled: Option<i64> =
            self.conn
                .query_row("SELECT max(minute) FROM minutes", [], |r| r.get(0))?;
        let mut unfinished = self
            .conn
            .prepare("SELECT DISTINCT ts / 60000 FROM samples WHERE ts >= ?1")?;
        self.unfinished = unfinished
            .query_map([rolled.unwrap_or(0) * MINUTE_MS], |r| r.get(0))?
            .collect::<Result<_>>()?;
        Ok(())
    }

    // ---- writing --------------------------------------------------------------------------

    /// Takes over the effects that concern storage. They reach the disk with the next `flush`.
    pub fn apply(&mut self, effect: Effect) {
        self.pending.push(match effect {
            Effect::Store(record) => Write::Record(record),
            Effect::Retract { since } => Write::Retract { since },
            _ => return,
        });
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Writes everything collected so far, finishes minute summaries and removes old data.
    pub fn flush(&mut self, now: i64) -> Result<()> {
        let result = self.write_pending(now);
        if result.is_err() && self.pending.len() > MAX_PENDING {
            let excess = self.pending.len() - MAX_PENDING;
            self.pending.drain(..excess);
        }
        result
    }

    fn write_pending(&mut self, now: i64) -> Result<()> {
        let mut rows = self.rows.clone();
        let mut unfinished = self.unfinished.clone();
        let tx = self.conn.transaction()?;
        for write in &self.pending {
            match write {
                Write::Record(Record::Sample(sample)) => {
                    insert_sample(&tx, sample)?;
                    unfinished.insert(sample.ts.div_euclid(MINUTE_MS));
                }
                Write::Record(Record::Gap(gap)) => {
                    tx.prepare_cached("INSERT INTO gaps (start, end, reason) VALUES (?1, ?2, ?3)")?
                        .execute(params![gap.start, gap.end, gap.reason.as_str()])?;
                }
                Write::Record(Record::Incident(Change::Write(incident))) => {
                    let row = write_incident(&tx, rows.get(&incident.key).copied(), incident)?;
                    rows.insert(incident.key, row);
                }
                Write::Record(Record::Incident(Change::Discard(key))) => {
                    if let Some(row) = rows.remove(key) {
                        tx.execute("DELETE FROM incidents WHERE id = ?1", [row])?;
                    }
                }
                Write::Retract { since } => {
                    tx.execute(
                        "DELETE FROM samples WHERE ts >= ?1 AND rtt_us IS NULL",
                        [since],
                    )?;
                }
            }
        }

        // A minute in the future means the clock was set back. It will get no more samples.
        let this_minute = now.div_euclid(MINUTE_MS);
        let done: Vec<i64> = unfinished
            .iter()
            .copied()
            .filter(|m| (m + 1) * MINUTE_MS + SETTLE_MS <= now || *m > this_minute + 1)
            .collect();
        for minute in done {
            summarize(&tx, minute)?;
            unfinished.remove(&minute);
        }

        let oldest_needed = unfinished.first().map_or(i64::MAX, |m| m * MINUTE_MS);
        prune_raw(&tx, (now - KEEP_RAW_MS).min(oldest_needed))?;
        let prune_all = now - self.last_prune >= 60 * MINUTE_MS || now < self.last_prune;
        if prune_all {
            let cutoff = now - KEEP_SUMMARY_MS;
            tx.execute(
                "DELETE FROM minutes WHERE minute < ?1",
                [cutoff.div_euclid(MINUTE_MS)],
            )?;
            tx.execute("DELETE FROM gaps WHERE end < ?1", [cutoff])?;
            tx.execute("DELETE FROM incidents WHERE start < ?1", [cutoff])?;
        }
        tx.commit()?;

        self.rows = rows;
        self.unfinished = unfinished;
        self.pending.clear();
        if prune_all {
            self.last_prune = now;
        }
        Ok(())
    }

    /// Replaces the measured targets and returns them with their ids. A device that was measured
    /// before gets its old id back, and with it its history.
    pub fn set_targets(&mut self, targets: &[Target]) -> Result<Vec<Target>> {
        let tx = self.conn.transaction()?;
        tx.execute("UPDATE targets SET active = 0", [])?;
        let mut saved = Vec::new();
        for (position, target) in targets.iter().filter(|t| t.role != Role::Dns).enumerate() {
            let address = target.address.to_string();
            let known: Option<TargetId> = tx
                .query_row(
                    "SELECT id FROM targets WHERE role = ?1 AND address = ?2 AND active = 0",
                    params![target.role.as_str(), address],
                    |r| r.get(0),
                )
                .optional()?;
            tx.execute(
                "INSERT OR REPLACE INTO targets
                 (id, role, name, address, via_ttl, answers_ping, position, active)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)",
                params![
                    known,
                    target.role.as_str(),
                    target.name,
                    address,
                    target.via_ttl,
                    target.answers_ping,
                    position as i64,
                ],
            )?;
            saved.push(Target {
                id: known.unwrap_or_else(|| tx.last_insert_rowid()),
                ..target.clone()
            });
        }
        tx.commit()?;
        Ok(saved)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [key, value],
        )?;
        Ok(())
    }

    // ---- reading --------------------------------------------------------------------------

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
    }

    pub fn targets(&self) -> Result<Vec<Target>> {
        self.conn
            .prepare(
                "SELECT id, role, name, address, via_ttl, answers_ping FROM targets
                 WHERE active = 1 ORDER BY position",
            )?
            .query_map([], |r| {
                Ok(Target {
                    id: r.get(0)?,
                    role: parsed(r, 1, Role::parse)?,
                    name: r.get(2)?,
                    address: parsed(r, 3, |t| t.parse().ok())?,
                    via_ttl: r.get(4)?,
                    answers_ping: r.get(5)?,
                })
            })?
            .collect()
    }

    /// Time of the newest stored sample.
    pub fn last_seen(&self) -> Result<Option<i64>> {
        self.conn
            .query_row("SELECT max(ts) FROM samples", [], |r| r.get(0))
    }

    /// Writes summaries of the last minutes, as if this target had been measured and had always
    /// answered after `rtt_us`.
    pub fn pretend_past(&mut self, target: TargetId, rtt_us: u32, now: i64) -> Result<()> {
        let this_minute = now.div_euclid(MINUTE_MS);
        for minute in this_minute - PRETEND_MINUTES..this_minute {
            self.conn
                .prepare_cached(
                    "INSERT INTO minutes VALUES (?1, ?2, 60, 0, 0, 0, ?3, ?3, ?3, ?3, ?3, 0)",
                )?
                .execute(params![minute, target, rtt_us])?;
        }
        Ok(())
    }

    /// Per-minute medians of a target since `from`, oldest first.
    pub fn medians(&self, target: TargetId, from: i64) -> Result<Vec<u32>> {
        self.conn
            .prepare(
                "SELECT p50_us FROM minutes
                 WHERE minute >= ?1 AND target = ?2 AND p50_us IS NOT NULL ORDER BY minute",
            )?
            .query_map([from.div_euclid(MINUTE_MS), target], |r| r.get(0))?
            .collect()
    }

    pub fn samples(&self, from: i64, to: i64) -> Result<Vec<Sample>> {
        self.conn
            .prepare(
                "SELECT ts, target, rtt_us, cause, large FROM samples
                 WHERE ts >= ?1 AND ts < ?2 ORDER BY ts, target",
            )?
            .query_map([from, to], |r| {
                Ok(Sample {
                    ts: r.get(0)?,
                    target: r.get(1)?,
                    outcome: match r.get(2)? {
                        Some(rtt_us) => Outcome::Reply { rtt_us },
                        None => Outcome::Lost(cause_from(r.get(3)?)),
                    },
                    large: r.get(4)?,
                })
            })?
            .collect()
    }

    /// Summaries of the minutes from `from` up to `to` (Unix milliseconds).
    pub fn minutes(&self, from: i64, to: i64) -> Result<Vec<MinuteSummary>> {
        self.conn
            .prepare(
                "SELECT minute, target, sent, lost, large_sent, large_lost,
                        min_us, avg_us, p50_us, p95_us, max_us, jitter_us
                 FROM minutes WHERE minute >= ?1 AND minute < ?2 ORDER BY minute, target",
            )?
            .query_map(
                [from.div_euclid(MINUTE_MS), to.div_euclid(MINUTE_MS)],
                |r| {
                    Ok(MinuteSummary {
                        minute: r.get(0)?,
                        target: r.get(1)?,
                        sent: r.get(2)?,
                        lost: r.get(3)?,
                        large_sent: r.get(4)?,
                        large_lost: r.get(5)?,
                        min_us: r.get(6)?,
                        avg_us: r.get(7)?,
                        p50_us: r.get(8)?,
                        p95_us: r.get(9)?,
                        max_us: r.get(10)?,
                        jitter_us: r.get(11)?,
                    })
                },
            )?
            .collect()
    }

    /// The newest incidents, latest first. The key of a stored incident is its row.
    pub fn incidents(&self, limit: u32) -> Result<Vec<Incident>> {
        self.conn
            .prepare(
                "SELECT id, start, end, kind, segments, level, confidence, loss_pct, added_ms, hint
                 FROM incidents ORDER BY start DESC LIMIT ?1",
            )?
            .query_map([limit], |r| {
                Ok(Incident {
                    key: r.get::<_, i64>(0)? as u64,
                    start: r.get(1)?,
                    end: r.get(2)?,
                    kind: parsed(r, 3, from_json)?,
                    segments: parsed(r, 4, from_json)?,
                    level: parsed(r, 5, from_json)?,
                    confidence: r.get(6)?,
                    loss_pct: r.get(7)?,
                    added_ms: r.get(8)?,
                    hint: match r.get::<_, Option<String>>(9)? {
                        Some(_) => Some(parsed(r, 9, from_json)?),
                        None => None,
                    },
                })
            })?
            .collect()
    }

    /// The newest gaps, latest first.
    pub fn gaps(&self, limit: u32) -> Result<Vec<Gap>> {
        self.conn
            .prepare("SELECT start, end, reason FROM gaps ORDER BY end DESC LIMIT ?1")?
            .query_map([limit], |r| {
                Ok(Gap {
                    start: r.get(0)?,
                    end: r.get(1)?,
                    reason: parsed(r, 2, GapReason::parse)?,
                })
            })?
            .collect()
    }
}

fn is_damage(error: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    matches!(
        error.sqlite_error_code(),
        Some(DatabaseCorrupt | NotADatabase)
    )
}

fn insert_sample(tx: &Transaction, sample: &Sample) -> Result<()> {
    let (rtt_us, cause) = match sample.outcome {
        Outcome::Reply { rtt_us } => (Some(rtt_us), None),
        Outcome::Lost(LossCause::Timeout) => (None, Some(0)),
        Outcome::Lost(LossCause::Unreachable) => (None, Some(1)),
        Outcome::Lost(LossCause::LocalError) => (None, Some(2)),
    };
    // Two samples can only meet when the clock was set back. The newer one wins.
    tx.prepare_cached("INSERT OR REPLACE INTO samples VALUES (?1, ?2, ?3, ?4, ?5)")?
        .execute(params![
            sample.ts,
            sample.target,
            rtt_us,
            cause,
            sample.large
        ])?;
    Ok(())
}

fn cause_from(code: Option<i64>) -> LossCause {
    match code {
        Some(1) => LossCause::Unreachable,
        Some(2) => LossCause::LocalError,
        _ => LossCause::Timeout,
    }
}

fn write_incident(tx: &Transaction, row: Option<i64>, incident: &Incident) -> Result<i64> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO incidents
         (id, start, end, kind, segments, level, confidence, loss_pct, added_ms, hint)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?
    .execute(params![
        row,
        incident.start,
        incident.end,
        to_json(&incident.kind),
        to_json(&incident.segments),
        to_json(&incident.level),
        incident.confidence,
        incident.loss_pct,
        incident.added_ms,
        incident.hint.as_ref().map(to_json),
    ])?;
    Ok(row.unwrap_or_else(|| tx.last_insert_rowid()))
}

fn summarize(tx: &Transaction, minute: i64) -> Result<()> {
    type Row = (TargetId, Option<u32>, bool);
    let rows: Vec<Row> = tx
        .prepare_cached(
            "SELECT target, rtt_us, large FROM samples
             WHERE ts >= ?1 AND ts < ?2 ORDER BY target, ts",
        )?
        .query_map([minute * MINUTE_MS, (minute + 1) * MINUTE_MS], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_>>()?;
    for group in rows.chunk_by(|a, b| a.0 == b.0) {
        let count = |test: &dyn Fn(&Row) -> bool| group.iter().filter(|r| test(r)).count();
        // Long packets take longer on slow lines, so they stay out of the latency.
        let mut rtts: Vec<u32> = group.iter().filter(|r| !r.2).filter_map(|r| r.1).collect();
        let jitter = stats::jitter(rtts.iter().copied());
        let sum: u64 = rtts.iter().map(|r| u64::from(*r)).sum();
        let average = (!rtts.is_empty()).then(|| sum / rtts.len() as u64);
        tx.prepare_cached(
            "INSERT OR REPLACE INTO minutes
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?
        .execute(params![
            minute,
            group[0].0,
            group.len(),
            count(&|r| r.1.is_none()),
            count(&|r| r.2),
            count(&|r| r.2 && r.1.is_none()),
            rtts.iter().min().copied(),
            average,
            stats::median(&mut rtts),
            stats::percentile(&mut rtts, 0.95),
            rtts.iter().max().copied(),
            jitter,
        ])?;
    }
    Ok(())
}

fn prune_raw(tx: &Transaction, cutoff: i64) -> Result<()> {
    let first: Option<i64> = tx.query_row("SELECT min(ts) FROM samples", [], |r| r.get(0))?;
    if let Some(first) = first.filter(|f| *f < cutoff) {
        tx.execute(
            "DELETE FROM samples WHERE ts < ?1",
            [cutoff.min(first + PRUNE_SLICE_MS)],
        )?;
    }
    Ok(())
}

fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("plain enums always serialize")
}

fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_str(text).ok()
}

/// Reads a text column and reports a readable error when it holds something unknown.
fn parsed<T>(row: &Row, column: usize, parse: impl Fn(&str) -> Option<T>) -> Result<T> {
    let text: String = row.get(column)?;
    parse(&text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            format!("unknown value {text:?}").into(),
        )
    })
}
