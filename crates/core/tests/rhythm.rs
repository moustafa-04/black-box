//! Lines with a beat of their own. Something that happens once a second meets every ping to one
//! server and none to another one, if the pings keep time as well. That is no fault of a place.

use lagsight_core::baseline::Minute;
use lagsight_core::diagnosis::{FaultKind, Level, Segment};
use lagsight_core::engine::State;
use lagsight_core::incident::Incident;
use lagsight_core::model::{Role, Target};
use lagsight_core::moment::Cause;
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, World, QUIET_GAME, UPSTREAM};
use lagsight_core::window::Shows;

/// Everything is kept back for 30 ms about once a second, all day long.
const BEAT: Fault = Fault::Holds(Segment::Provider, 1_002.0, 30.0);

/// In a match whose server answers no pings. A router on the way there does.
fn in_a_match(seed: u64) -> World {
    let mut world = World::new(seed, targets(false, false));
    world.net.nearest_ms = 5.0;
    world.engine.set_mode(world.now, Mode::Match);
    world.play(Some(QUIET_GAME));
    world.run(20.0);
    let neighbour = Target {
        id: 7,
        role: Role::Game,
        name: "game".into(),
        address: UPSTREAM,
        via_ttl: None,
        answers_ping: true,
    };
    world.measure(neighbour, QUIET_GAME, Shows::Delay);
    // How fast it usually is, is known from other matches.
    world.engine.seed_baseline(7, [Minute::steady(66_000); 600]);
    world.run(60.0);
    world
}

fn told(world: &World) -> Vec<String> {
    let incidents = world.incidents.values();
    incidents
        .map(|i| {
            let lasted = (i.end.unwrap_or(world.now.wall) - i.start) / 1_000;
            format!("{:?} {:?} {:?} {lasted} s", i.kind, i.segments, i.level)
        })
        .collect()
}

#[test]
fn a_beat_of_the_line_is_not_taken_for_a_fault() {
    for seed in 0..8 {
        let mut world = in_a_match(seed);
        world.net.faults = vec![BEAT];
        world.run(1_800.0);
        assert!(world.incidents.is_empty(), "{seed}: {:#?}", told(&world));

        // The same while nobody plays.
        let mut world = World::new(seed, targets(false, false));
        world.net.nearest_ms = 5.0;
        world.run(60.0);
        world.net.faults = vec![BEAT];
        world.run(3_600.0);
        assert!(world.incidents.is_empty(), "{seed}: {:#?}", told(&world));
    }
}

#[test]
fn a_router_that_is_busy_at_times_does_not_slow_down_the_game() {
    for seed in 0..8 {
        let mut world = in_a_match(seed);
        world.net.faults = vec![Fault::BusyAtTimes(Role::Game, 15_000.0, 900.0, 140.0)];
        world.run(1_800.0);
        assert!(world.incidents.is_empty(), "{seed}: {:#?}", told(&world));
    }
}

#[test]
fn a_router_that_is_busy_at_times_is_not_what_was_felt() {
    for seed in 0..8 {
        let mut world = in_a_match(seed);
        world.net.faults = vec![Fault::BusyAtTimes(Role::Game, 15_000.0, 900.0, 140.0)];
        world.run(100.0);
        let answers = world.samples.iter().filter(|s| s.target == 7);
        let slowest = answers.filter_map(|s| s.outcome.rtt_us()).max();
        assert!(slowest > Some(180_000), "{seed}: {slowest:?}");
        world.mark();
        world.run(40.0);
        let verdict = world
            .moments
            .values()
            .next()
            .unwrap()
            .verdict
            .clone()
            .unwrap();
        assert_eq!(verdict.cause, Cause::Nothing, "{seed}: {verdict:#?}");
        // Nor is it said that the ping went up.
        let peak = verdict.facts.worst_ms.unwrap() - verdict.facts.usual_ms.unwrap();
        assert!(peak < 20.0, "{seed}: {verdict:#?}");
    }
}

#[test]
fn a_slower_way_to_the_game_is_still_told_by_its_neighbour() {
    for (seed, extra) in [(1, 35.0), (2, 60.0), (3, 120.0)] {
        let mut world = in_a_match(seed);
        world.net.faults = vec![BEAT, Fault::Delay(Segment::Game, extra)];
        world.run(20.0);
        let now = world.engine.snapshot();
        assert_eq!(now.state, State::Problem, "{extra}: {:#?}", now.finding);
        world.run(580.0);
        world.net.faults = vec![BEAT];
        world.run(60.0);
        // The neighbour itself may have become slower, however long that lasts.
        let wanted = |i: &Incident| {
            i.kind == FaultKind::Delay
                && i.segments == [Segment::Game]
                && i.level == Level::Medium
                && (590_000..=601_000).contains(&(i.end.unwrap() - i.start))
        };
        let all: Vec<&Incident> = world.incidents.values().collect();
        assert!(all.len() == 1 && wanted(all[0]), "{:#?}", told(&world));
    }
}
