//! How long an outage lasted is what the provider will ask about, so the log must not mix it up
//! with the weak spells around it.

use blackbox_core::diagnosis::{FaultKind, Segment};
use blackbox_core::incident::Incident;
use blackbox_core::model::Role;
use blackbox_core::schedule::Mode;
use blackbox_core::sim::{targets, Fault, World};

const PLACES: [Segment; 3] = [
    Segment::PcRouter,
    Segment::RouterProvider,
    Segment::Provider,
];
const MODES: [Mode; 2] = [Mode::Normal, Mode::Match];

fn healthy(seed: u64, mode: Mode) -> World {
    let mut world = World::new(seed * 31 + 5, targets(false, true));
    world.engine.set_mode(world.now, mode);
    world.run(120.0);
    world
}

fn run(world: &mut World, faults: &[Fault], seconds: f64) {
    world.net.faults = faults.to_vec();
    world.run(seconds);
}

fn seconds(incident: &Incident) -> f64 {
    let end = incident.end.expect("still going on");
    (end - incident.start) as f64 / 1000.0
}

fn log(world: &World) -> Vec<&Incident> {
    world.incidents.values().collect()
}

#[test]
fn an_outage_in_a_weak_spell_is_an_incident_of_its_own() {
    for mode in MODES {
        let tolerance = if mode == Mode::Match { 3.0 } else { 8.0 };
        for place in PLACES {
            for (weak, kind) in [
                (Fault::Loss(place, 0.3), FaultKind::Loss),
                (Fault::Delay(place, 90.0), FaultKind::Delay),
            ] {
                for seed in 0..3 {
                    let mut world = healthy(seed, mode);
                    run(&mut world, &[weak], 120.0);
                    let cut_at = world.now.wall;
                    run(&mut world, &[Fault::Cut(place)], 5.0);
                    // The window knows at once since when the line is dead.
                    let since = world.engine.snapshot().finding.unwrap().since;
                    assert!((since - cut_at).abs() < 3_000, "{}", since - cut_at);
                    run(&mut world, &[Fault::Cut(place)], 55.0);
                    run(&mut world, &[weak], 120.0);
                    run(&mut world, &[], 60.0);

                    let log = log(&world);
                    let outages: Vec<_> =
                        log.iter().filter(|i| i.kind == FaultKind::Outage).collect();
                    let [outage] = outages[..] else {
                        panic!("{mode:?} {weak:?} {seed}: {log:#?}");
                    };
                    let off = (seconds(outage) - 60.0).abs();
                    assert!(
                        off < tolerance,
                        "{mode:?} {weak:?} {seed}: off by {off} s: {log:#?}"
                    );
                    assert_eq!(outage.segments, [place]);
                    assert_eq!(log[0].kind, kind, "{log:#?}");
                    assert_eq!(log.last().unwrap().kind, kind, "{log:#?}");
                }
            }
        }
    }
}

#[test]
fn single_losses_before_a_fault_do_not_lengthen_it() {
    for mode in MODES {
        for fault in [
            Fault::Cut(Segment::RouterProvider),
            Fault::Loss(Segment::RouterProvider, 0.6),
        ] {
            for seed in 0..10 {
                let mut world = healthy(seed, mode);
                world.net.stray_loss = 0.002;
                world.run(120.0);
                let known = world.incidents.len();
                let from = world.now.wall;
                run(&mut world, &[fault], 40.0);
                run(&mut world, &[], 30.0);
                let incident = world.incidents.values().nth(known).unwrap();
                let early = (from - incident.start) as f64 / 1000.0;
                assert!(early < 2.0, "{mode:?} {fault:?} {seed}: {early} s early");
            }
        }
    }
}

#[test]
fn short_cuts_belong_to_the_weak_spell_around_them() {
    for mode in MODES {
        for place in PLACES {
            let mut world = healthy(2, mode);
            let weak = [Fault::Loss(place, 0.3)];
            run(&mut world, &weak, 60.0);
            run(&mut world, &[Fault::Cut(place)], 4.0);
            run(&mut world, &weak, 60.0);
            run(&mut world, &[], 60.0);
            let log = log(&world);
            assert!(
                log.iter().all(|i| i.kind == FaultKind::Loss),
                "{mode:?} {place:?}: {log:#?}"
            );
        }
    }
}

#[test]
fn a_line_that_comes_and_goes_does_not_fill_the_log() {
    for mode in MODES {
        for place in PLACES {
            let mut world = healthy(1, mode);
            let began = world.now.wall;
            for _ in 0..20 {
                run(&mut world, &[Fault::Cut(place)], 5.0);
                run(&mut world, &[], 9.0);
            }
            let ended = world.now.wall - 9_000;
            run(&mut world, &[], 30.0);
            let log = log(&world);
            assert!(log.len() <= 2, "{mode:?} {place:?}: {log:#?}");
            // Nothing gets forgotten either.
            assert!((log[0].start - began).abs() < 2_000);
            assert!((log.last().unwrap().end.unwrap() - ended).abs() < 2_000);
        }
    }
}

/// When the line comes back, some answers arrive before the router's.
#[test]
fn a_router_is_not_called_silent_when_an_outage_ends() {
    for mode in MODES {
        for seed in 0..10 {
            let mut world = healthy(seed, mode);
            run(&mut world, &[Fault::Cut(Segment::PcRouter)], 60.0);
            world.net.faults.clear();
            for _ in 0..40 {
                world.run(0.1);
                let snapshot = world.engine.snapshot();
                let mut routers = snapshot.stations.iter();
                let router = routers.find(|s| s.target.role == Role::Router).unwrap();
                assert!(!router.silent, "{mode:?} {seed}");
            }
            let log = log(&world);
            assert_eq!(log.len(), 1);
            assert_eq!(log[0].segments, [Segment::PcRouter]);
        }
    }
}
