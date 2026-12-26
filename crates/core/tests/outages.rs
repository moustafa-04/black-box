//! How long an outage lasted and how bad a line was is what the provider will ask about. So the log
//! must not mix an outage up with the weak spells around it, and its numbers have to be true.

use lagsight_core::diagnosis::{FaultKind, Segment};
use lagsight_core::engine::FindingView;
use lagsight_core::incident::Incident;
use lagsight_core::model::Role;
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, World};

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

#[test]
fn a_long_evening_is_as_bad_as_it_was_on_average() {
    for mode in MODES {
        let mut averages = Vec::new();
        for seed in 0..8 {
            let mut world = healthy(seed, mode);
            for loss in [0.6, 0.2] {
                let fault = Fault::Loss(Segment::RouterProvider, loss);
                run(&mut world, &[fault], 400.0);
            }
            run(&mut world, &[], 60.0);
            let log = log(&world);
            if log.len() == 1 {
                averages.push(log[0].loss_pct);
            }
        }
        assert!(averages.len() >= 4, "{mode:?}: only {}", averages.len());
        let logged = average(averages.iter().copied());
        assert!((logged - 40.0).abs() < 3.0, "{mode:?}: {averages:?}");
    }
}

/// What the window says after each of these many seconds, and what the log says in the end.
type Sizes = (Vec<Option<FindingView>>, Incident);
fn sizes(mode: Mode, seed: u64, fault: Fault, looks: &[f64]) -> Sizes {
    let mut world = healthy(seed, mode);
    world.net.faults = vec![fault];
    let mut passed = 0.0;
    let mut said = Vec::new();
    for look in looks {
        world.run(look - passed);
        passed = *look;
        // When nothing gets lost for a while, it says that the fault has gone, but not its size.
        let finding = world.engine.snapshot().finding;
        said.push(finding.filter(|f| f.until.is_none()));
    }
    run(&mut world, &[], 60.0);
    (said, log(&world)[0].clone())
}

fn average(values: impl Iterator<Item = f64> + Clone) -> f64 {
    values.clone().sum::<f64>() / values.count() as f64
}

#[test]
fn a_fault_is_said_to_be_as_large_as_it_is() {
    const LOOKS: [f64; 4] = [15.0, 30.0, 60.0, 90.0];
    for mode in MODES {
        let all = |fault: Fault| -> Vec<_> {
            let seeds = 0..12;
            seeds.map(|s| sizes(mode, s, fault, &LOOKS)).collect()
        };
        let runs = all(Fault::Loss(Segment::RouterProvider, 0.3));
        for i in 0..LOOKS.len() {
            let shares = runs.iter().filter_map(|r| r.0[i].as_ref());
            let said = average(shares.map(|f| f.share_pct));
            assert!((said - 30.0).abs() < 4.0, "{mode:?} look {i}: {said}%");
        }
        let logged = average(runs.iter().map(|r| r.1.loss_pct));
        assert!(
            (logged - 30.0).abs() < 3.0,
            "{mode:?}: {logged}% in the log"
        );

        let runs = all(Fault::Delay(Segment::Provider, 90.0));
        for i in 0..LOOKS.len() {
            let added = runs.iter().filter_map(|r| r.0[i].as_ref()?.added_ms);
            let said = average(added);
            assert!((said - 90.0).abs() < 6.0, "{mode:?} look {i}: {said} ms");
        }
        let logged = average(runs.iter().map(|r| r.1.added_ms));
        assert!(
            (logged - 90.0).abs() < 4.0,
            "{mode:?}: {logged} ms in the log"
        );
    }
}
