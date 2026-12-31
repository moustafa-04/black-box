//! One test (or more) for every diagnosis rule in the brief. The names say which rule.

use lagsight_core::diagnosis::{FaultKind, Hint, Level, Note, Segment};
use lagsight_core::engine::{Snapshot, State};
use lagsight_core::incident::Incident;
use lagsight_core::model::Role;
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, World, SERVER_A, SERVER_B};
use lagsight_core::web::Answer;

/// Two healthy minutes, then `fault` for `seconds`.
fn after(fault: Fault, seconds: f64) -> World {
    let mut world = World::new(7, targets(false, true));
    world.run(120.0);
    assert_eq!(world.engine.snapshot().state, State::Healthy);
    world.net.faults.push(fault);
    world.run(seconds);
    world
}

#[track_caller]
fn expect(world: &World, segment: Segment, level: Level) -> Snapshot {
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Problem, "{snapshot:#?}");
    let finding = snapshot.finding.as_ref().expect("a finding");
    assert_eq!(finding.segments, vec![segment], "{finding:#?}");
    assert!(finding.level >= level, "{finding:#?}");
    snapshot
}

#[track_caller]
fn only_incident(world: &World) -> &Incident {
    assert_eq!(world.incidents.len(), 1, "{:#?}", world.incidents);
    world.incidents.values().next().unwrap()
}

// ---- "Router bad: problem between the PC and the router." ---------------------------------

#[test]
fn router_bad_means_the_problem_is_between_pc_and_router() {
    let world = after(Fault::Cut(Segment::PcRouter), 10.0);
    let snapshot = expect(&world, Segment::PcRouter, Level::High);
    assert_eq!(snapshot.finding.unwrap().kind, FaultKind::Outage);

    let world = after(Fault::Loss(Segment::PcRouter, 0.2), 60.0);
    let snapshot = expect(&world, Segment::PcRouter, Level::Medium);
    assert_eq!(snapshot.finding.unwrap().kind, FaultKind::Loss);

    let world = after(Fault::Delay(Segment::PcRouter, 60.0), 30.0);
    let snapshot = expect(&world, Segment::PcRouter, Level::High);
    assert_eq!(snapshot.finding.unwrap().kind, FaultKind::Delay);
}

// ---- "Router fine, MikroTik and beyond bad: cable or intermediate router." ------------------

#[test]
fn router_fine_and_the_rest_bad_means_cable_or_intermediate_router() {
    let world = after(Fault::Cut(Segment::RouterProvider), 10.0);
    let snapshot = expect(&world, Segment::RouterProvider, Level::High);
    assert_eq!(snapshot.finding.unwrap().hint, Some(Hint::Cut));

    let world = after(Fault::Loss(Segment::RouterProvider, 0.15), 60.0);
    let snapshot = expect(&world, Segment::RouterProvider, Level::Medium);
    let finding = snapshot.finding.unwrap();
    assert_eq!(finding.kind, FaultKind::Loss);
    assert_eq!(finding.hint, Some(Hint::WeakLink));
}

#[test]
fn a_visible_intermediate_router_separates_it_from_the_cable() {
    for (segment, seed) in [(Segment::RouterMiddle, 3), (Segment::MiddleProvider, 4)] {
        let mut world = World::new(seed, targets(true, false));
        world.run(120.0);
        world.net.faults.push(Fault::Cut(segment));
        world.run(10.0);
        expect(&world, segment, Level::High);
    }
}

// ---- "Router and MikroTik fine, internet bad: the provider." --------------------------------

#[test]
fn router_and_provider_fine_but_internet_bad_means_the_provider() {
    let world = after(Fault::Cut(Segment::Provider), 10.0);
    let snapshot = expect(&world, Segment::Provider, Level::High);
    assert_eq!(snapshot.finding.unwrap().kind, FaultKind::Outage);

    let world = after(Fault::Loss(Segment::Provider, 0.15), 60.0);
    expect(&world, Segment::Provider, Level::Medium);

    let world = after(Fault::Delay(Segment::Provider, 90.0), 30.0);
    let snapshot = expect(&world, Segment::Provider, Level::High);
    let finding = snapshot.finding.unwrap();
    assert_eq!(finding.kind, FaultKind::Delay);
    assert_eq!(finding.hint, Some(Hint::Congestion));
}

#[test]
fn one_public_server_in_trouble_is_not_the_providers_fault() {
    for server in [SERVER_A, SERVER_B] {
        let world = after(Fault::ServerDown(server), 60.0);
        let snapshot = world.engine.snapshot();
        assert_eq!(snapshot.state, State::Healthy, "{snapshot:#?}");
        assert!(matches!(snapshot.notes[..], [Note::DestinationOnly { .. }]));
        assert!(world.incidents.is_empty());
    }
}

#[test]
fn a_public_server_that_neglects_pings_hides_no_fault_and_moves_none() {
    let places = [Segment::RouterProvider, Segment::Provider, Segment::Game];
    for share in [0.03, 0.1, 1.0] {
        for (n, server) in [SERVER_A, SERVER_B].into_iter().enumerate() {
            for place in places {
                let mut world = World::new(20 + n as u64, targets(false, true));
                world.engine.set_mode(world.now, Mode::Match);
                world.net.faults.push(Fault::ServerSkips(server, share));
                world.run(200.0);
                assert!(
                    world.incidents.is_empty(),
                    "{share}: {:#?}",
                    world.incidents
                );
                world.run_with(Fault::Loss(place, 0.2), 60.0);
                expect(&world, place, Level::Medium);
                world.run(30.0);
                let incident = only_incident(&world);
                assert_eq!(incident.segments, [place], "{share}: {incident:#?}");
                assert!(incident.level >= Level::Medium, "{share}: {incident:#?}");
            }
        }
    }
}

// ---- "Everything fine except the game: game server or its route." ---------------------------

#[test]
fn everything_fine_except_the_game_means_the_game_server_or_its_route() {
    let world = after(Fault::Cut(Segment::Game), 20.0);
    expect(&world, Segment::Game, Level::High);

    let world = after(Fault::Loss(Segment::Game, 0.25), 60.0);
    expect(&world, Segment::Game, Level::Medium);
}

#[test]
fn a_game_server_that_never_answers_pings_is_not_lag() {
    let mut world = World::new(9, targets(false, true));
    world.net.faults.push(Fault::IgnoresPing(Role::Game));
    world.run(120.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Healthy, "{snapshot:#?}");
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

// ---- "If a middle hop doesn't reply but later hops are healthy, it is ignoring ping." -------

#[test]
fn a_silent_hop_with_healthy_later_hops_is_ignoring_ping() {
    for role in [Role::Router, Role::Middle, Role::Provider] {
        let mut world = World::new(11, targets(true, true));
        world.run(60.0);
        world.net.faults.push(Fault::IgnoresPing(role));
        world.run(120.0);
        let snapshot = world.engine.snapshot();
        assert_eq!(snapshot.state, State::Healthy, "{role:?} {snapshot:#?}");
        assert!(
            matches!(snapshot.notes[..], [Note::IgnoresPing { .. }]),
            "{role:?} {:#?}",
            snapshot.notes
        );
        assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    }
}

#[test]
fn a_hop_that_is_silent_from_the_start_is_never_said_to_skip_pings() {
    let mut world = World::new(12, targets(false, false));
    world.net.faults.push(Fault::IgnoresPing(Role::Provider));
    for _ in 0..60 {
        world.run(0.5);
        let notes = world.engine.snapshot().notes;
        assert!(
            matches!(notes[..], [] | [Note::IgnoresPing { .. }]),
            "{notes:#?}"
        );
    }
}

#[test]
fn a_hop_that_only_neglects_pings_is_not_a_fault_either() {
    for fault in [
        Fault::SkipsPings(Role::Router, 0.4),
        Fault::AnswersLate(Role::Router, 80.0),
        Fault::SkipsPings(Role::Provider, 0.6),
    ] {
        let world = after(fault, 120.0);
        let snapshot = world.engine.snapshot();
        assert_eq!(snapshot.state, State::Healthy, "{fault:?} {snapshot:#?}");
        assert!(
            matches!(snapshot.notes[..], [Note::NeglectsPing { .. }]),
            "{fault:?} {:#?}",
            snapshot.notes
        );
        assert!(
            world.incidents.is_empty(),
            "{fault:?} {:#?}",
            world.incidents
        );
    }
}

#[test]
fn a_fault_next_to_a_silent_hop_is_reported_without_guessing_the_side() {
    let mut world = World::new(5, targets(false, false));
    world.net.faults.push(Fault::IgnoresPing(Role::Provider));
    world.run(120.0);
    world.net.faults.push(Fault::Cut(Segment::Provider));
    world.run(10.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Problem);
    let finding = snapshot.finding.unwrap();
    assert_eq!(
        finding.segments,
        vec![Segment::RouterProvider, Segment::Provider]
    );
    assert_eq!(finding.level, Level::Low);
}

// ---- "Never conclude from a single packet." -------------------------------------------------

#[test]
fn a_single_lost_packet_never_leads_to_a_conclusion() {
    let mut world = World::new(13, targets(false, true));
    world.net.stray_loss = 0.0;
    world.run(120.0);
    for _ in 0..30 {
        // Long enough for exactly one packet of one target, whichever comes next.
        world.run_with(Fault::Cut(Segment::PcRouter), 0.15);
        for _ in 0..40 {
            world.run(0.5);
            let state = world.engine.snapshot().state;
            assert_eq!(state, State::Healthy);
        }
    }
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    let lost = world
        .samples
        .iter()
        .filter(|s| matches!(s.outcome, lagsight_core::model::Outcome::Lost(_)))
        .count();
    assert!(lost >= 15, "the test must really lose packets, lost {lost}");
}

// ---- "Show a confidence level and say 'not sure' when evidence is weak." --------------------

#[test]
fn confidence_grows_with_the_evidence() {
    let mut world = World::new(17, targets(false, false));
    world.net.stray_loss = 0.0;
    world.run(120.0);
    world.net.faults.push(Fault::Cut(Segment::RouterProvider));
    let mut seen = Vec::new();
    for _ in 0..120 {
        world.run(0.1);
        let snapshot = world.engine.snapshot();
        let step = (snapshot.state, snapshot.finding.map(|f| f.level));
        if seen.last() != Some(&step) {
            seen.push(step);
        }
    }
    assert_eq!(seen.first(), Some(&(State::Healthy, None)));
    assert_eq!(seen.last(), Some(&(State::Problem, Some(Level::High))));
    let levels: Vec<Level> = seen.iter().filter_map(|s| s.1).collect();
    assert!(levels.is_sorted(), "{seen:?}");
    assert!(levels[0] < Level::High, "it jumped to certainty: {seen:?}");
}

#[test]
fn weak_evidence_is_called_uncertain() {
    // A trickle of loss: too much for a clean line, too little to be sure at once.
    let mut noticed = 0;
    for seed in 0..20 {
        let mut world = World::new(seed, targets(false, false));
        world.net.stray_loss = 0.0;
        world.run(120.0);
        world.net.faults.push(Fault::Loss(Segment::Provider, 0.08));
        let first = (0..40).find_map(|_| {
            world.run(1.0);
            world.engine.snapshot().finding
        });
        if let Some(finding) = first {
            noticed += 1;
            assert_eq!(finding.level, Level::Low, "seed {seed}: {finding:#?}");
        }
    }
    assert!(noticed >= 10, "only {noticed} of 20 runs noticed anything");
}

// ---- Additions agreed in the plan -----------------------------------------------------------

#[test]
fn a_weak_cable_shows_up_in_long_packets_only() {
    let world = after(Fault::LargeLoss(Segment::RouterProvider, 0.3), 180.0);
    let snapshot = expect(&world, Segment::RouterProvider, Level::Medium);
    let finding = snapshot.finding.unwrap();
    assert_eq!(finding.kind, FaultKind::LargeLoss);
    assert_eq!(finding.hint, Some(Hint::WeakLink));
}

#[test]
fn a_server_that_refuses_long_pings_is_not_a_weak_cable() {
    let mut world = World::new(21, targets(false, false));
    world.net.faults.push(Fault::RefusesLarge(SERVER_B));
    world.net.faults.push(Fault::RefusesLarge(SERVER_A));
    world.run(300.0);
    assert_eq!(world.engine.snapshot().state, State::Healthy);
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

#[test]
fn names_not_resolving_is_told_apart_from_the_line() {
    let world = after(Fault::DnsDown, 60.0);
    let snapshot = expect(&world, Segment::Dns, Level::High);
    assert_eq!(snapshot.finding.unwrap().kind, FaultKind::Dns);
    // When the whole line is down, failing names are only a symptom.
    let world = after(Fault::Cut(Segment::Provider), 60.0);
    assert_eq!(only_incident(&world).segments, vec![Segment::Provider]);
}

#[test]
fn blocked_pings_are_not_called_an_outage() {
    // Filtered on this network, or by the provider on the way to the internet.
    for filter in [Fault::PingsBlocked, Fault::IgnoresPing(Role::Internet)] {
        let mut world = World::new(23, targets(false, false));
        world.net.faults.push(filter);
        let mut states = Vec::new();
        for _ in 0..360 {
            world.run(0.25);
            assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
            states.push(world.engine.snapshot().state);
        }
        // It says that it does not know yet, then what is going on, and sticks to that.
        states.dedup();
        assert_eq!(states.last(), Some(&State::PingBlocked), "{filter:?}");
        let before = &states[..states.len() - 1];
        let waits = |s: &State| matches!(s, State::Waking | State::Collecting);
        assert!(before.iter().all(waits), "{filter:?}: {states:?}");
    }
}

#[test]
fn pings_that_get_blocked_later_are_told_apart_from_an_outage() {
    let mut world = after(Fault::PingsBlocked, 20.0);
    for _ in 0..240 {
        world.run(0.25);
        assert_eq!(world.engine.snapshot().state, State::PingBlocked);
        assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    }
}

#[test]
fn pings_that_get_through_again_do_not_become_a_fault_afterwards() {
    for seconds in [20.0, 45.0, 90.0, 600.0] {
        let mut world = after(Fault::PingsBlocked, seconds);
        assert_eq!(world.engine.snapshot().state, State::PingBlocked);
        world.net.faults.clear();
        world.net.stray_loss = 0.0;
        for _ in 0..240 {
            world.run(0.25);
            let snapshot = world.engine.snapshot();
            assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
            assert!(snapshot.finding.is_none(), "{snapshot:#?}");
        }
        let snapshot = world.engine.snapshot();
        assert_eq!(snapshot.state, State::Healthy);
        // Nor do they count in the numbers.
        for station in &snapshot.stations {
            assert_eq!(station.figures.lost, 0, "{station:#?}");
        }
    }
}

#[test]
fn an_outage_while_pings_are_blocked_begins_when_the_web_stops() {
    let mut world = after(Fault::PingsBlocked, 120.0);
    let cut = world.now.wall;
    world.net.faults.push(Fault::Cut(Segment::Provider));
    world.run(60.0);
    let incident = only_incident(&world);
    assert_eq!(incident.kind, FaultKind::Outage);
    // The web is only asked now and then.
    let late = incident.start - cut;
    assert!((-31_000..1_000).contains(&late), "{late}: {incident:#?}");
}

#[test]
fn a_loose_cable_is_not_mistaken_for_blocked_pings() {
    // The line comes back for a moment: enough for a web page, too short for most pings.
    let mut slipped_through = 0;
    for step in 0..100 {
        let mut world = after(
            Fault::Cut(Segment::RouterProvider),
            8.0 + 0.05 * f64::from(step),
        );
        world.web_checks.clear();
        world.net.faults.clear();
        world.run(0.15);
        world.net.faults.push(Fault::Cut(Segment::RouterProvider));
        for _ in 0..80 {
            world.run(0.25);
            let state = world.engine.snapshot().state;
            assert_ne!(state, State::PingBlocked, "step {step}");
        }
        slipped_through += u32::from(world.web_checks.contains(&Answer::Works));
        world.net.faults.clear();
        world.run(30.0);
        let incident = only_incident(&world);
        assert_eq!(incident.kind, FaultKind::Outage);
        assert!(
            incident.end.unwrap() - incident.start > 25_000,
            "{incident:#?}"
        );
    }
    assert!(slipped_through > 0, "this tested nothing");
}

#[test]
fn a_line_that_is_dead_from_the_start_is_an_outage() {
    let mut world = World::new(23, targets(false, false));
    world.net.faults.push(Fault::Cut(Segment::Provider));
    world.run(20.0);
    expect(&world, Segment::Provider, Level::High);
    let incident = only_incident(&world);
    assert_eq!(incident.kind, FaultKind::Outage);
    assert!(incident.start - 1_800_000_000_000 <= 1_100, "{incident:#?}");
    // Failing names are only a symptom, also while the outage was not certain yet.
    assert_ne!(
        world.engine.snapshot().finding.unwrap().kind,
        FaultKind::Dns
    );
}

// ---- Incidents ------------------------------------------------------------------------------

#[test]
fn an_outage_is_recorded_once_with_the_right_times_and_place() {
    let mut world = World::new(29, targets(false, true));
    world.run(120.0);
    let start = world.now.wall;
    world.run_with(Fault::Cut(Segment::RouterProvider), 45.0);
    let end = world.now.wall;
    world.run(3.0);
    // The headline says that it is back, so the incident must not look as if it still goes on.
    assert_eq!(world.engine.snapshot().state, State::Settling);
    assert!(only_incident(&world).end.is_some());
    world.run(57.0);
    assert_eq!(world.engine.snapshot().state, State::Healthy);

    let incident = only_incident(&world);
    assert_eq!(incident.kind, FaultKind::Outage);
    assert_eq!(incident.segments, vec![Segment::RouterProvider]);
    assert_eq!(incident.level, Level::High);
    assert!((incident.start - start).abs() <= 1_100, "{incident:#?}");
    let recorded_end = incident.end.expect("it ended");
    assert!((recorded_end - end).abs() <= 1_100, "{incident:#?}");
    assert_eq!(world.engine.snapshot().state, State::Healthy);
}

#[test]
fn a_new_fault_is_not_confused_with_the_previous_one() {
    let mut world = World::new(31, targets(false, false));
    world.run(120.0);
    world.run_with(Fault::Cut(Segment::Provider), 60.0);
    world.run(30.0);
    world.net.faults.push(Fault::Cut(Segment::PcRouter));
    world.run(8.0);
    expect(&world, Segment::PcRouter, Level::High);
    let places: Vec<_> = world
        .incidents
        .values()
        .map(|i| i.segments.clone())
        .collect();
    assert_eq!(
        places,
        vec![vec![Segment::Provider], vec![Segment::PcRouter]]
    );
}

#[test]
fn a_short_cut_is_not_blamed_on_long_packets_afterwards() {
    for mode in [Mode::Normal, Mode::Match] {
        for step in 0..60 {
            let mut world = World::new(37, targets(false, true));
            world.engine.set_mode(world.now, mode);
            world.run(120.0 + 0.1 * f64::from(step));
            world.run_with(Fault::Cut(Segment::RouterProvider), 3.0);
            for _ in 0..40 {
                world.run(0.25);
                let kind = world.engine.snapshot().finding.map(|f| f.kind);
                assert_ne!(kind, Some(FaultKind::LargeLoss), "{mode:?}, step {step}");
            }
        }
    }
}

#[test]
fn a_cut_of_one_second_is_located_in_match_mode() {
    for place in [Segment::PcRouter, Segment::RouterProvider] {
        for step in 0..20 {
            let mut world = World::new(41, targets(false, true));
            world.engine.set_mode(world.now, Mode::Match);
            world.run(120.0 + 0.05 * f64::from(step));
            world.run_with(Fault::Cut(place), 1.0);
            world.run(20.0);
            let incident = only_incident(&world);
            assert_eq!(incident.segments, [place], "step {step}: {incident:#?}");
            assert!(
                incident.level >= Level::Medium,
                "step {step}: {incident:#?}"
            );
        }
    }
}

#[test]
fn a_fault_that_is_over_leaves_no_remarks_behind() {
    let faults = [
        Fault::Cut(Segment::PcRouter),
        Fault::Cut(Segment::RouterProvider),
        Fault::Loss(Segment::RouterProvider, 0.3),
        Fault::Delay(Segment::Provider, 60.0),
    ];
    for fault in faults {
        let mut world = World::new(31, targets(false, true));
        world.net.stray_loss = 0.0;
        world.run(120.0);
        world.run_with(fault, 20.0);
        let mut healthy = 0;
        for _ in 0..60 {
            world.run(1.0);
            let snapshot = world.engine.snapshot();
            if matches!(snapshot.state, State::Settling | State::Healthy) {
                healthy += i32::from(snapshot.state == State::Healthy);
                assert!(
                    snapshot.notes.is_empty(),
                    "{fault:?}: {:#?}",
                    snapshot.notes
                );
            }
        }
        assert!(healthy > 35, "{fault:?}: healthy for {healthy} s only");
    }
}

#[test]
fn a_two_second_dropout_is_caught_in_match_mode() {
    let mut world = World::new(37, targets(false, false));
    world.net.stray_loss = 0.0;
    let now = world.now;
    world.engine.set_mode(now, Mode::Match);
    world.run(120.0);
    world.run_with(Fault::Cut(Segment::RouterProvider), 2.0);
    world.run(30.0);
    let incident = only_incident(&world);
    assert_eq!(incident.segments, vec![Segment::RouterProvider]);
    let length = incident.end.unwrap() - incident.start;
    assert!((1_500..=2_100).contains(&length), "{length} ms");
}

#[test]
fn a_login_page_is_not_an_outage() {
    // In a hotel it is there from the start. At home it comes when a subscription ends.
    for before in [0.0, 120.0] {
        let mut world = World::new(29, targets(false, false));
        world.run(before);
        world.net.faults.push(Fault::SignIn);
        world.run(20.0);
        for _ in 0..240 {
            world.run(0.25);
            let snapshot = world.engine.snapshot();
            assert_eq!(snapshot.state, State::SignIn, "after {before}");
            assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
        }
        world.net.faults.clear();
        world.run(15.0);
        assert_eq!(world.engine.snapshot().state, State::Healthy);
        world.run(60.0);
        assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    }
}

#[test]
fn a_login_page_that_lets_pings_through_is_found_too() {
    let mut world = World::new(29, targets(false, false));
    world.net.faults.push(Fault::SignInForPages);
    world.run(15.0);
    assert_eq!(world.engine.snapshot().state, State::SignIn);
    world.net.faults.clear();
    world.run(8.0);
    assert_eq!(world.engine.snapshot().state, State::Healthy);
    // Where nothing is wrong, nobody goes on asking.
    let asked = world.web_checks.len();
    world.run(600.0);
    assert_eq!(world.web_checks.len(), asked);
    assert!(world.incidents.is_empty());
}

#[test]
fn a_real_outage_behind_a_login_page_is_still_one() {
    let mut world = after(Fault::SignIn, 30.0);
    world.net.faults.push(Fault::Cut(Segment::RouterProvider));
    world.run(40.0);
    let snapshot = world.engine.snapshot();
    assert_eq!(snapshot.state, State::Problem, "{snapshot:#?}");
    assert_eq!(only_incident(&world).kind, FaultKind::Outage);
}

#[test]
fn names_that_are_found_late_again_and_again_are_a_problem_of_dns() {
    // About what Windows takes when the first of two servers is dead.
    let mut world = after(Fault::DnsSlow(1_000.0), 90.0);
    let snapshot = expect(&world, Segment::Dns, Level::High);
    let finding = snapshot.finding.unwrap();
    assert_eq!(finding.kind, FaultKind::Dns);
    assert!((900.0..1_200.0).contains(&finding.added_ms.unwrap()));
    world.net.faults.clear();
    world.run(60.0);
    assert_eq!(world.engine.snapshot().state, State::Healthy);
    let incident = only_incident(&world);
    assert!(incident.is_slow_dns() && incident.end.is_some());
}

#[test]
fn slow_names_that_do_not_matter_are_not_told() {
    // One of them alone, as any server has now and then.
    let mut world = World::new(31, targets(false, false));
    world.run(120.0);
    for _ in 0..10 {
        let asked = world.lookups.len();
        world.net.faults.push(Fault::DnsSlow(2_000.0));
        while world.lookups.len() == asked {
            world.run(0.25);
        }
        world.net.faults.clear();
        world.run(60.0);
    }
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
    // A game needs none.
    world.engine.set_mode(world.now, Mode::Match);
    world.net.faults.push(Fault::DnsSlow(2_000.0));
    world.run(120.0);
    assert_eq!(world.engine.snapshot().state, State::Healthy);
    assert!(world.incidents.is_empty(), "{:#?}", world.incidents);
}

#[test]
fn a_slow_line_makes_names_slow_too() {
    let mut world = after(Fault::Delay(Segment::Provider, 700.0), 0.0);
    world.net.faults.push(Fault::DnsSlow(1_400.0));
    world.run(120.0);
    let incident = only_incident(&world);
    assert_eq!(incident.kind, FaultKind::Delay, "{incident:#?}");
}

#[test]
fn a_server_that_gets_slow_and_then_dies_has_failed() {
    let mut world = after(Fault::DnsSlow(1_500.0), 40.0);
    world.net.faults.push(Fault::DnsDown);
    world.run(40.0);
    let incident = only_incident(&world);
    assert_eq!(incident.kind, FaultKind::Dns);
    assert!(!incident.is_slow_dns(), "{incident:#?}");
}
