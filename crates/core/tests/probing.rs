//! What is sent, how often, and what is recorded about it.

use blackbox_core::model::{Outcome, Role};
use blackbox_core::schedule::{Mode, LARGE_PAYLOAD};
use blackbox_core::sim::{targets, Fault, World, SERVER_A};
use std::collections::BTreeMap;

fn sends_per_second(world: &World, from: i64, seconds: f64) -> BTreeMap<Role, f64> {
    let mut counts: BTreeMap<Role, f64> = BTreeMap::new();
    let all = targets(false, true);
    for (_, request) in world.sent.iter().filter(|s| s.0 >= from) {
        let target = all.iter().find(|t| t.address == request.address).unwrap();
        // There are two comparison servers.
        let share = if target.role == Role::Internet {
            0.5
        } else {
            1.0
        };
        *counts.entry(target.role).or_default() += share / seconds;
    }
    counts
}

#[test]
fn normal_mode_probes_every_target_once_per_second() {
    let mut world = World::new(1, targets(false, true));
    let from = world.now.mono;
    world.run(100.0);
    for (role, rate) in sends_per_second(&world, from, 100.0) {
        assert!((rate - 1.0).abs() <= 0.02, "{role:?} {rate}");
    }
}

#[test]
fn match_mode_probes_the_near_path_four_times_and_the_internet_twice() {
    let mut world = World::new(2, targets(false, true));
    world.run(30.0);
    let now = world.now;
    world.engine.set_mode(now, Mode::Match);
    world.run(100.0);
    let rates = sends_per_second(&world, now.mono, 100.0);
    for (role, wanted) in [
        (Role::Router, 4.0),
        (Role::Provider, 4.0),
        (Role::Internet, 2.0),
        (Role::Game, 2.0),
    ] {
        assert!((rates[&role] - wanted).abs() <= 0.05, "{role:?} {rates:?}");
    }
    // And back to normal when the match is over.
    let now = world.now;
    world.engine.set_mode(now, Mode::Normal);
    world.run(100.0);
    let rates = sends_per_second(&world, now.mono, 100.0);
    assert!((rates[&Role::Router] - 1.0).abs() <= 0.05, "{rates:?}");
}

#[test]
fn dns_is_checked_every_thirty_seconds() {
    let mut world = World::new(3, targets(false, false));
    world.run(300.0);
    let steps: Vec<i64> = world.lookups.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(steps.len() >= 8);
    assert!(
        steps.iter().all(|s| (29_000..=31_100).contains(s)),
        "{steps:?}"
    );
}

#[test]
fn waiting_for_one_target_does_not_hold_up_the_others() {
    let mut world = World::new(4, targets(false, true));
    world.run(30.0);
    world.net.faults.push(Fault::ServerDown(SERVER_A));
    let from = world.now.mono;
    world.run(60.0);
    for (role, rate) in sends_per_second(&world, from, 60.0) {
        assert!((rate - 1.0).abs() <= 0.04, "{role:?} {rate}");
    }
}

#[test]
fn one_probe_in_five_is_long() {
    let mut world = World::new(5, targets(false, false));
    world.run(200.0);
    let long = world.sent.iter().filter(|s| s.1.payload == LARGE_PAYLOAD);
    let share = long.count() as f64 / world.sent.len() as f64;
    assert!((share - 0.2).abs() < 0.01, "{share}");
}

#[test]
fn latency_jitter_and_loss_match_the_network() {
    let mut world = World::new(6, targets(false, false));
    world.net.stray_loss = 0.0;
    world.net.faults.push(Fault::Loss(
        blackbox_core::diagnosis::Segment::Provider,
        0.25,
    ));
    // Average many minutes, because one minute holds only sixty packets.
    let (mut sent, mut lost) = (0, 0);
    for _ in 0..30 {
        world.run(60.0);
        let snapshot = world.engine.snapshot();
        let station = |a| snapshot.stations.iter().find(|s| s.target.address == a);
        let far = station(SERVER_A).unwrap().figures;
        sent += far.sent;
        lost += far.lost;
        let median = f64::from(far.median_us.unwrap()) / 1000.0;
        assert!((40.0..42.0).contains(&median), "{median} ms");
        let jitter = f64::from(far.jitter_us.unwrap()) / 1000.0;
        assert!((0.3..2.5).contains(&jitter), "{jitter} ms");
    }
    let share = f64::from(lost) / f64::from(sent);
    assert!((share - 0.25).abs() < 0.03, "{share}");
}

#[test]
fn every_probe_ends_up_in_storage_exactly_once() {
    let mut world = World::new(7, targets(false, true));
    world.run(120.0);
    world.run_with(
        Fault::Loss(blackbox_core::diagnosis::Segment::PcRouter, 0.3),
        60.0,
    );
    world.run(5.0);
    let finished = world
        .sent
        .iter()
        .filter(|s| s.0 < world.now.mono - 2_000)
        .count();
    let stored = world.samples.iter().filter(|s| s.target != 1).count();
    assert!(stored >= finished && stored <= world.sent.len());
    let mut keys: Vec<_> = world.samples.iter().map(|s| (s.ts, s.target)).collect();
    keys.sort_unstable();
    let before = keys.len();
    keys.dedup();
    assert_eq!(before, keys.len());
    assert!(world
        .samples
        .iter()
        .any(|s| matches!(s.outcome, Outcome::Lost(_))));
}
