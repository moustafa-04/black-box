//! SQLite storage: raw samples for a week, per-minute summaries, incidents and gaps for a year.
//!
//! Records are collected in memory and written together every few seconds, so the disk can rest.

use crate::baseline::Minute;
use crate::diagnosis::FaultKind;
use crate::engine::{Effect, Record};
use crate::incident::{Change, Incident};
use crate::model::*;
use crate::moment::{self, Explanation, Moment};
use crate::pc::{Load, Share};
use crate::stats;
use crate::stream::Second;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Params, Row, Transaction};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub type Result<T> = std::result::Result<T, rusqlite::Error>;

pub const DAY_MS: i64 = 24 * 60 * 60 * 1000;
pub const KEEP_RAW_MS: i64 = 7 * DAY_MS;
pub const KEEP_SUMMARY_MS: i64 = 365 * DAY_MS;
const MINUTE_MS: i64 = 60_000;

/// Results of a minute can still arrive, or be taken back, for this long after its end.
const SETTLE_MS: i64 = 10_000;
/// Old raw data goes in slices, so that no single write takes long.
const PRUNE_SLICE_MS: i64 = 60 * MINUTE_MS;
/// Setting that tells how far that has got. What is older was kept on purpose.
const PRUNED_TO: &str = "raw_pruned_to";
/// What is older than a year goes in slices too. A day of it is about as much as an hour of raw data.
const PRUNE_ALL_SLICE_MS: i64 = DAY_MS;
/// If the disk refuses writes, keep about an hour in memory and drop the oldest after that.
const MAX_PENDING: usize = 50_000;

/// Name resolution is stored like a target, under this id.
pub const DNS_TARGET: TargetId = 1;

const SCHEMA: [&str; 3] = [
    "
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
",
    "
    -- What this PC had to do with it, as JSON. The way that got lost, and the longest that the game
    -- waited for a packet.
    ALTER TABLE incidents ADD COLUMN usage TEXT;
    ALTER TABLE incidents ADD COLUMN direction TEXT;
    ALTER TABLE incidents ADD COLUMN stall_ms INTEGER;

    -- What this PC did in the second or two before ts. Programs are named where they matter.
    CREATE TABLE loads (
        ts            INTEGER PRIMARY KEY,
        cpu_pct       INTEGER NOT NULL,
        busiest       TEXT,
        busiest_pct   INTEGER,
        down_kbps     INTEGER NOT NULL,
        up_kbps       INTEGER NOT NULL,
        heaviest      TEXT,
        heaviest_kbps INTEGER,
        exact         INTEGER NOT NULL,
        late_ms       INTEGER NOT NULL
    );

    -- When the user felt lag. The verdict is JSON, or NULL if there was no time for one. The raw
    -- data around a moment stays as long as the moment itself.
    CREATE TABLE moments (
        at      INTEGER PRIMARY KEY,
        verdict TEXT
    );

    -- When the game ran.
    CREATE TABLE games (
        id    INTEGER PRIMARY KEY,
        start INTEGER NOT NULL,
        end   INTEGER
    );

    -- When it was connected to which game server.
    CREATE TABLE matches (
        start  INTEGER PRIMARY KEY,
        end    INTEGER NOT NULL,
        server TEXT NOT NULL
    );

    -- The packets of the game and its server in the second after ts, and the longest waits for one.
    CREATE TABLE traffic (
        ts             INTEGER PRIMARY KEY,
        received       INTEGER NOT NULL,
        sent           INTEGER NOT NULL,
        receive_gap_ms INTEGER NOT NULL,
        send_gap_ms    INTEGER NOT NULL
    );
",
    "
    -- Every network that this PC was on. Each has devices, a route and a usual latency of its own.
    -- What was measured before is from the first one, whose mark is still to be learned.
    CREATE TABLE networks (
        id   INTEGER PRIMARY KEY,
        mark TEXT UNIQUE
    );
    INSERT INTO networks VALUES (1, NULL);
    ALTER TABLE targets ADD COLUMN network INTEGER NOT NULL DEFAULT 1;
",
];

/// The network that this PC is on, or was on last.
const NETWORK: &str = "network";
const FIRST_NETWORK: i64 = 1;
/// Marks a network whose router does not say who it is.
const NAMELESS: &str = "at ";

/// Whether a network from before they were told apart can be the one behind this gateway. Only the
/// address of its router tells.
fn may_be_behind(tx: &Transaction, network: i64, gateway: Option<&str>) -> Result<bool> {
    let mut devices =
        tx.prepare("SELECT role, address FROM targets WHERE network = ?1 AND active = 1")?;
    let devices: Vec<(String, String)> = devices
        .query_map([network], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_>>()?;
    let router = devices.iter().find(|d| d.0 == Role::Router.as_str());
    Ok(devices.is_empty() || router.map(|d| d.1.as_str()) == gateway)
}

/// The first network has the settings from before there were others.
fn local(key: &str, network: i64) -> String {
    match network {
        FIRST_NETWORK => key.to_owned(),
        other => format!("{key}@{other}"),
    }
}

/// The tables with raw data, which all have a time in ts.
const RAW: [&str; 3] = ["samples", "loads", "traffic"];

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

    /// Only for reading, beside the one that writes. What is asked of it keeps nobody waiting.
    pub fn read_only(path: &Path) -> Result<Store> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        Ok(Store::on(conn))
    }

    fn on(conn: Connection) -> Store {
        Store {
            conn,
            pending: Vec::new(),
            rows: HashMap::new(),
            unfinished: BTreeSet::new(),
            last_prune: 0,
        }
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
        Ok(Store::on(conn))
    }

    /// Finishes what a crash or a power cut left open.
    fn recover(&mut self) -> Result<()> {
        if let Some(last) = self.last_seen()? {
            self.conn.execute(
                "UPDATE incidents SET end = max(start, ?1) WHERE end IS NULL",
                [last],
            )?;
            self.conn.execute(
                "UPDATE games SET end = max(start, ?1) WHERE end IS NULL",
                [last],
            )?;
        }
        self.conn.execute(
            "UPDATE moments SET verdict = ?1 WHERE verdict IS NULL",
            [to_json(&Explanation::NONE)],
        )?;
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

    /// Takes over what another store has collected and not written yet.
    pub fn take_pending(&mut self, other: &mut Store) {
        self.pending.append(&mut other.pending);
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
                Write::Record(Record::Load(ts, load)) => insert_load(&tx, *ts, load)?,
                Write::Record(Record::Moment(moment)) => {
                    tx.prepare_cached("INSERT OR REPLACE INTO moments VALUES (?1, ?2)")?
                        .execute(params![moment.at, moment.verdict.as_ref().map(to_json)])?;
                }
                Write::Record(Record::Traffic(ts, second)) => {
                    tx.prepare_cached(
                        "INSERT OR REPLACE INTO traffic VALUES (?1, ?2, ?3, ?4, ?5)",
                    )?
                    .execute(params![
                        ts,
                        second.received,
                        second.sent,
                        second.receive_gap_ms,
                        second.send_gap_ms,
                    ])?;
                }
                Write::Record(Record::Match(game)) => {
                    tx.prepare_cached(
                        "INSERT INTO matches VALUES (?1, ?2, ?3)
                         ON CONFLICT (start) DO UPDATE SET end = ?2, server = ?3",
                    )?
                    .execute(params![
                        game.start,
                        game.end,
                        game.server.to_string()
                    ])?;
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
        let raw_pruned = prune_raw(&tx, (now - KEEP_RAW_MS).min(oldest_needed))?;
        let prune_all = now - self.last_prune >= 60 * MINUTE_MS || now < self.last_prune;
        let mut all_pruned = false;
        if prune_all {
            let oldest: Option<i64> =
                tx.query_row("SELECT min(minute) FROM minutes", [], |r| r.get(0))?;
            // After weeks away there is much to remove. The next flush goes on where this one ends.
            let slice_end = oldest.map_or(i64::MAX, |m| m * MINUTE_MS + PRUNE_ALL_SLICE_MS);
            let cutoff = (now - KEEP_SUMMARY_MS).min(slice_end);
            all_pruned = cutoff < slice_end;
            tx.execute(
                "DELETE FROM minutes WHERE minute < ?1",
                [cutoff.div_euclid(MINUTE_MS)],
            )?;
            tx.execute("DELETE FROM gaps WHERE end < ?1", [cutoff])?;
            tx.execute("DELETE FROM incidents WHERE start < ?1", [cutoff])?;
            tx.execute("DELETE FROM games WHERE start < ?1", [cutoff])?;
            tx.execute("DELETE FROM matches WHERE start < ?1", [cutoff])?;
            tx.execute("DELETE FROM moments WHERE at < ?1", [cutoff])?;
            // Raw data that is not cleared up yet goes in slices of its own.
            let kept = (cutoff - moment::AROUND_MS).min(raw_pruned);
            for table in RAW {
                tx.execute(&format!("DELETE FROM {table} WHERE ts < ?1"), [kept])?;
            }
        }
        tx.commit()?;

        self.rows = rows;
        self.unfinished = unfinished;
        self.pending.clear();
        if all_pruned {
            self.last_prune = now;
        }
        Ok(())
    }

    /// Replaces the measured targets and returns them with their ids. A device that was measured
    /// before gets its old id back, and with it its history.
    pub fn set_targets(&mut self, targets: &[Target]) -> Result<Vec<Target>> {
        let network = self.network()?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE targets SET active = 0 WHERE network = ?1",
            [network],
        )?;
        let mut saved = Vec::new();
        for (position, target) in targets.iter().filter(|t| t.role != Role::Dns).enumerate() {
            let address = target.address.to_string();
            let known: Option<TargetId> = tx
                .query_row(
                    "SELECT id FROM targets
                     WHERE role = ?1 AND address = ?2 AND active = 0 AND network = ?3",
                    params![target.role.as_str(), address, network],
                    |r| r.get(0),
                )
                .optional()?;
            tx.execute(
                "INSERT OR REPLACE INTO targets
                 (id, role, name, address, via_ttl, answers_ping, position, active, network)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8)",
                params![
                    known,
                    target.role.as_str(),
                    target.name,
                    address,
                    target.via_ttl,
                    target.answers_ping,
                    position as i64,
                    network,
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

    /// Remembers a game server, or what stands in for it, without measuring it from now on. Returns
    /// it with its id.
    pub fn remember_target(&self, target: &Target) -> Result<Target> {
        let network = self.network()?;
        let address = target.address.to_string();
        let known = |conn: &Connection| {
            conn.query_row(
                "SELECT id FROM targets WHERE role = ?1 AND address = ?2 AND network = ?3",
                params![target.role.as_str(), address, network],
                |r| r.get(0),
            )
            .optional()
        };
        let id = match known(&self.conn)? {
            Some(id) => id,
            None => {
                self.conn.execute(
                    "INSERT INTO targets
                     (role, name, address, via_ttl, answers_ping, position, active, network)
                     VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, ?6)",
                    params![
                        target.role.as_str(),
                        target.name,
                        address,
                        target.via_ttl,
                        target.answers_ping,
                        network,
                    ],
                )?;
                self.conn.last_insert_rowid()
            }
        };
        Ok(Target {
            id,
            ..target.clone()
        })
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            [key, value],
        )?;
        Ok(())
    }

    /// Like a setting, but every network has its own.
    pub fn set_local_setting(&self, key: &str, value: &str) -> Result<()> {
        self.set_setting(&local(key, self.network()?), value)
    }

    /// The PC is on this network now. What is measured, the route and the local settings are its own
    /// from here on. Returns whether it is another network than before.
    pub fn enter_network(
        &mut self,
        mark: Option<NetworkMark>,
        gateway: Option<Ipv4Addr>,
    ) -> Result<bool> {
        let before = self.network()?;
        let gateway = gateway.map(|g| g.to_string());
        let nameless = format!("{NAMELESS}{}", gateway.as_deref().unwrap_or("nothing"));
        let unnamed = mark.is_none();
        let mark = mark.map_or_else(|| nameless.clone(), NetworkMark::in_words);
        // A router that does not answer right after the start is still the one of before.
        let router = self.targets()?.into_iter().find(|t| t.role == Role::Router);
        let router = router.map(|t| t.address.to_string());
        if unnamed && router.is_some() && router == gateway {
            return Ok(false);
        }
        let tx = self.conn.transaction()?;
        let find = |mark: &str| {
            let sql = "SELECT id FROM networks WHERE mark = ?1";
            tx.query_row(sql, [mark], |r| r.get::<_, i64>(0)).optional()
        };
        let known = match find(&mark)? {
            Some(id) => Some(id),
            None => {
                // It did not say who it is when it was entered.
                let mut same = find(&nameless)?.filter(|id| *id == before);
                if same.is_none() {
                    let unmarked: Option<i64> = tx
                        .query_row("SELECT id FROM networks WHERE mark IS NULL", [], |r| {
                            r.get(0)
                        })
                        .optional()?;
                    same = match unmarked {
                        Some(id) if may_be_behind(&tx, id, gateway.as_deref())? => Some(id),
                        _ => None,
                    };
                }
                if let Some(id) = same {
                    let sql = "UPDATE networks SET mark = ?1 WHERE id = ?2";
                    tx.execute(sql, params![mark, id])?;
                }
                same
            }
        };
        let id = match known {
            Some(id) => id,
            None => {
                tx.execute("INSERT INTO networks (mark) VALUES (?1)", [&mark])?;
                tx.last_insert_rowid()
            }
        };
        tx.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
            params![NETWORK, id.to_string()],
        )?;
        tx.commit()?;
        Ok(id != before)
    }

    /// The game has been started or closed.
    pub fn note_game(&mut self, runs: bool, now: i64) -> Result<()> {
        self.conn
            .execute("UPDATE games SET end = ?1 WHERE end IS NULL", [now])?;
        if runs {
            self.conn
                .execute("INSERT INTO games (start) VALUES (?1)", [now])?;
        }
        Ok(())
    }

    // ---- reading --------------------------------------------------------------------------

    /// Where the records are, unless they are only in memory.
    pub fn file(&self) -> Option<PathBuf> {
        let path = self.conn.path().filter(|p| !p.is_empty());
        path.map(PathBuf::from)
    }

    fn list<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(params, read)?;
        rows.collect()
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
    }

    pub fn network(&self) -> Result<i64> {
        let stored = self.setting(NETWORK)?;
        Ok(stored
            .and_then(|id| id.parse().ok())
            .unwrap_or(FIRST_NETWORK))
    }

    pub fn local_setting(&self, key: &str) -> Result<Option<String>> {
        self.setting(&local(key, self.network()?))
    }

    /// Whether any network has a value for this.
    pub fn is_set_anywhere(&self, key: &str) -> Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM settings WHERE key = ?1 OR key GLOB ?1 || '@*')",
            [key],
            |r| r.get(0),
        )
    }

    /// Those that are measured now.
    pub fn targets(&self) -> Result<Vec<Target>> {
        self.targets_where(&format!("active = 1 AND network = {}", self.network()?))
    }

    /// Everything that was ever measured, on any network.
    pub fn known_targets(&self) -> Result<Vec<Target>> {
        self.targets_where("role <> 'dns'")
    }

    fn targets_where(&self, which: &str) -> Result<Vec<Target>> {
        let sql = format!(
            "SELECT id, role, name, address, via_ttl, answers_ping FROM targets
             WHERE {which} ORDER BY position, id"
        );
        self.list(&sql, [], |r| {
            Ok(Target {
                id: r.get(0)?,
                role: parsed(r, 1, Role::parse)?,
                name: r.get(2)?,
                address: parsed(r, 3, |t| t.parse().ok())?,
                via_ttl: r.get(4)?,
                answers_ping: r.get(5)?,
            })
        })
    }

    /// Time of the newest stored sample.
    pub fn last_seen(&self) -> Result<Option<i64>> {
        self.conn
            .query_row("SELECT max(ts) FROM samples", [], |r| r.get(0))
    }

    /// When the records begin.
    pub fn first_seen(&self) -> Result<Option<i64>> {
        let first = |sql| self.conn.query_row(sql, [], |r| r.get::<_, Option<i64>>(0));
        let minute = first("SELECT min(minute) FROM minutes")?.map(|m| m * MINUTE_MS);
        // The first minute was not a whole one, as long as its samples are still there.
        let sample = first("SELECT min(ts) FROM samples")?;
        let measured = match (minute, sample) {
            (Some(minute), Some(sample)) if sample >= minute + MINUTE_MS => Some(minute),
            (minute, sample) => sample.or(minute),
        };
        // The PC may go to sleep before anything has been measured.
        let gap = first("SELECT min(start) FROM gaps")?;
        Ok(measured.into_iter().chain(gap).min())
    }

    /// Every sample since then is still there. Of those before, only some are.
    pub fn raw_since(&self) -> Result<i64> {
        let pruned = self.setting(PRUNED_TO)?.and_then(|text| text.parse().ok());
        Ok(pruned.unwrap_or(i64::MIN))
    }

    /// Per-minute medians of a target from `from` up to `to`, oldest first.
    pub fn medians(&self, target: TargetId, from: i64, to: i64) -> Result<Vec<u32>> {
        self.list(
            "SELECT p50_us FROM minutes
             WHERE minute >= ?1 AND minute < ?2 AND target = ?3 AND p50_us IS NOT NULL
             ORDER BY minute",
            [from.div_euclid(MINUTE_MS), to.div_euclid(MINUTE_MS), target],
            |r| r.get(0),
        )
    }

    /// The same with how much they waver.
    pub fn usual_minutes(&self, target: TargetId, from: i64, to: i64) -> Result<Vec<Minute>> {
        self.list(
            "SELECT p50_us, coalesce(p95_us, p50_us), coalesce(jitter_us, 0) FROM minutes
             WHERE minute >= ?1 AND minute < ?2 AND target = ?3 AND p50_us IS NOT NULL
             ORDER BY minute",
            [from.div_euclid(MINUTE_MS), to.div_euclid(MINUTE_MS), target],
            |r| Ok(Minute::new(r.get(0)?, r.get(1)?, r.get(2)?)),
        )
    }

    /// Minutes from this one on have no summary yet.
    pub fn summarized_to(&self) -> Result<i64> {
        let last = "SELECT max(minute) FROM minutes";
        let last: Option<i64> = self.conn.query_row(last, [], |r| r.get(0))?;
        Ok(last.map_or(i64::MIN, |minute| (minute + 1) * MINUTE_MS))
    }

    pub fn samples(&self, from: i64, to: i64) -> Result<Vec<Sample>> {
        let mut samples = Vec::new();
        self.each_sample(None, from, to, |sample| samples.push(sample))?;
        Ok(samples)
    }

    /// Goes through the samples of these targets, or of all, in the order of their times.
    pub fn each_sample(
        &self,
        targets: Option<&[TargetId]>,
        from: i64,
        to: i64,
        mut visit: impl FnMut(Sample),
    ) -> Result<()> {
        let only = targets.map_or(String::new(), |ids| {
            let ids: Vec<String> = ids.iter().map(TargetId::to_string).collect();
            format!("AND target IN ({})", ids.join(", "))
        });
        let mut statement = self.conn.prepare_cached(&format!(
            "SELECT ts, target, rtt_us, cause, large FROM samples
             WHERE ts >= ?1 AND ts < ?2 {only} ORDER BY ts, target"
        ))?;
        let mut rows = statement.query([from, to])?;
        while let Some(r) = rows.next()? {
            visit(Sample {
                ts: r.get(0)?,
                target: r.get(1)?,
                outcome: match r.get(2)? {
                    Some(rtt_us) => Outcome::Reply { rtt_us },
                    None => Outcome::Lost(cause_from(r.get(3)?)),
                },
                large: r.get(4)?,
            });
        }
        Ok(())
    }

    /// Summaries of the minutes from `from` up to `to` (Unix milliseconds).
    pub fn minutes(&self, from: i64, to: i64) -> Result<Vec<MinuteSummary>> {
        self.list(
            "SELECT minute, target, sent, lost, large_sent, large_lost,
                    min_us, avg_us, p50_us, p95_us, max_us, jitter_us
             FROM minutes WHERE minute >= ?1 AND minute < ?2 ORDER BY minute, target",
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
        )
    }

    /// The newest incidents, latest first. The key of a stored incident is its row.
    pub fn incidents(&self, limit: u32) -> Result<Vec<Incident>> {
        self.incidents_where("true ORDER BY start DESC LIMIT ?1", [limit])
    }

    /// Those of which some part lies between these times, oldest first.
    pub fn incidents_between(&self, from: i64, to: i64) -> Result<Vec<Incident>> {
        let which = "start < ?2 AND ifnull(end, ?2) >= ?1 ORDER BY start";
        self.incidents_where(which, [from, to])
    }

    /// The same for each of these times. A fault can be as long as it wants, so all the earlier ones
    /// have to be looked at, but here that happens only once for all the times together.
    pub fn incidents_in_each(&self, times: &[(i64, i64)]) -> Result<Vec<Vec<Incident>>> {
        let mut oldest_first: Vec<usize> = (0..times.len()).collect();
        oldest_first.sort_by_key(|i| times[*i].0);
        let mut found = vec![Vec::new(); times.len()];
        // Those that began before `since` and were not over then.
        let mut reaching: Vec<Incident> = Vec::new();
        let mut since = i64::MIN;
        for i in oldest_first {
            let (from, to) = times[i];
            reaching.retain(|fault| fault.end.is_none_or(|end| end >= from));
            let which = "start >= ?1 AND start < ?2 AND ifnull(end, ?2) >= ?2 ORDER BY start";
            reaching.extend(self.incidents_where(which, [since, from])?);
            since = from;
            let which = "start >= ?1 AND start < ?2 ORDER BY start";
            let begun = self.incidents_where(which, [from, to])?;
            let within = |fault: &Incident| fault.start < to && fault.end.unwrap_or(to) >= from;
            let all = reaching.iter().cloned().chain(begun);
            found[i] = all.filter(within).collect();
        }
        Ok(found)
    }

    /// The latest fault or felt moment before `at`, and the first one after it, apart from the one
    /// at `own`. A fault that is not longer than `fits` is where its middle is, and a longer one
    /// where it begins.
    pub fn neighbours(
        &self,
        at: i64,
        own: Option<i64>,
        fits: i64,
    ) -> Result<(Option<i64>, Option<i64>)> {
        let felt = |which: &str, side: &str| {
            let sql =
                format!("SELECT {which}(at) FROM moments WHERE at {side} ?1 AND at IS NOT ?2");
            let mut statement = self.conn.prepare_cached(&sql)?;
            statement.query_row(params![at, own], |r| r.get::<_, Option<i64>>(0))
        };
        let faults = |which: &str| {
            self.conn.prepare_cached(&format!(
                "SELECT start, iif(end - start <= ?2, (start + end) / 2, start)
                 FROM incidents WHERE {which}"
            ))
        };
        // A fault is never before its start, and at most this far behind it. So the search can stop
        // where no other one can be closer.
        let behind = fits / 2;

        let mut before = felt("max", "<")?;
        let mut statement = faults("start < ?1 ORDER BY start DESC")?;
        let mut rows = statement.query([at, fits])?;
        while let Some(r) = rows.next()? {
            let (start, place): (i64, i64) = (r.get(0)?, r.get(1)?);
            if before.is_some_and(|before| start + behind <= before) {
                break;
            }
            if place < at && Some(place) != own {
                before = before.max(Some(place));
            }
        }

        let mut after = felt("min", ">")?;
        let mut statement = faults("start >= ?1 - ?2 / 2 ORDER BY start")?;
        let mut rows = statement.query([at, fits])?;
        while let Some(r) = rows.next()? {
            let (start, place): (i64, i64) = (r.get(0)?, r.get(1)?);
            if after.is_some_and(|after| after <= start) {
                break;
            }
            if place > at && Some(place) != own {
                after = Some(after.map_or(place, |after| after.min(place)));
            }
        }
        Ok((before, after))
    }

    /// Whether names could not be looked up since this time, though the line was fine.
    pub fn names_failed(&self, since: i64) -> Result<bool> {
        self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM incidents WHERE start >= ?1 AND kind = ?2)",
            params![since, to_json(&FaultKind::Dns)],
            |r| r.get(0),
        )
    }

    fn incidents_where(&self, which: &str, params: impl Params) -> Result<Vec<Incident>> {
        let sql = format!(
            "SELECT id, start, end, kind, segments, level, confidence, loss_pct, added_ms, hint,
                    usage, direction, stall_ms
             FROM incidents WHERE {which}"
        );
        self.list(&sql, params, |r| {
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
                hint: parsed_if_any(r, 9)?,
                usage: parsed_if_any(r, 10)?,
                direction: parsed_if_any(r, 11)?,
                stall_ms: r.get(12)?,
            })
        })
    }

    /// The newest moments at which the user felt lag, latest first.
    pub fn moments(&self, limit: u32) -> Result<Vec<Moment>> {
        self.moments_where("true ORDER BY at DESC LIMIT ?1", [limit])
    }

    /// Oldest first.
    pub fn moments_between(&self, from: i64, to: i64) -> Result<Vec<Moment>> {
        self.moments_where("at >= ?1 AND at < ?2 ORDER BY at", [from, to])
    }

    fn moments_where(&self, which: &str, params: impl Params) -> Result<Vec<Moment>> {
        let sql = format!("SELECT at, verdict FROM moments WHERE {which}");
        self.list(&sql, params, |r| {
            Ok(Moment {
                at: r.get(0)?,
                verdict: parsed_if_any(r, 1)?,
            })
        })
    }

    /// What this PC did, with the time of each look.
    pub fn loads(&self, from: i64, to: i64) -> Result<Vec<(i64, Load)>> {
        let sql = "SELECT * FROM loads WHERE ts >= ?1 AND ts < ?2 ORDER BY ts";
        self.list(sql, [from, to], |r| {
            let share = |name, amount| -> Result<Option<Share>> {
                let program: Option<String> = r.get(name)?;
                let amount: Option<f64> = r.get(amount)?;
                Ok(program
                    .zip(amount)
                    .map(|(program, amount)| Share { program, amount }))
            };
            let load = Load {
                cpu_pct: r.get("cpu_pct")?,
                busiest: share("busiest", "busiest_pct")?,
                down_kbps: r.get("down_kbps")?,
                up_kbps: r.get("up_kbps")?,
                heaviest: share("heaviest", "heaviest_kbps")?,
                exact: r.get("exact")?,
                late_ms: r.get("late_ms")?,
            };
            Ok((r.get("ts")?, load))
        })
    }

    /// For which share of the looks this PC was at least so busy.
    pub fn share_busy(&self, from: i64, to: i64, cpu_pct: f64) -> Result<f64> {
        self.conn
            .prepare_cached(
                "SELECT ifnull(avg(cpu_pct >= ?3), 0.0) FROM loads WHERE ts >= ?1 AND ts < ?2",
            )?
            .query_row(params![from, to, cpu_pct], |r| r.get(0))
    }

    /// The newest times when the game ran, latest first. The last one may still go on.
    pub fn games(&self, limit: u32) -> Result<Vec<(i64, Option<i64>)>> {
        self.games_where("true ORDER BY start DESC LIMIT ?1", [limit])
    }

    /// Those of which some part lies between these times, oldest first.
    pub fn games_between(&self, from: i64, to: i64) -> Result<Vec<(i64, Option<i64>)>> {
        let which = "start < ?2 AND ifnull(end, ?2) >= ?1 ORDER BY start";
        self.games_where(which, [from, to])
    }

    fn games_where(&self, which: &str, params: impl Params) -> Result<Vec<(i64, Option<i64>)>> {
        let sql = format!("SELECT start, end FROM games WHERE {which}");
        self.list(&sql, params, |r| Ok((r.get(0)?, r.get(1)?)))
    }

    /// The newest stays on a game server, latest first.
    pub fn matches(&self, limit: u32) -> Result<Vec<Match>> {
        self.matches_where("true ORDER BY start DESC LIMIT ?1", [limit])
    }

    /// Those of which some part lies between these times, oldest first.
    pub fn matches_between(&self, from: i64, to: i64) -> Result<Vec<Match>> {
        self.matches_where("start < ?2 AND end >= ?1 ORDER BY start", [from, to])
    }

    fn matches_where(&self, which: &str, params: impl Params) -> Result<Vec<Match>> {
        let sql = format!("SELECT start, end, server FROM matches WHERE {which}");
        self.list(&sql, params, |r| {
            Ok(Match {
                start: r.get(0)?,
                end: r.get(1)?,
                server: parsed(r, 2, |t| t.parse().ok())?,
            })
        })
    }

    /// What the game and its server did in each second, with the time at which it began.
    pub fn traffic(&self, from: i64, to: i64) -> Result<Vec<Second>> {
        let sql = "SELECT * FROM traffic WHERE ts >= ?1 AND ts < ?2 ORDER BY ts";
        self.list(sql, [from, to], |r| {
            Ok(Second {
                at: r.get("ts")?,
                received: r.get("received")?,
                sent: r.get("sent")?,
                receive_gap_ms: r.get("receive_gap_ms")?,
                send_gap_ms: r.get("send_gap_ms")?,
            })
        })
    }

    /// When the game waited at least `silent_ms` for a packet, though it never took `hang_ms` to send
    /// one itself.
    pub fn silences(&self, from: i64, to: i64, silent_ms: u32, hang_ms: u32) -> Result<Vec<i64>> {
        self.list(
            "SELECT ts FROM traffic
             WHERE ts >= ?1 AND ts < ?2 AND receive_gap_ms >= ?3 AND send_gap_ms < ?4 ORDER BY ts",
            params![from, to, silent_ms, hang_ms],
            |r| r.get(0),
        )
    }

    /// The newest gaps, latest first.
    pub fn gaps(&self, limit: u32) -> Result<Vec<Gap>> {
        self.gaps_where("true ORDER BY end DESC LIMIT ?1", [limit])
    }

    /// Those of which some part lies between these times, oldest first.
    pub fn gaps_between(&self, from: i64, to: i64) -> Result<Vec<Gap>> {
        self.gaps_where("start < ?2 AND end >= ?1 ORDER BY start", [from, to])
    }

    fn gaps_where(&self, which: &str, params: impl Params) -> Result<Vec<Gap>> {
        let sql = format!("SELECT start, end, reason FROM gaps WHERE {which}");
        self.list(&sql, params, |r| {
            Ok(Gap {
                start: r.get(0)?,
                end: r.get(1)?,
                reason: parsed(r, 2, GapReason::parse)?,
            })
        })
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

fn insert_load(tx: &Transaction, ts: i64, load: &Load) -> Result<()> {
    /// Programs that use less of the processors are not worth their names.
    const NOTABLE_PCT: f64 = 5.0;
    let busiest = load.busiest.as_ref().filter(|s| s.amount >= NOTABLE_PCT);
    let heaviest = load.heaviest.as_ref();
    let whole = |value: f64| value.round() as i64;
    tx.prepare_cached(
        "INSERT OR REPLACE INTO loads VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?
    .execute(params![
        ts,
        whole(load.cpu_pct),
        busiest.map(|s| &s.program),
        busiest.map(|s| whole(s.amount)),
        whole(load.down_kbps),
        whole(load.up_kbps),
        heaviest.map(|s| &s.program),
        heaviest.map(|s| whole(s.amount)),
        load.exact,
        load.late_ms,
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
         (id, start, end, kind, segments, level, confidence, loss_pct, added_ms, hint, usage,
          direction, stall_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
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
        incident.usage.as_ref().map(to_json),
        incident.direction.as_ref().map(to_json),
        incident.stall_ms,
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

/// Removes the next slice of raw data from before `cutoff`, apart from what surrounds a moment.
/// Returns up to where that is done.
fn prune_raw(tx: &Transaction, cutoff: i64) -> Result<i64> {
    let pruned: Option<i64> = tx
        .prepare_cached("SELECT value FROM settings WHERE key = ?1")?
        .query_row([PRUNED_TO], |r| r.get::<_, String>(0))
        .optional()?
        .and_then(|text| text.parse().ok());
    // If the clock was once far ahead, that is no reason to stop here until then.
    let from = pruned.filter(|to| *to <= cutoff).unwrap_or(i64::MIN);
    let mut first: Option<i64> = None;
    for table in RAW {
        let oldest: Option<i64> = tx
            .prepare_cached(&format!("SELECT min(ts) FROM {table} WHERE ts >= ?1"))?
            .query_row([from], |r| r.get(0))?;
        first = first.into_iter().chain(oldest).min();
    }
    let Some(first) = first.filter(|f| *f < cutoff) else {
        return Ok(cutoff);
    };
    let to = cutoff.min(first + PRUNE_SLICE_MS);
    for table in RAW {
        tx.prepare_cached(&format!(
            "DELETE FROM {table} WHERE ts >= ?1 AND ts < ?2 AND NOT EXISTS
             (SELECT 1 FROM moments WHERE at BETWEEN {table}.ts - ?3 AND {table}.ts + ?3)"
        ))?
        .execute([first, to, moment::AROUND_MS])?;
    }
    tx.prepare_cached("INSERT OR REPLACE INTO settings VALUES (?1, ?2)")?
        .execute([PRUNED_TO, &to.to_string()])?;
    Ok(to)
}

fn to_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("plain enums always serialize")
}

fn from_json<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_str(text).ok()
}

/// The same for a column that can be empty. What another version of the app has written there and
/// this one cannot read counts as empty, because it is only an addition.
fn parsed_if_any<T: serde::de::DeserializeOwned>(row: &Row, column: usize) -> Result<Option<T>> {
    let text: Option<String> = row.get(column)?;
    Ok(text.as_deref().and_then(from_json))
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
