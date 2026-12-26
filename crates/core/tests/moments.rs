//! The key for "I felt lag": what was wrong at that moment, and where.

use lagsight_core::diagnosis::{FaultKind, Level, Segment};
use lagsight_core::model::{Role, Target};
use lagsight_core::moment::{Cause, Explanation};
use lagsight_core::pc::{Load, Part, Share};
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, Rng, World, SERVER_A};
use std::collections::BTreeMap;

fn playing(seed: u64, targets: Vec<Target>) -> World {
    playing_despite(None, seed, targets)
}

/// With something that is wrong all the time, but has nothing to do with the line.
fn playing_despite(always: Option<Fault>, seed: u64, targets: Vec<Target>) -> World {
    let mut world = World::new(seed, targets);
    world.net.faults.extend(always);
    let now = world.now;
    world.engine.set_mode(now, Mode::Match);
    world.load = Some(load("Overwatch.exe", 300.0));
    world.run(90.0);
    world
}

fn load(program: &str, down_kbps: f64) -> Load {
    Load {
        cpu_pct: 45.0,
        down_kbps,
        up_kbps: 90.0,
        heaviest: Some(Share {
            program: program.to_owned(),
            amount: down_kbps,
        }),
        ..Load::default()
    }
}

/// Presses the key and waits for the last word on it.
fn felt(world: &mut World) -> Explanation {
    let at = world.now.wall;
    world.mark();
    world.run(35.0);
    world.moments[&at].verdict.clone().expect("a verdict")
}

fn place(explanation: &Explanation) -> &[Segment] {
    match &explanation.cause {
        Cause::Line { segments, .. } => segments,
        _ => &[],
    }
}

#[test]
fn a_moment_is_noted_at_once_and_explained_soon() {
    let mut world = playing(1, targets(false, true));
    world.run_with(Fault::Cut(Segment::Provider), 1.5);
    world.run(2.0);
    let at = world.now.wall;
    world.mark();
    assert_eq!(world.moments[&at].verdict, None);
    // Whoever presses twice means the same moment.
    world.run(1.0);
    world.mark();
    world.run(4.0);
    assert_eq!(world.moments.len(), 1);
    let first = world.moments[&at].verdict.clone().unwrap();
    assert_eq!(place(&first), [Segment::Provider]);
    let shown = world.engine.snapshot().moment.unwrap();
    assert_eq!((shown.at, shown.verdict), (at, Some(first)));
    // What follows can still change the verdict.
    world.run(30.0);
    assert_eq!(
        place(world.moments[&at].verdict.as_ref().unwrap()),
        [Segment::Provider]
    );
    world.run(120.0);
    assert_eq!(world.engine.snapshot().moment, None, "that was long ago");
}

#[test]
fn a_healthy_line_is_not_blamed() {
    let mut world = playing(2, targets(false, true));
    let said = felt(&mut world);
    assert_eq!(said.cause, Cause::Nothing);
    assert_eq!((said.facts.lost, said.facts.lost_in_row), (0, 0));
    let (usual, worst) = (said.facts.usual_ms.unwrap(), said.facts.worst_ms.unwrap());
    // The far end is the game server, because it answers.
    assert!((65.0..67.0).contains(&usual), "{usual}");
    assert!((66.0..90.0).contains(&worst), "{worst}");
}

#[test]
fn the_facts_tell_how_bad_it_was() {
    let mut world = playing(3, targets(false, true));
    world.run_with(Fault::Cut(Segment::RouterProvider), 2.0);
    world.run_with(Fault::Delay(Segment::RouterProvider, 200.0), 2.0);
    world.run(1.0);
    let said = felt(&mut world);
    assert_eq!(place(&said), [Segment::RouterProvider]);
    assert!((3..=5).contains(&said.facts.lost_in_row), "{said:#?}");
    assert!(said.facts.worst_ms.unwrap() > 200.0, "{said:#?}");
    assert!(said.facts.jitter_ms.unwrap() > 5.0, "{said:#?}");
}

#[test]
fn a_silent_game_server_is_no_reason() {
    let mut silent = World::new(4, targets(false, true));
    silent.net.faults.push(Fault::IgnoresPing(Role::Game));
    let now = silent.now;
    silent.engine.set_mode(now, Mode::Match);
    silent.run(90.0);
    let said = felt(&mut silent);
    assert_eq!(said.cause, Cause::Nothing);
    // Then the internet is the far end, and the ping is that of the nearest server there.
    let usual = said.facts.usual_ms.unwrap();
    assert!((40.0..42.0).contains(&usual), "{usual}");
}

#[test]
fn a_download_on_this_pc_is_named() {
    for (during, wanted) in [(40_000.0, Part::Cause), (300.0, Part::None)] {
        let mut world = playing(5, targets(false, true));
        world.load = Some(load("steam.exe", during));
        world.run_with(Fault::Delay(Segment::RouterProvider, 120.0), 9.0);
        world.load = Some(load("Overwatch.exe", 300.0));
        let said = felt(&mut world);
        let usage = said.facts.usage.clone().unwrap();
        assert_eq!(usage.part, wanted, "{said:#?}");
        if wanted == Part::Cause {
            assert_eq!(said.cause, Cause::OwnTraffic);
            assert_eq!(usage.program.as_deref(), Some("steam.exe"));
        } else {
            assert_eq!(place(&said), [Segment::RouterProvider]);
        }
    }
}

#[test]
fn a_busy_pc_is_named() {
    let mut world = playing(6, targets(false, true));
    world.load = Some(Load {
        cpu_pct: 99.0,
        busiest: Some(Share {
            program: "chrome.exe".to_owned(),
            amount: 60.0,
        }),
        ..load("Overwatch.exe", 300.0)
    });
    world.run(20.0);
    let said = felt(&mut world);
    assert_eq!(said.cause, Cause::Pc);
    assert_eq!(said.facts.load.unwrap().culprit(), Some("chrome.exe"));
}

#[test]
fn a_pc_that_stood_still_is_not_mistaken_for_a_bad_cable() {
    let mut world = playing(7, targets(false, true));
    world.load = Some(Load {
        late_ms: 600,
        ..load("Overwatch.exe", 300.0)
    });
    // Whoever does not get to look at the clock sees every answer late.
    world.run_with(Fault::Delay(Segment::PcRouter, 400.0), 1.5);
    world.load = Some(load("Overwatch.exe", 300.0));
    let said = felt(&mut world);
    assert_eq!(said.cause, Cause::Pc, "{said:#?}");
}

#[test]
fn a_weak_line_explains_moments_in_which_no_ping_was_lost() {
    let mut world = playing(8, targets(false, true));
    world
        .net
        .faults
        .push(Fault::Loss(Segment::RouterProvider, 0.05));
    world.run(300.0);
    let said = felt(&mut world);
    assert_eq!(place(&said), [Segment::RouterProvider]);
    assert!(said.level >= Level::Medium);
}

#[test]
fn an_outage_is_called_one() {
    let mut world = playing(9, targets(false, true));
    world.run_with(Fault::Cut(Segment::Provider), 6.0);
    world.run(1.0);
    let said = felt(&mut world);
    let Cause::Line { kind, segments, .. } = &said.cause else {
        panic!("{said:#?}");
    };
    assert_eq!(
        (*kind, &segments[..]),
        (FaultKind::Outage, &[Segment::Provider][..])
    );
}

#[test]
fn nothing_is_claimed_without_measurements() {
    // Pings are blocked on this network.
    let mut world = playing(10, targets(false, true));
    let mut blocked = World::new(10, targets(false, true));
    blocked.net.faults.push(Fault::PingsBlocked);
    blocked.run(120.0);
    assert_eq!(felt(&mut blocked).cause, Cause::Unknown);

    // The PC has just woken up.
    world.sleep(600.0, true);
    world.run(1.0);
    assert_eq!(felt(&mut world).cause, Cause::Unknown);
}

#[test]
fn a_moment_right_before_the_end_is_still_explained() {
    let mut world = playing(11, targets(false, true));
    world.run_with(Fault::Cut(Segment::Provider), 2.0);
    let at = world.now.wall;
    world.mark();
    world.run(2.0);
    world.sleep(60.0, true);
    let verdict = world.moments[&at].verdict.as_ref().unwrap();
    assert_eq!(place(verdict), [Segment::Provider]);
}

/// How often the right place is named, how often a wrong one, and how often both with high
/// confidence.
#[derive(Debug, Default, Clone, Copy)]
struct Score {
    runs: u32,
    right: u32,
    wrong: u32,
    high: u32,
    high_wrong: u32,
    /// Something was suspected, but not said for certain.
    open: u32,
}

/// Short faults like those that a player feels, each with the share that has to be located. The
/// rest falls between two pings.
fn faults(place: Segment) -> [(&'static str, Fault, f64, f64); 9] {
    [
        ("cut 250 ms", Fault::Cut(place), 0.25, 0.05),
        ("cut 500 ms", Fault::Cut(place), 0.5, 0.2),
        ("cut 1 s", Fault::Cut(place), 1.0, 0.55),
        ("cut 2 s", Fault::Cut(place), 2.0, 0.95),
        ("late 150 ms, 700 ms", Fault::Delay(place, 150.0), 0.7, 0.15),
        ("late 150 ms, 1.5 s", Fault::Delay(place, 150.0), 1.5, 0.6),
        ("late 60 ms, 3 s", Fault::Delay(place, 60.0), 3.0, 0.95),
        ("loss 30%, 4 s", Fault::Loss(place, 0.3), 4.0, 0.5),
        ("loss 10%, 15 s", Fault::Loss(place, 0.1), 15.0, 0.55),
    ]
}

/// `less` is how much less often the right place may be named than on a line without `always`.
fn check(always: Option<Fault>, less: f64) {
    use Segment::{Game, PcRouter, Provider, RouterProvider};
    const THREADS: u64 = 4;
    const SEEDS: u64 = 40;
    let run = |seed: u64| {
        let mut scores: BTreeMap<&str, Score> = BTreeMap::new();
        let mut random = Rng::new(seed);
        for place in [PcRouter, RouterProvider, Provider, Game] {
            for (name, fault, seconds, _) in faults(place) {
                let mut world = playing_despite(always, seed, targets(false, true));
                world.run(random.unit());
                world.run_with(fault, seconds);
                world.run(0.5 + 6.0 * random.unit());
                let said = felt(&mut world);
                let score = scores.entry(name).or_default();
                score.runs += 1;
                let named = self::place(&said);
                let right = named == [place];
                match said.level {
                    _ if named.is_empty() => {}
                    Level::Low => score.open += 1,
                    level => {
                        score.right += u32::from(right);
                        score.wrong += u32::from(!right);
                        score.high += u32::from(level == Level::High);
                        score.high_wrong += u32::from(level == Level::High && !right);
                    }
                }
            }
        }
        for _ in 0..4 {
            let mut world = playing_despite(always, seed + 1_000, targets(false, true));
            world.run(random.unit());
            let said = felt(&mut world);
            let score = scores.entry("nothing at all").or_default();
            score.runs += 1;
            score.wrong += u32::from(!place(&said).is_empty());
        }
        scores
    };
    let mut all: BTreeMap<&str, Score> = BTreeMap::new();
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS)
            .map(|t| {
                scope.spawn(move || {
                    (0..SEEDS)
                        .filter(move |s| s % THREADS == t)
                        .map(run)
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for scores in threads.into_iter().flat_map(|t| t.join().unwrap()) {
            for (name, s) in scores {
                let sum = all.entry(name).or_default();
                sum.runs += s.runs;
                sum.right += s.right;
                sum.wrong += s.wrong;
                sum.high += s.high;
                sum.high_wrong += s.high_wrong;
                sum.open += s.open;
            }
        }
    });
    let mut text = String::new();
    for (name, score) in &all {
        text += &format!("{name:<20} {score:?}\n");
    }
    println!("{text}");
    let sum = |of: fn(&Score) -> u32| f64::from(all.values().map(of).sum::<u32>());
    assert_eq!(all["nothing at all"].wrong, 0, "{text}");
    assert!(sum(|s| s.wrong) <= 0.03 * sum(|s| s.right), "{text}");
    assert!(sum(|s| s.high_wrong) <= 0.01 * sum(|s| s.high), "{text}");
    for (name, _, _, wanted) in faults(Game) {
        let score = all[name];
        let share = f64::from(score.right) / f64::from(score.runs);
        assert!(
            share >= less * wanted,
            "{name} is located too seldom\n{text}"
        );
    }
}

#[test]
fn short_faults_are_located_and_seldom_misplaced() {
    check(None, 1.0);
}

#[test]
fn a_public_server_that_neglects_pings_is_not_what_was_felt() {
    for share in [0.1, 1.0] {
        check(Some(Fault::ServerSkips(SERVER_A, share)), 0.85);
    }
}

#[test]
fn trouble_that_was_over_long_before_is_not_meant() {
    for seed in 20..30 {
        let mut world = playing(seed, targets(false, true));
        world.run_with(Fault::Cut(Segment::PcRouter), 2.0);
        world.run(20.0);
        let said = felt(&mut world);
        assert_eq!(said.cause, Cause::Nothing, "{said:#?}");
    }
}

/// Trouble is not what was felt only because there is more to see of it.
#[test]
fn what_goes_wrong_later_is_not_what_was_felt() {
    let felt_ones = [
        (Segment::Game, Fault::Delay(Segment::Game, 90.0)),
        (Segment::Provider, Fault::Cut(Segment::Provider)),
    ];
    for (seed, (wanted, fault)) in (0..12).zip(felt_ones.into_iter().cycle()) {
        let mut world = playing(seed, targets(false, true));
        world.run_with(fault, 3.0);
        world.run(1.0);
        let at = world.now.wall;
        world.mark();
        world.run(15.0);
        world.run_with(Fault::Cut(Segment::PcRouter), 4.0);
        world.run(20.0);
        let said = world.moments[&at].verdict.clone().unwrap();
        assert_eq!(place(&said), [wanted], "{seed}: {said:#?}");
    }
}

#[test]
fn nor_is_it_what_went_wrong_some_time_before() {
    for seed in 0..12 {
        let mut world = playing(seed, targets(false, true));
        world.run_with(Fault::Cut(Segment::PcRouter), 4.0);
        world.run(8.0);
        world.run_with(Fault::Delay(Segment::Game, 90.0), 3.0);
        world.run(1.0);
        let said = felt(&mut world);
        assert_eq!(place(&said), [Segment::Game], "{seed}: {said:#?}");
    }
}

#[test]
fn a_later_outage_does_not_make_an_outage_of_what_was_felt() {
    for seed in 0..12 {
        let mut world = playing(seed, targets(false, true));
        world.run_with(Fault::Loss(Segment::Provider, 0.5), 9.0);
        world.run(1.0);
        let at = world.now.wall;
        world.mark();
        world.run(12.0);
        world.run_with(Fault::Cut(Segment::Provider), 2.4);
        world.run(20.0);
        let said = world.moments[&at].verdict.clone().unwrap();
        assert!(
            matches!(&said.cause, Cause::Line { kind: FaultKind::Loss, segments, .. } if segments[..] == [Segment::Provider]),
            "{seed}: {said:#?}"
        );
    }
}
