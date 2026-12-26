//! "After sleep or shutdown, record 'no data', never 'outage'."

use lagsight_core::engine::{Engine, State};
use lagsight_core::model::{Gap, GapReason, LinkInfo, LinkState, Now, Outcome};
use lagsight_core::sim::{targets, Fault, World, DNS_ID};
use lagsight_core::{diagnosis::Hint, diagnosis::Segment};

const MINUTE: i64 = 60_000;

fn lost_samples(world: &World) -> usize {
    world
        .samples
        .iter()
        .filter(|s| matches!(s.outcome, Outcome::Lost(_)))
        .count()
}

fn steady(seed: u64) -> World {
    let mut world = World::new(seed, targets(false, false));
    world.net.stray_loss = 0.0;
    world.run(60.0);
    world
}

#[track_caller]
fn only_gap(world: &World) -> Gap {
    assert_eq!(world.gaps.len(), 1, "{:?}", world.gaps);
    world.gaps[0]
}

#[test]
fn sleep_is_a_gap_and_not_an_outage() {
    let mut world = steady(1);
    let asleep = world.now.wall;
    world.sleep(8.0 * 3600.0, true);
    let awake = world.now.wall;
    world.run(60.0);

    let gap = only_gap(&world);
    assert_eq!(gap.reason, GapReason::Sleep);
    assert_eq!(gap.start, asleep);
    assert!((gap.end - awake).abs() < 1_000, "{gap:?}");
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    assert_eq!(lost_samples(&world), 0);
    assert_eq!(world.engine.snapshot().state, State::Healthy);
}

#[test]
fn the_network_may_take_a_while_to_come_back_after_sleep() {
    let mut world = steady(2);
    world.sleep(3600.0, true);
    // Wi-Fi needs twelve seconds to reconnect. Nothing about that is an outage.
    world.run_with(Fault::Cut(Segment::PcRouter), 12.0);
    let back = world.now.wall;
    world.run(60.0);

    let gap = only_gap(&world);
    assert_eq!(gap.reason, GapReason::Sleep);
    assert!((gap.end - back).abs() < 1_500, "{gap:?}, back at {back}");
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    assert_eq!(lost_samples(&world), 0);
}

#[test]
fn a_line_that_stays_dead_after_sleep_is_an_outage_in_the_end() {
    let mut world = steady(3);
    world.sleep(3600.0, true);
    world.run_with(Fault::Cut(Segment::RouterProvider), 120.0);
    assert_eq!(world.incidents.len(), 1, "{:#?}", world.incidents);
    // The router answers at once, so measuring starts at once and the outage is seen in full.
    let incident = world.incidents.values().next().unwrap();
    assert_eq!(incident.segments, vec![Segment::RouterProvider]);
}

#[test]
fn a_pause_nobody_announced_is_a_gap_too() {
    let mut world = steady(4);
    let before = world.now.wall;
    world.sleep(1800.0, false);
    world.run(60.0);

    let gap = only_gap(&world);
    assert_eq!(gap.reason, GapReason::Paused);
    assert!((gap.start - before).abs() <= 1_000, "{gap:?}");
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    assert_eq!(lost_samples(&world), 0);
}

#[test]
fn packets_lost_while_falling_asleep_are_forgotten() {
    let mut world = steady(5);
    // The network card goes down three seconds before the PC stops.
    world.run_with(Fault::Cut(Segment::PcRouter), 3.0);
    world.sleep(600.0, false);
    world.run(60.0);
    assert_eq!(lost_samples(&world), 0);
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

#[test]
fn a_sleep_that_was_announced_but_did_not_happen_is_noticed() {
    let mut world = steady(6);
    let effects = world.engine.on_suspend(world.now);
    assert!(effects.is_empty());
    world.run(60.0);
    let gap = only_gap(&world);
    assert!(gap.end - gap.start < 15_000, "{gap:?}");
    assert_eq!(world.engine.snapshot().state, State::Healthy);
}

#[test]
fn time_while_the_app_was_closed_is_a_gap() {
    let mut world = World::new(7, targets(false, false));
    let closed = world.now.wall - 9 * 60 * MINUTE;
    world.engine = Engine::new(world.now, targets(false, false), DNS_ID, Some(closed));
    let opened = world.now.wall;
    world.run(30.0);
    let gap = only_gap(&world);
    assert_eq!(gap.reason, GapReason::AppClosed);
    assert_eq!(gap.start, closed);
    assert!((gap.end - opened).abs() < 1_000);
}

#[test]
fn the_very_first_run_has_no_gap() {
    let world = steady(8);
    assert!(world.gaps.is_empty());
}

#[test]
fn setting_the_clock_does_not_confuse_the_measurements() {
    for jump in [2 * 60 * MINUTE, -2 * 60 * MINUTE] {
        let mut world = steady(9);
        world.now = Now {
            wall: world.now.wall + jump,
            ..world.now
        };
        world.run(60.0);
        assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
        assert_eq!(world.engine.snapshot().state, State::Healthy);
        // Time that went backwards leaves no hole.
        assert_eq!(world.gaps.len(), usize::from(jump > 0), "{:?}", world.gaps);
    }
}

#[test]
fn an_unplugged_cable_is_known_at_once() {
    let mut world = steady(10);
    let unplugged = world.now.wall;
    world.engine.on_link(
        world.now,
        LinkInfo {
            state: LinkState::Down,
            ..LinkInfo::default()
        },
    );
    world.net.faults.push(Fault::Cut(Segment::PcRouter));
    world.run(1.1);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Disconnected);
    let finding = snapshot.finding.unwrap();
    assert_eq!(finding.segments, vec![Segment::PcRouter]);
    assert_eq!(finding.hint, Some(Hint::Cut));
    assert!((finding.since - unplugged).abs() < 100);

    // Plugged in again so soon that only a packet or two were lost. They are explained.
    world.engine.on_link(world.now, LinkInfo::default());
    world.net.faults.clear();
    world.run(20.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Healthy);
    assert!(snapshot.notes.is_empty(), "{:?}", snapshot.notes);
    assert_eq!(world.incidents.len(), 1);
}
