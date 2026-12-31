//! Devices that answer only so many pings a second, which shows only while a game runs.

use lagsight_core::diagnosis::Segment;
use lagsight_core::engine::State;
use lagsight_core::model::Role;
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, World, PROVIDER, ROUTER};

const DEVICES: [Role; 3] = [Role::Router, Role::Middle, Role::Provider];

/// Ten quiet minutes on a line whose devices answer only so many pings a second, then a game.
fn game_with(limited: &[Role], each_second: f64, seed: u64) -> World {
    let mut world = World::new(seed, targets(true, true));
    let limits = limited
        .iter()
        .map(|role| Fault::LimitsPings(*role, each_second));
    world.net.faults.extend(limits);
    world.run(600.0);
    world.engine.set_mode(world.now, Mode::Match);
    world
}

fn sent_lately(world: &World, address: std::net::Ipv4Addr) -> usize {
    let since = world.now.mono - 10_000;
    let sent = world.sent.iter();
    sent.filter(|(at, request)| *at > since && request.address == address)
        .count()
}

#[test]
fn devices_that_limit_pings_are_no_fault_when_a_game_starts() {
    for limited in [&DEVICES[..1], &DEVICES[1..], &DEVICES] {
        for each_second in [1.2, 2.0, 3.0] {
            for seed in 0..3 {
                let mut world = game_with(limited, each_second, seed);
                for second in 0..300 {
                    world.run(1.0);
                    let state = world.engine.snapshot().state;
                    let about = format!("{limited:?} {each_second}/s, seed {seed}, {second} s");
                    assert_eq!(state, State::Healthy, "{about}");
                }
                assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
            }
        }
    }
}

#[test]
fn only_those_with_a_limit_are_asked_less_often() {
    let mut world = game_with(&[Role::Router], 2.0, 5);
    world.run(60.0);
    assert!(sent_lately(&world, ROUTER) <= 11);
    assert!(sent_lately(&world, PROVIDER) >= 38);
    // The next match finds that out by itself.
    world.engine.set_mode(world.now, Mode::Normal);
    world.run(60.0);
    world.engine.set_mode(world.now, Mode::Match);
    world.run(21.0);
    assert!(sent_lately(&world, ROUTER) <= 11);
    assert!(sent_lately(&world, PROVIDER) >= 38);
}

#[test]
fn a_limit_hides_no_real_fault() {
    for (place, seed) in [(Segment::MiddleProvider, 1), (Segment::PcRouter, 2)] {
        let mut world = game_with(&DEVICES, 2.0, seed);
        world.run(60.0);
        world.net.faults.push(Fault::Loss(place, 0.2));
        world.run(60.0);
        let snapshot = world.engine.snapshot();
        assert_eq!(snapshot.state, State::Problem, "{snapshot:#?}");
        assert_eq!(snapshot.finding.unwrap().segments, [place]);
    }
}

#[test]
fn a_weak_cable_is_not_taken_for_a_limit() {
    let mut mistaken = 0;
    for seed in 0..40 {
        let mut world = game_with(&[], 1.0, seed);
        world.net.faults.push(Fault::Loss(Segment::PcRouter, 0.25));
        world.run(20.0);
        let state = world.engine.snapshot().state;
        assert_eq!(state, State::Problem, "seed {seed}");
        world.run(60.0);
        mistaken += u32::from(sent_lately(&world, ROUTER) < 38);
        let finding = world.engine.snapshot().finding.unwrap();
        assert_eq!(finding.segments, [Segment::PcRouter], "seed {seed}");
    }
    // The place is right even then, but fewer pings mean slower verdicts.
    assert!(mistaken <= 4, "{mistaken} of 40");
}
