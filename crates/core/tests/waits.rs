//! "Long gaps or stalls in received traffic are evidence of real lag." Those that nobody marked are
//! written down as well, if the pings around them show where they come from.

use blackbox_core::diagnosis::{FaultKind, Level, Segment};
use blackbox_core::engine::State;
use blackbox_core::incident::Incident;
use blackbox_core::pc::Load;
use blackbox_core::schedule::Mode;
use blackbox_core::sim::{targets, Fault, World, GAME};

/// A match that has been on for two minutes, with the service that listens.
fn playing(seed: u64) -> World {
    let mut world = World::new(seed, targets(false, true));
    world.net.stray_loss = 0.0;
    world.engine.set_mode(world.now, Mode::Match);
    world.play(Some(GAME));
    world.run(120.0);
    world
}

fn incidents(world: &World) -> Vec<&Incident> {
    world.incidents.values().collect()
}

#[test]
fn a_short_cut_is_written_down_though_nobody_marked_it() {
    for (place, seed) in [
        (Segment::PcRouter, 1),
        (Segment::RouterProvider, 2),
        (Segment::Provider, 3),
    ] {
        let mut world = playing(seed);
        let cut = world.now.wall;
        world.run_with(Fault::Cut(place), 0.3);
        world.run(8.0);
        assert!(world.incidents.is_empty(), "it is too early to say");
        world.run(60.0);
        let noted = incidents(&world);
        assert_eq!(noted.len(), 1, "{noted:#?}");
        let noted = noted[0];
        assert_eq!(noted.kind, FaultKind::Stall);
        assert!(noted.segments.contains(&place), "{noted:#?}");
        assert!((300..450).contains(&noted.stall_ms.unwrap()), "{noted:#?}");
        assert!((noted.start - cut).abs() < 300, "{noted:#?}");
        let end = noted.end.unwrap();
        assert_eq!(end - noted.start, i64::from(noted.stall_ms.unwrap()));
        // The window has nothing to say about something that short.
        assert_eq!(world.engine.snapshot().state, State::Healthy);
    }
}

#[test]
fn a_server_that_is_silent_by_itself_is_no_fault() {
    let mut world = playing(4);
    for _ in 0..5 {
        world.run_with(Fault::ServerStalls(1_000, 300), 0.9);
        world.run(40.0);
    }
    let longest = world.traffic.iter().map(|s| s.receive_gap_ms).max();
    assert!(longest >= Some(290), "{longest:?}");
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

#[test]
fn a_game_that_hangs_is_no_fault_of_the_line() {
    let mut world = playing(5);
    world.run_with(Fault::GameHangs(1_000, 600), 0.9);
    world.run(60.0);
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

#[test]
fn cuts_in_quick_succession_are_one() {
    let mut world = playing(6);
    let first = world.now.wall;
    for length in [0.25, 0.3] {
        world.run_with(Fault::Cut(Segment::Provider), length);
        world.run(6.0);
    }
    world.run(60.0);
    let noted = incidents(&world);
    assert_eq!(noted.len(), 1, "{noted:#?}");
    assert!((noted[0].start - first).abs() < 300);
    let length = noted[0].end.unwrap() - noted[0].start;
    assert!((6_000..7_000).contains(&length), "{noted:#?}");
    // It says how long the longest one was.
    assert!((280..450).contains(&noted[0].stall_ms.unwrap()));
}

#[test]
fn a_fault_that_was_noticed_anyway_is_not_written_down_twice() {
    for seconds in [1.0, 3.0, 15.0] {
        for seed in 7..15 {
            let mut world = playing(seed);
            world.run_with(Fault::Cut(Segment::RouterProvider), seconds);
            world.run(60.0);
            let noted = incidents(&world);
            assert_eq!(noted.len(), 1, "{seconds} s: {noted:#?}");
            assert_eq!(noted[0].segments, [Segment::RouterProvider]);
        }
    }
    // Neither if it goes on, or comes and goes.
    let mut world = playing(16);
    world.run_with(Fault::Loss(Segment::Provider, 0.3), 120.0);
    world.run(60.0);
    assert_eq!(world.incidents.len(), 1, "{:#?}", world.incidents);
}

#[test]
fn what_is_waiting_to_be_looked_at_is_not_lost_when_the_game_ends() {
    let mut world = playing(17);
    world.run_with(Fault::Cut(Segment::PcRouter), 0.4);
    world.run(3.0);
    world.play(None);
    world.run(1.0);
    assert_eq!(world.incidents.len(), 1, "{:#?}", world.incidents);
}

#[test]
fn a_busy_pc_is_not_blamed_on_the_line() {
    let mut world = playing(18);
    world.load = Some(Load {
        cpu_pct: 100.0,
        ..Load::default()
    });
    world.run(10.0);
    world.run_with(Fault::Cut(Segment::RouterProvider), 0.25);
    world.run(60.0);
    let sure = |i: &&Incident| i.level > Level::Low;
    let blamed = incidents(&world).into_iter().filter(sure).count();
    assert_eq!(blamed, 0, "{:#?}", world.incidents);
}

#[test]
fn without_the_service_nothing_is_made_up() {
    let mut world = World::new(19, targets(false, false));
    world.engine.set_mode(world.now, Mode::Match);
    world.run(120.0);
    world.run_with(Fault::Cut(Segment::Provider), 0.3);
    world.run(60.0);
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}
