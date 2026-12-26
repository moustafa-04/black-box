//! Every kind of line has habits of its own. They are no faults, and must not hide any either.

use lagsight_core::diagnosis::Level;
use lagsight_core::diagnosis::Segment::{self, PcRouter, RouterProvider};
use lagsight_core::engine::State;
use lagsight_core::line::{self, Line};
use lagsight_core::model::Medium;
use lagsight_core::schedule::Mode;
use lagsight_core::sim::Fault::*;
use lagsight_core::sim::*;
use std::sync::Mutex;
use std::thread;

/// How the healthy ones behave, roughly as people measure them.
struct Nature {
    name: &'static str,
    line: Line,
    medium: Medium,
    habits: Vec<Fault>,
}

fn nature(name: &'static str, line: Line, habits: Vec<Fault>) -> Nature {
    Nature {
        name,
        line,
        medium: Medium::Ethernet,
        habits,
    }
}

fn natures() -> Vec<Nature> {
    // Usual, how much it wavers, the share that is sent again, by how much later, and what is lost.
    let line = |usual, wavers, share, later, lost| {
        vec![
            Wavers(RouterProvider, usual, wavers),
            Resends(RouterProvider, share, later),
            Loss(RouterProvider, lost),
        ]
    };
    let wifi = |name, wavers, share, later, lost| Nature {
        medium: Medium::Wifi,
        ..nature(
            name,
            Line::Unknown,
            vec![
                Wavers(PcRouter, 1.0, wavers),
                Resends(PcRouter, share, later),
                Loss(PcRouter, lost),
            ],
        )
    };
    vec![
        nature("fiber", Line::Fiber, line(2.0, 0.3, 0.0, 0.0, 0.0)),
        nature("dsl", Line::Dsl, line(18.0, 1.5, 0.0, 0.0, 0.0)),
        nature("coax", Line::Coax, line(8.0, 4.0, 0.02, 30.0, 0.0)),
        nature("4g", Line::Mobile, line(28.0, 12.0, 0.05, 120.0, 0.002)),
        nature("5g", Line::Mobile, line(14.0, 6.0, 0.03, 60.0, 0.001)),
        nature(
            "low orbit",
            Line::Satellite,
            line(26.0, 7.0, 0.03, 60.0, 0.007),
        ),
        nature(
            "high orbit",
            Line::Satellite,
            line(560.0, 25.0, 0.03, 100.0, 0.003),
        ),
        nature("radio", Line::Radio, line(4.0, 4.0, 0.04, 40.0, 0.002)),
        // Whoever has not said what they have.
        nature(
            "4g, untold",
            Line::Unknown,
            line(28.0, 12.0, 0.05, 120.0, 0.002),
        ),
        wifi("wifi 2.4", 3.0, 0.05, 90.0, 0.002),
        wifi("wifi 5", 1.0, 0.01, 40.0, 0.0),
    ]
}

/// There is one kind of line for the whole program.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn world(nature: &Nature, seed: u64, mode: Mode) -> World {
    let mut world = World::new(seed, targets(false, false));
    world.net.faults = nature.habits.clone();
    world.net.medium = nature.medium;
    world.engine.on_link(world.now, world.net.link());
    world.engine.set_mode(world.now, mode);
    world
}

/// Does the work for every kind of line and every seed.
fn for_all<T: Send>(seeds: u64, work: impl Fn(&Nature, u64) -> T + Sync) -> Vec<(Nature, Vec<T>)> {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let each = natures().into_iter().map(|nature| {
        line::set(nature.line);
        let results = thread::scope(|scope| {
            let runs: Vec<_> = (0..seeds)
                .map(|seed| {
                    scope.spawn({
                        let (work, nature) = (&work, &nature);
                        move || work(nature, seed)
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        (nature, results)
    });
    let all = each.collect();
    line::set(Line::Cable);
    all
}

#[test]
fn the_habits_of_a_healthy_line_are_no_fault() {
    const SECONDS: f64 = 1500.0;
    let modes = [Mode::Normal, Mode::Match];
    let all = for_all(8, |nature, seed| {
        let mut world = world(nature, seed, modes[seed as usize % 2]);
        world.run(SECONDS);
        let end = world.now.wall;
        let told = world.incidents.values().map(|i| {
            let lasted = (i.end.unwrap_or(end) - i.start) as f64 / 1000.0;
            (
                i.level,
                lasted,
                format!("{:?} {:?} {:?}", i.kind, i.level, i.segments),
            )
        });
        told.collect::<Vec<_>>()
    });
    for (nature, runs) in all {
        let count = runs.len() as f64;
        let told: Vec<_> = runs.into_iter().flatten().collect();
        let share = told.iter().map(|t| t.1).sum::<f64>() / SECONDS / count;
        println!("{:12} {:.2}% {told:?}", nature.name, share * 100.0);
        assert!(share < 0.01, "{}: {told:?}", nature.name);
        let sure = told.iter().filter(|t| t.0 != Level::Low).count();
        assert!(sure <= 1, "{}: {told:?}", nature.name);
    }
}

#[test]
fn a_real_fault_stands_out_from_the_habits() {
    let faults: [(Fault, Segment, f64); 5] = [
        (Cut(RouterProvider), RouterProvider, 12.0),
        (Loss(RouterProvider, 0.12), RouterProvider, 120.0),
        (Delay(RouterProvider, 200.0), RouterProvider, 30.0),
        (Loss(PcRouter, 0.12), PcRouter, 120.0),
        (Delay(PcRouter, 200.0), PcRouter, 30.0),
    ];
    let all = for_all(4, |nature, seed| {
        let mut world = world(nature, seed, Mode::Normal);
        world.run(400.0);
        faults.map(|(fault, place, within)| {
            let mut faulty = nature.habits.clone();
            faulty.push(fault);
            world.net.faults = faulty;
            let mut waited = 0.0;
            let found = loop {
                world.run(1.0);
                waited += 1.0;
                let now = world.engine.snapshot();
                let here = now.finding.is_some_and(|f| f.segments == [place]);
                if now.state == State::Problem && here {
                    break Some(waited);
                }
                if waited > within {
                    break None;
                }
            };
            world.net.faults = nature.habits.clone();
            world.run(180.0);
            found
        })
    });
    for (nature, runs) in all {
        println!("{:12} {runs:?}", nature.name);
        for (index, (fault, ..)) in faults.iter().enumerate() {
            let missed = runs.iter().filter(|run| run[index].is_none()).count();
            assert_eq!(missed, 0, "{} {fault:?}: {runs:?}", nature.name);
        }
    }
}

#[test]
fn a_new_line_says_soon_how_much_it_wavers() {
    let all = for_all(2, |nature, seed| {
        let mut world = world(nature, seed, Mode::Normal);
        world.run(600.0);
        world.engine.snapshot().wavers
    });
    for (nature, runs) in all {
        for wavers in runs {
            let expected = match nature.name {
                "wifi 2.4" => Some(true),
                "4g" | "4g, untold" | "high orbit" => Some(false),
                "fiber" | "dsl" | "wifi 5" => None,
                _ => continue,
            };
            assert_eq!(
                wavers.map(|w| w.at_home),
                expected,
                "{} {wavers:?}",
                nature.name
            );
        }
    }
}
