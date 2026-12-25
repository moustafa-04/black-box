//! The game's own packets, as the optional service reports them.

use blackbox_core::diagnosis::{FaultKind, Level, Note, Segment};
use blackbox_core::engine::State;
use blackbox_core::incident::Incident;
use blackbox_core::model::{Outcome, Role, Sample, Target};
use blackbox_core::moment::{Cause, Explanation};
use blackbox_core::pc::Load;
use blackbox_core::schedule::Mode;
use blackbox_core::sim::{targets, Fault, World, GAME, QUIET_GAME, UPSTREAM};
use blackbox_core::stream::Direction;
use blackbox_core::window::Shows;
use std::net::Ipv4Addr;

const CABLE: Segment = Segment::RouterProvider;

fn game(address: Ipv4Addr) -> Target {
    Target {
        id: 7,
        role: Role::Game,
        name: "game".to_owned(),
        address,
        via_ttl: None,
        answers_ping: true,
    }
}

/// A match on a server that never answers pings, two minutes after it began.
fn on_quiet_server(seed: u64) -> World {
    let mut world = World::new(seed, targets(false, false));
    let now = world.now;
    world.engine.set_mode(now, Mode::Match);
    world.load = Some(Load {
        cpu_pct: 40.0,
        ..Load::default()
    });
    world.run(60.0);
    world.play(Some(QUIET_GAME));
    world.run(120.0);
    world
}

/// The same on one that does.
fn on_server(seed: u64) -> World {
    let mut world = World::new(seed, targets(false, false));
    let now = world.now;
    world.engine.set_mode(now, Mode::Match);
    world.run(60.0);
    world.play(Some(GAME));
    world.run(8.0);
    world.measure(game(GAME), GAME, Shows::Everything);
    world.run(112.0);
    world
}

#[track_caller]
fn only_incident(world: &World) -> &Incident {
    assert_eq!(world.incidents.len(), 1, "{:#?}", world.incidents);
    world.incidents.values().next().unwrap()
}

fn felt(world: &mut World) -> Explanation {
    let at = world.now.wall;
    world.mark();
    world.run(35.0);
    world.moments[&at].verdict.clone().expect("a verdict")
}

fn stall(place: Segment) -> Cause {
    Cause::Line {
        kind: FaultKind::Stall,
        segments: vec![place],
        hint: None,
    }
}

// ---- "Find the current server from the game's own UDP traffic." -----------------------------

#[test]
fn the_server_is_found_and_the_match_is_noted() {
    let world = on_quiet_server(1);
    assert_eq!(world.approaches.len(), 1);
    assert_eq!(*world.approaches[0].ip(), QUIET_GAME);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Healthy, "{snapshot:#?}");
    let server = snapshot.server.unwrap();
    assert_eq!(*server.address.ip(), QUIET_GAME);
    assert!((60..=64).contains(&server.received), "{server:?}");
    assert!((60..=64).contains(&server.sent), "{server:?}");
    assert!(server.longest_gap_ms < 60, "{server:?}");
    // It began when the game did, not when the server was recognized.
    let current = world.matches.values().next().unwrap();
    assert_eq!(world.matches.len(), 1);
    let began = world.now.wall - 120_000;
    assert!((began..began + 200).contains(&current.start), "{current:?}");
    assert!(world.now.wall - current.end < 61_000, "{current:?}");
    assert!((110..=120).contains(&world.traffic.len()));
}

#[test]
fn the_end_of_the_match_is_when_the_server_was_last_heard() {
    let mut world = on_quiet_server(2);
    let end = world.now.wall;
    world.net.faults.push(Fault::Unplugged);
    world.run(7.0);
    let current = *world.matches.values().next().unwrap();
    assert!((end - 300..=end).contains(&current.end), "{current:?}");
    assert_eq!(world.engine.snapshot().server, None);

    // Whoever comes back to the same server soon goes on with the same match.
    world.net.faults.clear();
    world.run(120.0);
    assert_eq!(world.matches.len(), 1, "{:#?}", world.matches);
    assert_eq!(world.matches[&current.start].start, current.start);
    assert!(world.matches[&current.start].end > end + 60_000);

    // Another one means another match.
    world.play(Some(GAME));
    world.run(30.0);
    assert_eq!(world.matches.len(), 2, "{:#?}", world.matches);
    let latest = world.matches.values().last().unwrap();
    assert_eq!(*latest.server.ip(), GAME);
}

#[test]
fn closing_the_game_ends_everything_about_it() {
    let mut world = on_server(3);
    let measured = |world: &World| {
        let stations = world.engine.snapshot().stations;
        stations.iter().any(|s| s.target.role == Role::Game)
    };
    assert!(measured(&world));
    world.play(None);
    world.run(1.0);
    let snapshot = world.engine.snapshot();
    assert!(!measured(&world));
    assert_eq!(snapshot.server, None);
    let current = world.matches.values().next().unwrap();
    assert!(world.now.wall - current.end < 1_300, "{current:?}");
    world.run(60.0);
    assert_eq!(world.engine.snapshot().state, State::Healthy);
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

// ---- "If the server doesn't answer ping, don't call that lag." ------------------------------

#[test]
fn a_server_that_sends_but_does_not_answer_is_no_lag() {
    let mut world = on_quiet_server(4);
    world.measure(game(QUIET_GAME), QUIET_GAME, Shows::Everything);
    world.net.faults.push(Fault::IgnoresPing(Role::Game));
    world.run(300.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Healthy, "{snapshot:#?}");
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

#[test]
fn a_server_that_stops_answering_pings_but_goes_on_sending_is_no_lag() {
    let mut world = on_server(5);
    assert!(
        world
            .engine
            .snapshot()
            .stations
            .last()
            .unwrap()
            .figures
            .sent
            > 0
    );
    world.net.faults.push(Fault::IgnoresPing(Role::Game));
    world.run(120.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Healthy, "{snapshot:#?}");
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    assert!(snapshot
        .stations
        .iter()
        .any(|s| s.target.role == Role::Game && s.silent));
}

#[test]
fn the_last_device_before_the_server_only_tells_the_delay() {
    let mut world = on_quiet_server(6);
    world.measure(game(UPSTREAM), QUIET_GAME, Shows::Delay);
    // It often has better things to do than to answer.
    world.net.faults.push(Fault::SkipsPings(Role::Game, 0.6));
    world.run(180.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Healthy, "{snapshot:#?}");
    let hop = snapshot
        .stations
        .iter()
        .find(|s| s.target.role == Role::Game);
    assert!(hop.unwrap().stand_in, "{hop:#?}");
    let lost = |s: &Sample| s.target == 7 && matches!(s.outcome, Outcome::Lost(_));
    assert!(!world.samples.iter().any(lost), "its silence is no loss");

    // But if it gets slower, so does the way to the server.
    world.net.faults.push(Fault::Delay(Segment::Game, 90.0));
    world.run(40.0);
    let finding = world.engine.snapshot().finding.expect("a finding");
    assert_eq!(finding.segments, [Segment::Game], "{finding:#?}");
    assert_eq!(finding.kind, FaultKind::Delay);
}

// ---- "Long gaps or stalls in received traffic are evidence of real lag." --------------------

#[test]
fn a_server_that_stops_again_and_again_is_named() {
    let mut world = on_quiet_server(7);
    world.net.faults.push(Fault::ServerStalls(2_500, 400));
    world.run(40.0);
    let snapshot = world.engine.snapshot();
    let finding = snapshot.finding.expect("a finding");
    assert_eq!(finding.segments, [Segment::Game], "{finding:#?}");
    assert_eq!(finding.kind, FaultKind::Stall, "{finding:#?}");
    assert!(finding.level >= Level::Medium, "{finding:#?}");
    let stall = finding.stall_ms.unwrap();
    assert!((400..450).contains(&stall), "{stall}");
    let incident = only_incident(&world);
    assert_eq!(incident.stall_ms, Some(stall));
}

#[test]
fn a_whole_second_without_the_server_is_noted_even_once() {
    let mut world = on_quiet_server(8);
    world.net.faults.push(Fault::ServerStalls(1_000_000, 0));
    world.run(1.0);
    world.net.faults.clear();
    world.run_with(Fault::Cut(Segment::Game), 1.2);
    world.run(30.0);
    let incident = only_incident(&world);
    assert_eq!(incident.segments, [Segment::Game], "{incident:#?}");
    let stall = incident.stall_ms.unwrap();
    assert!((1_150..1_300).contains(&stall), "{stall}");
    let lasted = incident.end.unwrap() - incident.start;
    assert!(lasted < 2_500, "{incident:#?}");
}

#[test]
fn short_waits_alone_are_nothing() {
    let mut world = on_quiet_server(9);
    for _ in 0..4 {
        world.run_with(Fault::Cut(Segment::Game), 0.15);
        world.run(45.0);
    }
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

#[test]
fn a_game_that_hangs_is_not_the_servers_fault() {
    let mut world = on_quiet_server(10);
    world.net.faults.push(Fault::GameHangs(3_000, 500));
    world.run(60.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Healthy, "{snapshot:#?}");
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    let said = felt(&mut world);
    assert_eq!(said.cause, Cause::Pc, "{said:#?}");
    assert!(said.facts.send_gap_ms.unwrap() >= 450, "{said:#?}");
}

// ---- "Separate upload from download problems where the data allows." ------------------------

#[test]
fn the_direction_that_loses_packets_is_named() {
    let cases = [
        (Fault::LossUp(CABLE, 0.2), Some(Direction::Upload)),
        (Fault::LossDown(CABLE, 0.2), Some(Direction::Download)),
        (Fault::Loss(CABLE, 0.2), None),
    ];
    for (fault, wanted) in cases {
        for seed in 11..16 {
            let mut world = on_server(seed);
            world.run_with(fault, 60.0);
            world.run(40.0);
            let incident = only_incident(&world);
            assert_eq!(incident.kind, FaultKind::Loss, "{fault:?}");
            assert_eq!(incident.segments, [CABLE], "{fault:?}: {incident:#?}");
            assert_eq!(incident.direction, wanted, "{fault:?}: {incident:#?}");
        }
    }
}

#[test]
fn a_moment_tells_the_direction() {
    let mut world = on_server(17);
    world.run_with(Fault::LossUp(CABLE, 0.35), 15.0);
    let said = felt(&mut world);
    assert_eq!(said.facts.direction, Some(Direction::Upload), "{said:#?}");

    // Nothing gets through either way, so neither can be named.
    for seconds in [1.0, 1.5, 2.0] {
        let mut world = on_server(17);
        world.run_with(Fault::Cut(CABLE), seconds);
        world.run(1.0);
        let said = felt(&mut world);
        assert_eq!(said.facts.direction, None, "{seconds} s: {said:#?}");
    }
}

// ---- moments --------------------------------------------------------------------------------

#[test]
fn a_moment_with_an_even_stream_acquits_the_line() {
    let mut world = on_quiet_server(18);
    let said = felt(&mut world);
    assert_eq!(said.cause, Cause::Nothing);
    assert!(said.facts.receive_gap_ms.unwrap() < 60, "{said:#?}");
    assert!(said.facts.send_gap_ms.unwrap() < 60, "{said:#?}");
}

#[test]
fn a_short_stop_right_before_the_moment_is_named_but_not_sure() {
    let mut world = on_quiet_server(19);
    world.run_with(Fault::Cut(Segment::Game), 0.3);
    world.run(1.0);
    let said = felt(&mut world);
    assert_eq!(said.cause, stall(Segment::Game), "{said:#?}");
    assert_eq!(said.level, Level::Low, "{said:#?}");
    let gap = said.facts.receive_gap_ms.unwrap();
    assert!((300..350).contains(&gap), "{gap}");
}

#[test]
fn an_outage_between_two_pings_is_seen_by_the_stream() {
    // Pings to the internet go out twice per second, so this one often slips through.
    let mut world = on_quiet_server(20);
    world.run_with(Fault::Cut(Segment::Provider), 0.22);
    world.run(1.0);
    let said = felt(&mut world);
    let gap = said.facts.receive_gap_ms.unwrap();
    assert!(gap >= 220, "{said:#?}");
}

#[test]
fn the_stream_helps_even_where_pings_are_blocked() {
    let mut world = World::new(21, targets(false, false));
    world.net.faults.push(Fault::PingsBlocked);
    let now = world.now;
    world.engine.set_mode(now, Mode::Match);
    world.run(60.0);
    world.play(Some(QUIET_GAME));
    world.run(60.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::PingBlocked, "{snapshot:#?}");
    assert!(snapshot.server.is_some());
    world.net.faults.push(Fault::Cut(Segment::Game));
    world.run(0.8);
    world.net.faults.pop();
    world.run(1.0);
    let said = felt(&mut world);
    assert!(said.facts.receive_gap_ms.unwrap() >= 800, "{said:#?}");
    assert_eq!(said.cause, stall(Segment::Game), "{said:#?}");
}

// ---- around it ------------------------------------------------------------------------------

#[test]
fn sleep_is_no_gap_in_the_stream() {
    let mut world = on_quiet_server(22);
    world.sleep(600.0, true);
    world.run(60.0);
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    let gaps = world.traffic.iter().map(|s| s.receive_gap_ms).max();
    assert!(gaps.unwrap() < 200, "{gaps:?}");
}

#[test]
fn packets_that_were_not_reported_are_no_gap() {
    let mut world = on_quiet_server(23);
    world.net.faults.push(Fault::Cut(Segment::Game));
    world.run(3.0);
    world.net.faults.pop();
    world.engine.on_missed_packets();
    world.run(30.0);
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

#[test]
fn a_dead_line_is_blamed_where_it_is_dead() {
    for (place, seed) in [
        (Segment::PcRouter, 24),
        (CABLE, 25),
        (Segment::Provider, 26),
    ] {
        let mut world = on_quiet_server(seed);
        world.run_with(Fault::Cut(place), 3.0);
        world.run(30.0);
        let incident = only_incident(&world);
        assert_eq!(incident.segments, [place], "{incident:#?}");
        assert_eq!(incident.kind, FaultKind::Outage, "{incident:#?}");
        assert!(incident.stall_ms.unwrap() >= 3_000, "{incident:#?}");
    }
}

#[test]
fn a_note_says_that_the_server_neglects_pings() {
    let mut world = on_server(27);
    world.net.faults.push(Fault::SkipsPings(Role::Game, 0.5));
    world.run(120.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Healthy, "{snapshot:#?}");
    let neglects = |n: &Note| matches!(n, Note::NeglectsPing { .. });
    assert!(snapshot.notes.iter().any(neglects), "{snapshot:#?}");
}
