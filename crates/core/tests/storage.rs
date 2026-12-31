//! "Keep raw data for 7 days, then per-minute summaries for 1 year."

use lagsight_core::diagnosis::{FaultKind, Hint, Level, Segment};
use lagsight_core::engine::{Effect, Record};
use lagsight_core::incident::{Change, Incident};
use lagsight_core::model::*;
use lagsight_core::moment::{Cause, Explanation, Facts, Moment};
use lagsight_core::pc::{Load, Part, Share, Usage};
use lagsight_core::sim;
use lagsight_core::store::{Store, DAY_MS, DNS_TARGET, KEEP_RAW_MS, KEEP_SUMMARY_MS};
use lagsight_core::stream::{Direction, Second};
use std::path::PathBuf;

const T0: i64 = 1_800_000_000_000 / 60_000 * 60_000;
const MINUTE: i64 = 60_000;

/// A folder that disappears with the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("lagsight-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn database(&self) -> PathBuf {
        self.0.join("lagsight.db")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample(ts: i64, target: TargetId, rtt_us: Option<u32>) -> Sample {
    Sample {
        ts,
        target,
        outcome: match rtt_us {
            Some(rtt_us) => Outcome::Reply { rtt_us },
            None => Outcome::Lost(LossCause::Timeout),
        },
        large: false,
    }
}

fn put(store: &mut Store, sample: Sample) {
    store.apply(Effect::Store(Record::Sample(sample)));
}

fn incident(key: u64, start: i64, end: Option<i64>) -> Incident {
    Incident {
        key,
        start,
        end,
        kind: FaultKind::Outage,
        segments: vec![Segment::RouterProvider],
        level: Level::High,
        confidence: 0.99,
        loss_pct: 100.0,
        added_ms: 0.0,
        hint: Some(Hint::Cut),
        direction: None,
        stall_ms: None,
        usage: None,
    }
}

fn write(store: &mut Store, incident: Incident) {
    store.apply(Effect::Store(Record::Incident(Change::Write(incident))));
}

#[test]
fn samples_come_back_as_they_were_stored() {
    let mut store = Store::in_memory().unwrap();
    let samples = [
        sample(T0, 2, Some(512)),
        sample(T0 + 1, 3, None),
        Sample {
            outcome: Outcome::Lost(LossCause::Unreachable),
            large: true,
            ..sample(T0 + 2, 4, None)
        },
    ];
    for s in samples {
        put(&mut store, s);
    }
    assert!(store.samples(0, i64::MAX).unwrap().is_empty());
    store.flush(T0 + 1_000).unwrap();
    assert_eq!(store.samples(0, i64::MAX).unwrap(), samples);
    assert_eq!(store.last_seen().unwrap(), Some(T0 + 2));
}

#[test]
fn a_minute_is_summarized_once_it_is_over() {
    let mut store = Store::in_memory().unwrap();
    // 40, 41, ... 99 ms, every tenth packet lost.
    for i in 0..60 {
        let rtt = (i % 10 != 9).then_some((40 + i as u32) * 1_000);
        put(&mut store, sample(T0 + i * 1_000, 5, rtt));
    }
    store.flush(T0 + 60_500).unwrap();
    assert!(store.minutes(0, i64::MAX).unwrap().is_empty(), "too early");
    store.flush(T0 + 75_000).unwrap();
    let minutes = store.minutes(0, i64::MAX).unwrap();
    assert_eq!(minutes.len(), 1);
    let m = minutes[0];
    assert_eq!((m.minute, m.target), (T0 / MINUTE, 5));
    assert_eq!((m.sent, m.lost), (60, 6));
    assert_eq!((m.min_us, m.max_us), (Some(40_000), Some(98_000)));
    // The packet of 69 ms is among the lost ones, so the middle lies between 68 and 70 ms.
    assert_eq!(m.p50_us, Some(69_000));
    // 48 steps of 1 ms, and 5 of 2 ms across a lost packet.
    assert_eq!(m.jitter_us, Some((48 * 1_000 + 5 * 2_000) / 53));
    assert_eq!(store.medians(5, T0, i64::MAX).unwrap(), vec![69_000]);
}

#[test]
fn long_packets_are_counted_but_do_not_shift_the_latency() {
    let mut store = Store::in_memory().unwrap();
    for i in 0..10 {
        let large = i % 5 == 0;
        put(
            &mut store,
            Sample {
                large,
                ..sample(T0 + i * 1_000, 5, Some(if large { 90_000 } else { 40_000 }))
            },
        );
    }
    store.flush(T0 + 2 * MINUTE).unwrap();
    let m = store.minutes(0, i64::MAX).unwrap()[0];
    assert_eq!((m.sent, m.large_sent, m.large_lost), (10, 2, 0));
    assert_eq!((m.min_us, m.max_us), (Some(40_000), Some(40_000)));
}

fn second(at: i64) -> Second {
    Second {
        at,
        received: 62,
        sent: 61,
        receive_gap_ms: 180,
        send_gap_ms: 17,
    }
}

#[test]
fn raw_data_lives_seven_days_and_summaries_one_year() {
    let mut store = Store::in_memory().unwrap();
    // One sample every ten minutes for 400 days, flushed as it comes, like in real life.
    let step = 10 * MINUTE;
    let end = T0 + 400 * DAY_MS;
    let mut now = T0;
    while now < end {
        put(&mut store, sample(now, 5, Some(40_000)));
        store.apply(Effect::Store(Record::Traffic(now, second(now))));
        store.flush(now + 1).unwrap();
        now += step;
    }
    let raw = store.samples(0, i64::MAX).unwrap();
    let oldest_raw = now - raw.first().unwrap().ts;
    assert!((KEEP_RAW_MS..=KEEP_RAW_MS + 2 * step).contains(&oldest_raw));
    assert!(raw.len() as i64 >= KEEP_RAW_MS / step - 1);
    assert_eq!(store.traffic(0, i64::MAX).unwrap().len(), raw.len());

    let minutes = store.minutes(0, i64::MAX).unwrap();
    let oldest = now - minutes.first().unwrap().minute * MINUTE;
    let slack = 2 * 60 * MINUTE;
    assert!((KEEP_SUMMARY_MS - slack..=KEEP_SUMMARY_MS + slack).contains(&oldest));
}

#[test]
fn incidents_and_gaps_live_one_year_too() {
    let mut store = Store::in_memory().unwrap();
    write(&mut store, incident(1, T0, Some(T0 + MINUTE)));
    store.apply(Effect::Store(Record::Gap(Gap {
        start: T0,
        end: T0 + MINUTE,
        reason: GapReason::Sleep,
    })));
    store.flush(T0 + 364 * DAY_MS).unwrap();
    assert_eq!(store.incidents(10).unwrap().len(), 1);
    assert_eq!(store.gaps(10).unwrap().len(), 1);
    store.flush(T0 + 366 * DAY_MS).unwrap();
    assert!(store.incidents(10).unwrap().is_empty());
    assert!(store.gaps(10).unwrap().is_empty());
}

#[test]
fn a_week_away_does_not_lose_the_summary_of_the_last_minutes() {
    let folder = Folder::new("away");
    {
        let mut store = Store::open(&folder.database()).unwrap();
        for i in 0..90 {
            put(&mut store, sample(T0 + i * 1_000, 5, Some(40_000)));
        }
        // The PC is switched off before the last minute could be summarized.
        store.flush(T0 + 90_000).unwrap();
        assert_eq!(store.minutes(0, i64::MAX).unwrap().len(), 1);
    }
    let mut store = Store::open(&folder.database()).unwrap();
    store.flush(T0 + 10 * DAY_MS).unwrap();
    let minutes = store.minutes(0, i64::MAX).unwrap();
    let sent: Vec<u32> = minutes.iter().map(|m| m.sent).collect();
    assert_eq!(sent, vec![60, 30]);
    store.flush(T0 + 10 * DAY_MS + 10_000).unwrap();
    assert!(store.samples(0, i64::MAX).unwrap().is_empty());
}

#[test]
fn an_incident_is_updated_in_place_and_can_be_withdrawn() {
    let mut store = Store::in_memory().unwrap();
    write(&mut store, incident(7, T0, None));
    store.flush(T0 + 1).unwrap();
    let mut longer = incident(7, T0, Some(T0 + 90_000));
    longer.segments = vec![Segment::Provider];
    write(&mut store, longer.clone());
    store.flush(T0 + 2).unwrap();
    let stored = store.incidents(10).unwrap();
    assert_eq!(stored.len(), 1);
    longer.key = stored[0].key;
    assert_eq!(stored[0], longer);

    store.apply(Effect::Store(Record::Incident(Change::Discard(7))));
    store.flush(T0 + 3).unwrap();
    assert!(store.incidents(10).unwrap().is_empty());
}

#[test]
fn an_incident_cut_short_by_a_crash_gets_an_end() {
    let folder = Folder::new("crash");
    {
        let mut store = Store::open(&folder.database()).unwrap();
        put(&mut store, sample(T0 + 30_000, 5, None));
        write(&mut store, incident(0, T0, None));
        store.flush(T0 + 30_000).unwrap();
    }
    let mut store = Store::open(&folder.database()).unwrap();
    assert_eq!(store.incidents(1).unwrap()[0].end, Some(T0 + 30_000));
    // The new run starts counting from zero again and must not overwrite the old incident.
    write(&mut store, incident(0, T0 + DAY_MS, None));
    store.flush(T0 + DAY_MS).unwrap();
    assert_eq!(store.incidents(10).unwrap().len(), 2);
}

#[test]
fn taking_back_losses_keeps_the_replies() {
    let mut store = Store::in_memory().unwrap();
    put(&mut store, sample(T0, 5, None));
    put(&mut store, sample(T0 + 5_000, 5, Some(40_000)));
    put(&mut store, sample(T0 + 6_000, 5, None));
    store.apply(Effect::Retract { since: T0 + 4_000 });
    put(&mut store, sample(T0 + 9_000, 5, None));
    store.flush(T0 + 10_000).unwrap();
    let left: Vec<i64> = store
        .samples(0, i64::MAX)
        .unwrap()
        .iter()
        .map(|s| s.ts - T0)
        .collect();
    assert_eq!(left, vec![0, 5_000, 9_000]);
}

#[test]
fn a_known_device_gets_its_id_back() {
    let mut store = Store::in_memory().unwrap();
    let first = store.set_targets(&sim::targets(false, false)).unwrap();
    assert_eq!(store.targets().unwrap(), first);
    let mut fewer = first.clone();
    fewer.remove(0);
    store.set_targets(&fewer).unwrap();
    assert_eq!(store.targets().unwrap().len(), first.len() - 1);

    let mut renamed = sim::targets(true, false);
    renamed[0].name = "الراوتر".into();
    let again = store.set_targets(&renamed).unwrap();
    assert_eq!(again[0].id, first[0].id);
    assert_eq!(again[0].name, "الراوتر");
    let mut ids: Vec<_> = again.iter().map(|t| t.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), again.len());
    assert!(!ids.contains(&lagsight_core::store::DNS_TARGET));
}

#[test]
fn settings_survive_a_restart() {
    let folder = Folder::new("settings");
    {
        let store = Store::open(&folder.database()).unwrap();
        assert_eq!(store.setting("theme").unwrap(), None);
        store.set_setting("theme", "a").unwrap();
        store.set_setting("theme", "b").unwrap();
    }
    let store = Store::open(&folder.database()).unwrap();
    assert_eq!(store.setting("theme").unwrap().as_deref(), Some("b"));
}

#[test]
fn a_damaged_database_is_set_aside_and_replaced() {
    let folder = Folder::new("damaged");
    std::fs::write(folder.database(), b"this is not a database, not even close").unwrap();
    let (mut store, aside) = Store::open_or_replace(&folder.database(), T0).unwrap();
    let aside = aside.expect("the damaged file is kept");
    assert!(aside.exists());
    put(&mut store, sample(T0, 5, Some(1)));
    store.flush(T0).unwrap();
    assert_eq!(store.last_seen().unwrap(), Some(T0));
}

#[test]
fn a_second_reader_sees_what_the_writer_flushed() {
    let folder = Folder::new("reader");
    let mut writer = Store::open(&folder.database()).unwrap();
    let reader = Store::open(&folder.database()).unwrap();
    put(&mut writer, sample(T0, 5, Some(1)));
    writer.flush(T0).unwrap();
    assert_eq!(reader.last_seen().unwrap(), Some(T0));
}

fn load(cpu_pct: f64) -> Load {
    let share = |program: &str, amount| {
        Some(Share {
            program: program.to_owned(),
            amount,
        })
    };
    Load {
        cpu_pct,
        busiest: share("chrome.exe", 30.0),
        down_kbps: 42_000.0,
        up_kbps: 800.0,
        heaviest: share("steam.exe", 41_000.0),
        exact: true,
        late_ms: 12,
    }
}

#[test]
fn what_the_pc_did_comes_back_as_it_was_stored() {
    let mut store = Store::in_memory().unwrap();
    let mut idle = load(3.0);
    idle.busiest = None;
    idle.heaviest = None;
    for (at, load) in [(T0, load(97.0)), (T0 + 1_000, idle.clone())] {
        store.apply(Effect::Store(Record::Load(at, load)));
    }
    store.flush(T0 + 2_000).unwrap();
    let stored = store.loads(0, i64::MAX).unwrap();
    assert_eq!(stored, [(T0, load(97.0)), (T0 + 1_000, idle)]);
}

fn moment(at: i64, cause: Option<Cause>) -> Moment {
    Moment {
        at,
        verdict: cause.map(|cause| Explanation {
            cause,
            level: Level::Medium,
            facts: Facts {
                lost: 3,
                load: Some(load(50.0)),
                ..Facts::default()
            },
        }),
    }
}

fn mark(store: &mut Store, moment: Moment) {
    store.apply(Effect::Store(Record::Moment(Box::new(moment))));
}

#[test]
fn a_moment_is_stored_at_once_and_explained_later() {
    let mut store = Store::in_memory().unwrap();
    mark(&mut store, moment(T0, None));
    store.flush(T0 + 1).unwrap();
    assert_eq!(store.moments(10).unwrap(), [moment(T0, None)]);

    mark(&mut store, moment(T0 + 60_000, None));
    mark(&mut store, moment(T0, Some(Cause::Pc)));
    store.flush(T0 + 60_001).unwrap();
    let stored = store.moments(10).unwrap();
    assert_eq!(
        stored,
        [moment(T0 + 60_000, None), moment(T0, Some(Cause::Pc))]
    );
}

#[test]
fn what_was_measured_around_a_moment_is_kept_with_it() {
    let mut store = Store::in_memory().unwrap();
    let times = |store: &Store| -> Vec<i64> {
        let samples = store.samples(0, i64::MAX).unwrap();
        samples.iter().map(|s| s.ts - T0).collect()
    };
    // A sample every ten seconds for three hours, with a moment in the second one.
    let step = 10_000;
    let felt = 90 * MINUTE + 5_000;
    for at in (0..180 * MINUTE).step_by(step) {
        put(&mut store, sample(T0 + at, 5, Some(40_000)));
        store.apply(Effect::Store(Record::Load(T0 + at, load(10.0))));
    }
    mark(&mut store, moment(T0 + felt, None));
    store.flush(T0 + 180 * MINUTE).unwrap();
    // The app may be closed for long, and deletes no more than an hour at a time.
    for i in 0..6 {
        store.flush(T0 + 30 * DAY_MS + i * 10_000).unwrap();
    }
    let kept: Vec<i64> = (0..180 * MINUTE)
        .step_by(step)
        .filter(|at| (at - felt).abs() <= 30_000)
        .collect();
    assert_eq!(kept.len(), 6);
    assert_eq!(times(&store), kept);
    assert_eq!(store.loads(0, i64::MAX).unwrap().len(), 6);

    // New data goes on coming and going.
    let later = 40 * DAY_MS;
    put(&mut store, sample(T0 + later, 5, Some(40_000)));
    store.flush(T0 + later).unwrap();
    assert_eq!(times(&store).len(), 7);
    store.flush(T0 + later + 8 * DAY_MS).unwrap();
    assert_eq!(times(&store), kept);

    // After a year the moment goes, and everything with it.
    store.flush(T0 + 366 * DAY_MS).unwrap();
    assert!(store.moments(10).unwrap().is_empty());
    assert!(times(&store).is_empty());
}

#[test]
fn a_clock_that_was_once_far_ahead_does_not_stop_the_clearing_up() {
    let mut store = Store::in_memory().unwrap();
    put(&mut store, sample(T0 + 900 * DAY_MS, 5, Some(1)));
    store.flush(T0 + 1_000 * DAY_MS).unwrap();
    assert!(store.samples(0, i64::MAX).unwrap().is_empty());
    // The clock is right again.
    put(&mut store, sample(T0, 5, Some(1)));
    store.flush(T0).unwrap();
    store.flush(T0 + 8 * DAY_MS).unwrap();
    assert!(store.samples(0, i64::MAX).unwrap().is_empty());
}

/// Everything that the app writes down, once an hour for so many days, with all of it summarized.
fn fill_days(store: &mut Store, days: i64) {
    for hour in 0..days * 24 {
        let at = T0 + hour * 60 * MINUTE;
        put(store, sample(at, 5, Some(40_000)));
        store.apply(Effect::Store(Record::Load(at, load(10.0))));
        store.apply(Effect::Store(Record::Traffic(at, second(at))));
        write(store, incident(hour as u64, at, Some(at + MINUTE)));
        store.apply(Effect::Store(Record::Gap(Gap {
            start: at,
            end: at + MINUTE,
            reason: GapReason::Sleep,
        })));
        store.apply(Effect::Store(Record::Match(Match {
            start: at,
            end: at + MINUTE,
            server: "24.105.30.129:26503".parse().unwrap(),
        })));
        if hour % 5 == 0 {
            mark(store, moment(at + 1_000, Some(Cause::Pc)));
        }
    }
    store.flush(T0 + days * DAY_MS).unwrap();
    store.note_game(true, T0).unwrap();
    store.note_game(false, T0 + MINUTE).unwrap();
}

/// The times of all that is stored, table by table.
fn times(store: &Store) -> [Vec<i64>; 9] {
    let all = (0, i64::MAX);
    let sorted = |mut times: Vec<i64>| {
        times.sort_unstable();
        times
    };
    let minutes = store.minutes(0, i64::MAX).unwrap();
    let samples = store.samples(all.0, all.1).unwrap();
    let loads = store.loads(all.0, all.1).unwrap();
    let traffic = store.traffic(all.0, all.1).unwrap();
    let incidents = store.incidents(u32::MAX).unwrap();
    let gaps = store.gaps(u32::MAX).unwrap();
    let matches = store.matches(u32::MAX).unwrap();
    let moments = store.moments(u32::MAX).unwrap();
    let games = store.games(u32::MAX).unwrap();
    [
        sorted(minutes.iter().map(|m| m.minute * MINUTE).collect()),
        sorted(samples.iter().map(|s| s.ts).collect()),
        sorted(loads.iter().map(|l| l.0).collect()),
        sorted(traffic.iter().map(|t| t.at).collect()),
        sorted(incidents.iter().map(|i| i.start).collect()),
        sorted(gaps.iter().map(|g| g.end).collect()),
        sorted(matches.iter().map(|m| m.start).collect()),
        sorted(moments.iter().map(|m| m.at).collect()),
        sorted(games.iter().map(|g| g.0).collect()),
    ]
}

/// What is left of these times when nothing is overdue any more.
fn after_clearing_up(before: &[Vec<i64>; 9], now: i64) -> [Vec<i64>; 9] {
    let year = now - KEEP_SUMMARY_MS;
    let mut left = before.clone();
    for (table, times) in left.iter_mut().enumerate() {
        // Of the raw data, only what surrounds a moment is that old.
        let is_raw = (1..=3).contains(&table);
        let near = |at: i64| before[7].iter().any(|m| (m - at).abs() <= 30_000);
        times.retain(|at| *at >= year && (!is_raw || *at >= now - KEEP_RAW_MS || near(*at)));
    }
    left
}

#[test]
fn a_long_absence_is_cleared_up_in_slices() {
    let mut store = Store::in_memory().unwrap();
    fill_days(&mut store, 40);
    // The raw data of so much time takes a while of its own.
    for i in 0..40 * 24 {
        store.flush(T0 + 100 * DAY_MS + i).unwrap();
    }
    let before = times(&store);
    assert_eq!(before[0].len(), 40 * 24);

    // The first 30 days are too old.
    let now = T0 + KEEP_SUMMARY_MS + 30 * DAY_MS - 30 * MINUTE;
    let mut last = before.clone();
    let mut flushes = 0;
    loop {
        store.flush(now + flushes).unwrap();
        flushes += 1;
        let left = times(&store);
        for (left, last) in left.iter().zip(&last) {
            assert!(last.len() - left.len() <= 25, "more than a day at once");
        }
        if left == last {
            break;
        }
        last = left;
    }
    assert!((30..=32).contains(&flushes), "{flushes}");
    assert_eq!(last, after_clearing_up(&before, now));

    // From then on once an hour is enough.
    store.flush(now + 59 * MINUTE).unwrap();
    assert_eq!(times(&store), last);
    let later = now + 61 * MINUTE;
    store.flush(later).unwrap();
    assert_eq!(times(&store), after_clearing_up(&before, later));
}

#[test]
fn clearing_up_goes_on_after_a_restart() {
    let folder = Folder::new("clearing");
    let mut store = Store::open(&folder.database()).unwrap();
    fill_days(&mut store, 20);
    let before = times(&store);
    let now = T0 + KEEP_SUMMARY_MS + 10 * DAY_MS - 30 * MINUTE;
    // The app never runs for long.
    for i in 0..20 * 24 {
        if i < 15 {
            drop(store);
            store = Store::open(&folder.database()).unwrap();
        }
        store.flush(now + i).unwrap();
        if i == 4 {
            let oldest = times(&store)[0][0];
            assert_eq!(oldest, T0 + 5 * DAY_MS);
        }
    }
    assert_eq!(times(&store), after_clearing_up(&before, now));
}

#[test]
fn after_more_than_a_year_away_the_raw_data_goes_in_slices_too() {
    let mut store = Store::in_memory().unwrap();
    fill_days(&mut store, 7);
    let now = T0 + 400 * DAY_MS;
    for i in 0..7 * 24 {
        let had = times(&store);
        store.flush(now + i).unwrap();
        let left = times(&store);
        for table in 1..=3 {
            // An hour that is due, and what surrounded the moments of a day.
            assert!(had[table].len() - left[table].len() <= 7);
        }
    }
    assert!(times(&store).iter().all(Vec::is_empty));
}

#[test]
fn a_clock_that_jumps_ahead_while_clearing_up_costs_little() {
    let mut store = Store::in_memory().unwrap();
    fill_days(&mut store, 20);
    let before = times(&store);
    let now = T0 + 20 * DAY_MS;
    store.flush(now + 1).unwrap();
    // For one flush the clock is years ahead, and then right again.
    store.flush(now + 5_000 * DAY_MS).unwrap();
    store.flush(now + 2).unwrap();
    assert_eq!(times(&store)[0], before[0][24..]);

    // Set back in the middle of clearing up, it removes nothing that is not a year old.
    let late = T0 + KEEP_SUMMARY_MS + 10 * DAY_MS - 30 * MINUTE;
    store.flush(late).unwrap();
    store.flush(late - 8 * DAY_MS).unwrap();
    store.flush(late - 8 * DAY_MS + 1).unwrap();
    assert_eq!(times(&store)[0], before[0][48..]);
    for i in 0..20 * 24 {
        store.flush(late + i).unwrap();
    }
    assert_eq!(times(&store), after_clearing_up(&before, late));
}

#[test]
fn the_times_of_the_game_are_kept() {
    let folder = Folder::new("games");
    {
        let mut store = Store::open(&folder.database()).unwrap();
        store.note_game(true, T0).unwrap();
        store.note_game(false, T0 + MINUTE).unwrap();
        store.note_game(true, T0 + 2 * MINUTE).unwrap();
        put(&mut store, sample(T0 + 3 * MINUTE, 5, Some(1)));
        store.flush(T0 + 3 * MINUTE).unwrap();
        assert_eq!(store.games(1).unwrap(), [(T0 + 2 * MINUTE, None)]);
        // The power goes out in the middle of a match.
    }
    let store = Store::open(&folder.database()).unwrap();
    assert_eq!(
        store.games(10).unwrap(),
        [
            (T0 + 2 * MINUTE, Some(T0 + 3 * MINUTE)),
            (T0, Some(T0 + MINUTE))
        ]
    );
}

#[test]
fn a_match_is_written_down_while_it_lasts() {
    let mut store = Store::in_memory().unwrap();
    let on = |start: i64, end: i64, server: &str| Match {
        start,
        end,
        server: server.parse().unwrap(),
    };
    let first = on(T0, T0 + MINUTE, "203.0.113.7:26503");
    let second_one = on(T0 + 20 * MINUTE, T0 + 30 * MINUTE, "203.0.113.90:26511");
    for game in [on(T0, T0, "203.0.113.7:26503"), first, second_one] {
        store.apply(Effect::Store(Record::Match(game)));
        store.flush(game.end).unwrap();
    }
    assert_eq!(store.matches(10).unwrap(), [second_one, first]);

    store.apply(Effect::Store(Record::Traffic(T0 + 5_000, second(T0))));
    store.flush(T0 + 31 * MINUTE).unwrap();
    // It is found by the time of the clock.
    let during = store.traffic(first.start, first.end).unwrap();
    assert_eq!(during, [second(T0 + 5_000)]);

    store.flush(T0 + 366 * DAY_MS).unwrap();
    assert!(store.matches(10).unwrap().is_empty());
}

#[test]
fn a_game_server_is_remembered_but_not_measured() {
    let mut store = Store::in_memory().unwrap();
    store.set_targets(&sim::targets(false, false)).unwrap();
    let before = store.targets().unwrap();
    let game = |address: [u8; 4]| Target {
        id: 0,
        role: Role::Game,
        name: "server".to_owned(),
        address: address.into(),
        via_ttl: Some(9),
        answers_ping: true,
    };
    let one = store.remember_target(&game([203, 0, 113, 7])).unwrap();
    let other = store.remember_target(&game([203, 0, 113, 90])).unwrap();
    assert_ne!(one.id, other.id);
    assert!(before.iter().all(|t| t.id != one.id && t.id != other.id));
    let again = store.remember_target(&game([203, 0, 113, 7])).unwrap();
    assert_eq!(again, one);
    assert_eq!(store.targets().unwrap(), before);
}

#[test]
fn an_incident_remembers_the_way_that_got_lost() {
    let mut store = Store::in_memory().unwrap();
    let lost = Incident {
        kind: FaultKind::Loss,
        direction: Some(Direction::Upload),
        stall_ms: Some(320),
        ..incident(1, T0, None)
    };
    write(&mut store, lost.clone());
    store.flush(T0).unwrap();
    assert_eq!(store.incidents(1).unwrap(), [lost]);
}

#[test]
fn an_incident_remembers_what_this_pc_had_to_do_with_it() {
    let mut store = Store::in_memory().unwrap();
    let slow = Incident {
        kind: FaultKind::Delay,
        hint: Some(Hint::Congestion),
        usage: Some(Usage {
            down_kbps: 40_000.0,
            up_kbps: 900.0,
            program: Some("steam.exe".to_owned()),
            exact: false,
            part: Part::Cause,
        }),
        ..incident(1, T0, None)
    };
    write(&mut store, slow.clone());
    store.flush(T0).unwrap();
    assert_eq!(store.incidents(1).unwrap(), [slow]);
}

#[test]
fn the_database_of_an_older_version_goes_on_being_used() {
    let folder = Folder::new("older");
    let old = rusqlite::Connection::open(folder.database()).unwrap();
    old.execute_batch(include_str!("version_0_2_0.sql"))
        .unwrap();
    old.execute_batch(&format!(
        "INSERT INTO targets VALUES (2, 'router', 'Router', '192.168.0.1', 1, 1, 0, 1);
         INSERT INTO samples VALUES ({T0}, 5, 40000, NULL, 0);
         INSERT INTO incidents VALUES
             (1, {T0}, {T0}, '\"loss\"', '[\"provider\"]', '\"high\"', 0.99, 12.0, 0.0, NULL);"
    ))
    .unwrap();
    drop(old);

    let mut store = Store::open(&folder.database()).unwrap();
    assert_eq!(store.last_seen().unwrap(), Some(T0));
    // The network that this is from is still to be recognised.
    let targets = store.targets().unwrap();
    assert!(!targets.is_empty());
    let router = targets.iter().find(|t| t.role == Role::Router);
    let router = router.map(|t| t.address);
    let home = NetworkMark::of(b"home");
    assert!(!store.enter_network(Some(home), router).unwrap());
    assert_eq!(store.targets().unwrap(), targets);
    let [incident] = &store.incidents(10).unwrap()[..] else {
        panic!("the old incident is gone");
    };
    assert_eq!(incident.segments, [Segment::Provider]);
    assert_eq!(incident.usage, None);
    assert_eq!((incident.direction, incident.stall_ms), (None, None));
    mark(&mut store, moment(T0 + 5, Some(Cause::Nothing)));
    store.apply(Effect::Store(Record::Traffic(T0 + 5, second(T0 + 5))));
    store.flush(T0 + 10).unwrap();
    assert_eq!(store.moments(10).unwrap().len(), 1);
    assert_eq!(store.traffic(T0, T0 + 10).unwrap(), [second(T0 + 5)]);
}

/// Two simulated hours, stored as the real app would, and compared with what was sent.
#[test]
fn a_simulated_evening_reaches_the_disk_completely() {
    let mut store = Store::in_memory().unwrap();
    let mut world = sim::World::new(3, sim::targets(false, false));
    world.run(3_600.0);
    world.run_with(sim::Fault::Cut(Segment::Provider), 60.0);
    world.run(3_600.0);
    for s in &world.samples {
        put(&mut store, *s);
    }
    for i in world.incidents.values() {
        write(&mut store, i.clone());
    }
    store.flush(world.now.wall + MINUTE).unwrap();

    assert_eq!(
        store.samples(0, i64::MAX).unwrap().len(),
        world.samples.len()
    );
    let minutes = store.minutes(0, i64::MAX).unwrap();
    let sent: u32 = minutes.iter().map(|m| m.sent).sum();
    assert_eq!(sent as usize, world.samples.len());
    let stored = store.incidents(10).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].segments, vec![Segment::Provider]);
}

#[test]
fn what_lies_between_two_times_includes_what_reaches_into_them() {
    let mut store = Store::in_memory().unwrap();
    let hour = |n: i64| T0 + n * 60 * MINUTE;
    write(&mut store, incident(1, hour(1), Some(hour(3))));
    write(&mut store, incident(2, hour(5), Some(hour(5) + 1_000)));
    write(&mut store, incident(3, hour(9), None));
    for (start, end) in [(hour(1), hour(3)), (hour(4), hour(5))] {
        store.apply(Effect::Store(Record::Gap(Gap {
            start,
            end,
            reason: GapReason::Sleep,
        })));
    }
    for n in [2, 5, 7] {
        mark(&mut store, moment(hour(n), None));
    }
    store.note_game(true, hour(4)).unwrap();
    store.note_game(false, hour(6)).unwrap();
    store.note_game(true, hour(8)).unwrap();
    store.flush(hour(10)).unwrap();

    let starts = |from, to| -> Vec<i64> {
        let found = store.incidents_between(from, to).unwrap();
        found.iter().map(|i| i.start).collect()
    };
    // Oldest first. The one that goes on has no end, so it belongs to every later time.
    assert_eq!(starts(hour(0), hour(12)), [hour(1), hour(5), hour(9)]);
    assert_eq!(starts(hour(2), hour(2)), [hour(1)]);
    assert_eq!(starts(hour(4), hour(5)), [0; 0], "it begins just then");
    assert_eq!(starts(hour(11), hour(12)), [hour(9)]);

    let gaps = store.gaps_between(hour(2), hour(4)).unwrap();
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].start, hour(1));
    let felt = store.moments_between(hour(2), hour(5)).unwrap();
    assert_eq!(felt.len(), 1);
    assert_eq!(felt[0].at, hour(2));
    let games = store.games_between(hour(5), hour(9)).unwrap();
    assert_eq!(games, [(hour(4), Some(hour(6))), (hour(8), None)]);
}

#[test]
fn it_is_known_how_far_back_the_records_go() {
    let mut store = Store::in_memory().unwrap();
    assert_eq!(store.first_seen().unwrap(), None);
    assert_eq!(store.raw_since().unwrap(), i64::MIN);
    for i in 0..180 {
        put(&mut store, sample(T0 + i * 1_000, 5, Some(40_000)));
    }
    store.flush(T0 + 3 * MINUTE + 15_000).unwrap();
    assert_eq!(store.first_seen().unwrap(), Some(T0));
    assert_eq!(store.summarized_to().unwrap(), T0 + 3 * MINUTE);

    store.flush(T0 + 2 * MINUTE + KEEP_RAW_MS).unwrap();
    assert_eq!(store.raw_since().unwrap(), T0 + 2 * MINUTE);
    assert_eq!(store.samples(0, i64::MAX).unwrap()[0].ts, T0 + 2 * MINUTE);
    // The summaries still reach back to the beginning.
    assert_eq!(store.first_seen().unwrap(), Some(T0));
    let medians = |from, to| store.medians(5, from, to).unwrap().len();
    assert_eq!(medians(T0, T0 + 2 * MINUTE), 2);
    assert_eq!(medians(T0 + MINUTE, i64::MAX), 2);

    // The PC went to sleep before anything was measured.
    let slept = Gap {
        start: T0 - MINUTE,
        end: T0,
        reason: GapReason::Sleep,
    };
    store.apply(Effect::Store(Record::Gap(slept)));
    store.flush(T0 + 2 * MINUTE + KEEP_RAW_MS).unwrap();
    assert_eq!(store.first_seen().unwrap(), Some(T0 - MINUTE));
}

#[test]
fn a_device_that_is_no_longer_measured_is_still_known() {
    let mut store = Store::in_memory().unwrap();
    store.set_targets(&sim::targets(true, false)).unwrap();
    store.set_targets(&sim::targets(false, false)).unwrap();
    let is_middle = |t: &Target| t.role == Role::Middle;
    assert!(!store.targets().unwrap().iter().any(is_middle));
    let known = store.known_targets().unwrap();
    assert!(known.iter().any(is_middle));
    // Looking up names is measured too, but it is no device.
    assert!(known.iter().all(|t| t.id != DNS_TARGET));
}

#[test]
fn whoever_only_reads_changes_nothing() {
    let folder = Folder::new("read-only");
    let mut store = Store::open(&folder.database()).unwrap();
    write(&mut store, incident(1, T0, None));
    put(&mut store, sample(T0 + 5_000, 5, Some(40_000)));
    store.flush(T0 + 6_000).unwrap();
    assert_eq!(store.file(), Some(folder.database()));

    let reader = Store::read_only(&folder.database()).unwrap();
    // It does not take the running incident for one that a crash left open.
    assert_eq!(reader.incidents(10).unwrap()[0].end, None);
    assert!(reader.set_setting("a", "b").is_err());
    // The writer goes on, and the reader sees it.
    write(&mut store, incident(1, T0, Some(T0 + 9_000)));
    store.flush(T0 + 10_000).unwrap();
    assert_eq!(reader.incidents(10).unwrap()[0].end, Some(T0 + 9_000));
    assert_eq!(Store::in_memory().unwrap().file(), None);
}

#[test]
fn the_nearest_trouble_is_found_on_both_sides() {
    let mut store = Store::in_memory().unwrap();
    let fits = Incident::FITS_MS;
    write(&mut store, incident(1, T0, Some(T0 + 10_000)));
    write(&mut store, incident(2, T0 + MINUTE, Some(T0 + 5 * MINUTE)));
    write(&mut store, incident(3, T0 + 20 * MINUTE, None));
    mark(&mut store, moment(T0 + 10 * MINUTE, None));
    store.flush(T0 + 30 * MINUTE).unwrap();
    let near = |at| store.neighbours(at, None, fits).unwrap();
    let (short, long) = (T0 + 5_000, T0 + MINUTE);
    let (felt, running) = (T0 + 10 * MINUTE, T0 + 20 * MINUTE);
    assert_eq!(near(T0 - 1), (None, Some(short)));
    assert_eq!(near(short), (None, Some(long)));
    assert_eq!(near(T0 + 3 * MINUTE), (Some(long), Some(felt)));
    assert_eq!(near(felt), (Some(long), Some(running)));
    assert_eq!(near(T0 + 25 * MINUTE), (Some(running), None));
    // Whoever is in the middle of one looks for another.
    let others = store.neighbours(T0 + 3 * MINUTE, Some(long), fits);
    assert_eq!(others.unwrap(), (Some(short), Some(felt)));
    let others = store.neighbours(T0 + 1_000, Some(short), fits);
    assert_eq!(others.unwrap(), (None, Some(long)));
    // Those are the places that the incidents themselves name.
    let places: Vec<i64> = store
        .incidents(9)
        .unwrap()
        .iter()
        .map(Incident::focus)
        .collect();
    assert_eq!(places, [running, long, short]);
}

/// Faults and felt moments of three hours. The times are round, so that many of them are the same.
/// Some faults last for hours, and some go on.
fn eventful(seed: u64) -> (Store, impl FnMut(i64) -> i64) {
    let mut rng = sim::Rng::new(seed);
    let mut up_to = move |most: i64| (rng.unit() * (most + 1) as f64) as i64;
    let mut store = Store::in_memory().unwrap();
    for key in 0..up_to(60) as u64 {
        let start = T0 + up_to(180 * 12) * 5_000;
        let lasted = match up_to(9) {
            0 => None,
            1 => Some(up_to(5) * 60 * MINUTE),
            _ => Some(up_to(12) * 5_000),
        };
        let end = lasted.map(|ms| start + ms);
        write(&mut store, incident(key, start, end));
    }
    for _ in 0..up_to(6) {
        mark(&mut store, moment(T0 + up_to(180 * 12) * 5_000, None));
    }
    store.flush(T0 + 180 * MINUTE).unwrap();
    (store, up_to)
}

#[test]
fn many_times_at_once_find_the_same_as_each_alone() {
    let store = Store::in_memory().unwrap();
    assert_eq!(store.incidents_in_each(&[]).unwrap(), [[]; 0]);
    let (mut reaching, mut running) = (0, 0);
    for seed in 0..60 {
        let (store, mut up_to) = eventful(seed);
        // They overlap, are in no order, and one of them may end before it begins.
        let times: Vec<(i64, i64)> = (0..8)
            .map(|_| {
                let from = T0 + up_to(200 * 12) * 5_000;
                (from, from + (up_to(30 * 12) - 12) * 5_000)
            })
            .collect();
        let mut all = store.incidents(1_000).unwrap();
        all.sort_by_key(|i| (i.start, i.key));
        let found = store.incidents_in_each(&times).unwrap();
        assert_eq!(found.len(), times.len());
        for ((from, to), found) in times.into_iter().zip(found) {
            let within = |i: &&Incident| i.start < to && i.end.unwrap_or(to) >= from;
            let wanted: Vec<Incident> = all.iter().filter(within).cloned().collect();
            assert_eq!(found, wanted, "seed {seed}, {from} to {to}");
            assert_eq!(found, store.incidents_between(from, to).unwrap());
            let long = |i: &&Incident| i.end.is_some() && i.start < from - 60 * MINUTE;
            reaching += found.iter().filter(long).count();
            running += found.iter().filter(|i| i.end.is_none()).count();
        }
    }
    assert!(reaching > 50 && running > 50, "{reaching}, {running}");
}

#[test]
fn the_nearest_trouble_is_the_nearest_of_all() {
    let fits = Incident::FITS_MS;
    for seed in 0..150 {
        let (store, mut up_to) = eventful(seed);
        let faults = store.incidents(1_000).unwrap();
        let mut places: Vec<i64> = faults.iter().map(Incident::focus).collect();
        places.extend(store.moments(1_000).unwrap().iter().map(|m| m.at));
        for _ in 0..100 {
            let at = T0 + (up_to(200 * 24) - 240) * 2_500;
            let own = match up_to(2) {
                0 => None,
                1 => Some(at),
                _ => places.get(up_to(60) as usize).copied(),
            };
            let others = || places.iter().copied().filter(|p| Some(*p) != own);
            let before = others().filter(|p| *p < at).max();
            let after = others().filter(|p| *p > at).min();
            let found = store.neighbours(at, own, fits).unwrap();
            assert_eq!(found, (before, after), "seed {seed}, {at} without {own:?}");
        }
    }
}

#[test]
fn what_is_counted_by_the_storage_is_what_it_holds() {
    let mut store = Store::in_memory().unwrap();
    assert_eq!(store.share_busy(0, i64::MAX, 90.0).unwrap(), 0.0);
    for i in 0..10 {
        // It is written in whole percents: 89, 90, 90, 91, ...
        let load = Load {
            cpu_pct: 89.4 + 0.5 * i as f64,
            ..Load::default()
        };
        store.apply(Effect::Store(Record::Load(T0 + i, load)));
        let second = Second {
            at: T0 + i,
            received: 20,
            sent: 20,
            receive_gap_ms: 195 + i as u32,
            send_gap_ms: if i == 7 { 200 } else { 199 },
        };
        store.apply(Effect::Store(Record::Traffic(T0 + i, second)));
    }
    store.flush(T0 + 10).unwrap();
    let share = |from, to| {
        let loads = store.loads(from, to).unwrap();
        let busy = loads.iter().filter(|(_, l)| l.cpu_pct >= 90.0).count();
        busy as f64 / loads.len() as f64
    };
    for (from, to) in [(T0, T0 + 10), (T0, T0 + 3), (T0 + 1, T0 + 2)] {
        assert_eq!(store.share_busy(from, to, 90.0).unwrap(), share(from, to));
    }
    assert_eq!(share(T0, T0 + 10), 0.9);
    let silences = store.silences(T0, T0 + 9, 200, 200).unwrap();
    assert_eq!(silences, [T0 + 5, T0 + 6, T0 + 8]);
}

#[test]
fn every_network_keeps_its_own_devices_and_settings() {
    let mut store = Store::in_memory().unwrap();
    let (home, cafe) = (NetworkMark::of(b"home"), NetworkMark::of(b"cafe"));
    let router = Some(sim::ROUTER);
    let route = sim::targets(false, false);
    // What was measured before networks were told apart was at home: the router has that address.
    let before = store.set_targets(&route).unwrap();
    store.set_setting("line", "fiber").unwrap();
    assert!(!store.enter_network(Some(home), router).unwrap());
    assert_eq!(store.targets().unwrap(), before);
    assert_eq!(store.local_setting("line").unwrap().unwrap(), "fiber");

    // Another router at the same address is another network.
    assert!(store.enter_network(Some(cafe), router).unwrap());
    assert!(store.targets().unwrap().is_empty());
    assert_eq!(store.local_setting("line").unwrap(), None);
    assert!(store.is_set_anywhere("line").unwrap());
    assert!(!store.is_set_anywhere("lin").unwrap());
    let there = store.set_targets(&route).unwrap();
    assert!(there.iter().all(|t| before.iter().all(|b| b.id != t.id)));
    store.set_local_setting("line", "mobile").unwrap();

    assert!(store.enter_network(Some(home), router).unwrap());
    assert_eq!(store.targets().unwrap(), before);
    assert_eq!(store.local_setting("line").unwrap().unwrap(), "fiber");
    assert!(!store.enter_network(Some(home), router).unwrap());
    assert!(store.enter_network(Some(cafe), router).unwrap());
    assert_eq!(store.targets().unwrap(), there);
    assert_eq!(store.known_targets().unwrap().len(), 2 * route.len());
}

#[test]
fn an_update_away_from_home_leaves_the_records_of_home_alone() {
    let mut store = Store::in_memory().unwrap();
    let before = store.set_targets(&sim::targets(false, false)).unwrap();
    // Behind a VPN there is no router, and at a friend's it has another address.
    let vpn = NetworkMark::of(b"vpn");
    let friend = NetworkMark::of(b"friend");
    assert!(store.enter_network(Some(vpn), None).unwrap());
    assert!(store
        .enter_network(Some(friend), Some([10, 9, 8, 7].into()))
        .unwrap());
    assert!(store.targets().unwrap().is_empty());
    let home = NetworkMark::of(b"home");
    assert!(store.enter_network(Some(home), Some(sim::ROUTER)).unwrap());
    assert_eq!(store.targets().unwrap(), before);
}

#[test]
fn a_router_may_say_later_who_it_is() {
    let mut store = Store::in_memory().unwrap();
    store
        .enter_network(Some(NetworkMark::of(b"home")), Some(sim::ROUTER))
        .unwrap();
    let gateway = Some([10, 0, 0, 1].into());
    assert!(store.enter_network(None, gateway).unwrap());
    let route = store.set_targets(&sim::targets(false, false)).unwrap();
    let named = NetworkMark::of(b"named");
    assert!(!store.enter_network(Some(named), gateway).unwrap());
    assert_eq!(store.targets().unwrap(), route);
}

#[test]
fn a_router_that_does_not_answer_yet_is_no_new_one() {
    let mut store = Store::in_memory().unwrap();
    let home = NetworkMark::of(b"home");
    let router = Some(sim::ROUTER);
    store.enter_network(Some(home), router).unwrap();
    let route = store.set_targets(&sim::targets(false, false)).unwrap();
    assert!(!store.enter_network(None, router).unwrap());
    assert_eq!(store.targets().unwrap(), route);
    assert!(!store.enter_network(Some(home), router).unwrap());
    assert!(store
        .enter_network(None, Some([10, 0, 0, 1].into()))
        .unwrap());
}
