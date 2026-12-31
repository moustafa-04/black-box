//! Faults that move from one place to another without a healthy moment in between, and how steady
//! the user is told about a fault that stays.

use lagsight_core::diagnosis::{Level, Segment};
use lagsight_core::engine::State;
use lagsight_core::model::{LinkInfo, LinkState, Medium};
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, World};
use lagsight_core::text::headline;

const PLACES: [Segment; 3] = [
    Segment::PcRouter,
    Segment::RouterProvider,
    Segment::Provider,
];

fn healthy(seed: u64, mode: Mode) -> World {
    let mut world = World::new(seed, targets(false, true));
    world.engine.set_mode(world.now, mode);
    world.run(90.0);
    world
}

/// Seconds until the window names `place`.
fn time_to_name(world: &mut World, place: Segment, limit: f64) -> f64 {
    let mut seconds = 0.0;
    while seconds < limit {
        world.run(0.5);
        seconds += 0.5;
        if let Some(finding) = world.engine.snapshot().finding {
            if finding.segments == [place] && finding.level >= Level::Medium {
                return seconds;
            }
        }
    }
    panic!(
        "{place:?} is not named after {limit} s: {:#?}",
        world.engine.snapshot().finding
    );
}

fn places(world: &World) -> Vec<Vec<Segment>> {
    let incidents = world.incidents.values();
    incidents.map(|i| i.segments.clone()).collect()
}

/// While it starts, a router answers pings long before its own connection is up.
#[test]
fn a_router_that_restarts_is_blamed_only_until_it_answers() {
    for (mode, limit) in [(Mode::Normal, 15.0), (Mode::Match, 5.0)] {
        for seed in 0..8 {
            let mut world = healthy(seed, mode);
            let off = world.now.wall;
            world.run_with(Fault::Cut(Segment::PcRouter), 40.0);
            let on = world.now.wall;
            world.net.faults.push(Fault::Cut(Segment::RouterProvider));
            time_to_name(&mut world, Segment::RouterProvider, limit);
            world.run(30.0);
            world.net.faults.clear();
            world.run(30.0);
            assert_eq!(world.engine.snapshot().state, State::Healthy);

            assert_eq!(
                places(&world),
                [vec![Segment::PcRouter], vec![Segment::RouterProvider]],
                "{mode:?}, seed {seed}"
            );
            let [first, second] = [0, 1].map(|i| world.incidents.values().nth(i).unwrap());
            let near = |a: i64, b: i64| (a - b).abs() <= 1_200;
            assert!(near(first.start, off), "{first:#?}");
            assert!(near(first.end.unwrap(), on), "{first:#?}");
            assert!(near(second.start, on), "{second:#?}");
            assert!(first.end.unwrap() <= second.start);
        }
    }
}

#[test]
fn a_fault_that_moves_is_noticed_within_seconds() {
    let cut: fn(Segment) -> Fault = Fault::Cut;
    let slow: fn(Segment) -> Fault = |place| Fault::Delay(place, 90.0);
    let kinds = [(cut, cut), (slow, slow), (slow, cut), (cut, slow)];
    // One ping per second takes longer to tell the two apart, and now and then it cannot.
    for (mode, limit, exceptions) in [(Mode::Normal, 25.0, 4), (Mode::Match, 6.0, 0)] {
        let mut recorded_otherwise = Vec::new();
        for (before, after) in kinds {
            for from in PLACES {
                for to in PLACES.into_iter().filter(|to| *to != from) {
                    for seed in 0..4 {
                        let mut world = healthy(seed, mode);
                        world.run_with(before(from), 20.0);
                        world.net.faults.push(after(to));
                        time_to_name(&mut world, to, limit);
                        world.run(10.0);
                        let recorded = places(&world);
                        assert_eq!(recorded.last(), Some(&vec![to]));
                        if recorded != [vec![from], vec![to]] {
                            recorded_otherwise.push((from, to, seed, recorded));
                        }
                    }
                }
            }
        }
        assert!(
            recorded_otherwise.len() <= exceptions,
            "{mode:?}: {recorded_otherwise:#?}"
        );
    }
}

#[test]
fn a_pulled_cable_does_not_hide_what_comes_after_it() {
    let link = |state| LinkInfo {
        state,
        medium: Medium::Ethernet,
        gateway: None,
        speed_mbps: None,
        network: None,
    };
    let mut world = healthy(3, Mode::Match);
    world.net.faults = vec![Fault::Cut(Segment::PcRouter)];
    world.engine.on_link(world.now, link(LinkState::Down));
    world.run(20.0);
    assert_eq!(world.engine.snapshot().state, State::Disconnected);

    // Back in the socket, but now the long cable is loose.
    world.net.faults = vec![Fault::Cut(Segment::RouterProvider)];
    world.engine.on_link(world.now, link(LinkState::Up));
    time_to_name(&mut world, Segment::RouterProvider, 5.0);
    // The log waits until the new place is beyond doubt.
    world.run(1.0);
    assert_eq!(
        places(&world),
        [vec![Segment::PcRouter], vec![Segment::RouterProvider]]
    );
}

#[test]
fn pulling_the_cable_is_a_fault_of_its_own() {
    let mut world = healthy(4, Mode::Match);
    world.net.faults = vec![Fault::Cut(Segment::Provider)];
    world.run(20.0);
    world.engine.on_link(
        world.now,
        LinkInfo {
            state: LinkState::Down,
            ..LinkInfo::default()
        },
    );
    world.net.faults = vec![Fault::Cut(Segment::PcRouter)];
    world.run(5.0);
    assert_eq!(world.engine.snapshot().state, State::Disconnected);
    assert_eq!(
        places(&world),
        [vec![Segment::Provider], vec![Segment::PcRouter]]
    );
}

/// Packets that get lost now and then change the odds with every second. The sentence must not.
#[test]
fn the_sentence_stays_steady_while_a_fault_lasts() {
    for mode in [Mode::Normal, Mode::Match] {
        let (mut minutes, mut changes, mut wrong) = (0, 0, 0);
        for seed in 0..12 {
            for place in PLACES {
                let mut world = healthy(seed, mode);
                world.net.faults.push(Fault::Loss(place, 0.25));
                let mut said = headline(&world.engine.snapshot()).title;
                minutes += 1;
                for _ in 0..60 {
                    world.run(1.0);
                    let snapshot = world.engine.snapshot();
                    let title = headline(&snapshot).title;
                    changes += u32::from(title != said);
                    said = title;
                    wrong += u32::from(
                        snapshot
                            .finding
                            .is_some_and(|f| f.level == Level::High && f.segments != [place]),
                    );
                }
            }
        }
        // On the way to a verdict it passes two or three stages.
        let average = f64::from(changes) / f64::from(minutes);
        assert!(average <= 4.0, "{mode:?}: {average:.1} changes per minute");
        let share = f64::from(wrong) / f64::from(minutes * 60);
        assert!(share <= 0.01, "{mode:?}: sure and wrong for {share:.3}");
    }
}
