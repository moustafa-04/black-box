//! "Keep raw data for 7 days, then per-minute summaries for 1 year."

use blackbox_core::diagnosis::{FaultKind, Hint, Level, Segment};
use blackbox_core::engine::{Effect, Record};
use blackbox_core::incident::{Change, Incident};
use blackbox_core::model::*;
use blackbox_core::sim;
use blackbox_core::store::{Store, DAY_MS, KEEP_RAW_MS, KEEP_SUMMARY_MS};
use std::path::PathBuf;

const T0: i64 = 1_800_000_000_000 / 60_000 * 60_000;
const MINUTE: i64 = 60_000;

/// A folder that disappears with the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("blackbox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn database(&self) -> PathBuf {
        self.0.join("blackbox.db")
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
    assert_eq!(store.medians(5, T0).unwrap(), vec![69_000]);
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

#[test]
fn raw_data_lives_seven_days_and_summaries_one_year() {
    let mut store = Store::in_memory().unwrap();
    // One sample every ten minutes for 400 days, flushed as it comes, like in real life.
    let step = 10 * MINUTE;
    let end = T0 + 400 * DAY_MS;
    let mut now = T0;
    while now < end {
        put(&mut store, sample(now, 5, Some(40_000)));
        store.flush(now + 1).unwrap();
        now += step;
    }
    let raw = store.samples(0, i64::MAX).unwrap();
    let oldest_raw = now - raw.first().unwrap().ts;
    assert!((KEEP_RAW_MS..=KEEP_RAW_MS + 2 * step).contains(&oldest_raw));
    assert!(raw.len() as i64 >= KEEP_RAW_MS / step - 1);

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
    assert!(!ids.contains(&blackbox_core::store::DNS_TARGET));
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
