//! Checks the diagnosis against hundreds of random faults instead of a few hand-picked ones.
//! What matters most: when the app sounds sure, it must be right.

use lagsight_core::diagnosis::{FaultKind, Level, Segment};
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, World, GAME, SERVER_A, SERVER_B};
use lagsight_core::stream::Direction;
use std::collections::BTreeMap;

const PLACES: [Segment; 3] = [
    Segment::PcRouter,
    Segment::RouterProvider,
    Segment::Provider,
];

/// Name, fault, seconds, and the share of runs that must name the right place in normal and in match
/// mode. The rest may stay open: a few losses do not always tell where they happen. With one ping
/// per second, a cut of a second or two rarely does.
fn faults(place: Segment) -> [(&'static str, Fault, f64, [f64; 2]); 10] {
    [
        ("cut 1 s", Fault::Cut(place), 1.0, [0.10, 0.75]),
        ("cut 2 s", Fault::Cut(place), 2.0, [0.40, 0.98]),
        ("cut 5 s", Fault::Cut(place), 5.0, [0.99, 0.99]),
        ("cut 30 s", Fault::Cut(place), 30.0, [0.99, 0.99]),
        (
            "loss 30% 60 s",
            Fault::Loss(place, 0.30),
            60.0,
            [0.98, 0.98],
        ),
        (
            "loss 10% 120 s",
            Fault::Loss(place, 0.10),
            120.0,
            [0.90, 0.98],
        ),
        (
            "loss 5% 180 s",
            Fault::Loss(place, 0.05),
            180.0,
            [0.75, 0.95],
        ),
        (
            "loss 2% 600 s",
            Fault::Loss(place, 0.02),
            600.0,
            [0.60, 0.90],
        ),
        (
            "delay 100 ms 30 s",
            Fault::Delay(place, 100.0),
            30.0,
            [0.99, 0.99],
        ),
        (
            "delay 40 ms 60 s",
            Fault::Delay(place, 40.0),
            60.0,
            [0.99, 0.99],
        ),
    ]
}

#[derive(Debug, Default, Clone, Copy)]
struct Score {
    wanted: f64,
    runs: u32,
    /// Runs that named the right place and no wrong one.
    right: u32,
    /// Runs that reported a fault without naming a place.
    open: u32,
    /// Runs that reported nothing.
    missed: u32,
    /// Incidents per level, and how many of them point to a wrong place.
    medium: (u32, u32),
    high: (u32, u32),
}

impl Score {
    fn add(&mut self, o: &Score) {
        self.wanted = o.wanted;
        self.runs += o.runs;
        self.right += o.right;
        self.open += o.open;
        self.missed += o.missed;
        self.medium = (self.medium.0 + o.medium.0, self.medium.1 + o.medium.1);
        self.high = (self.high.0 + o.high.0, self.high.1 + o.high.1);
    }
}

type Table = BTreeMap<&'static str, Score>;

/// What is the same in all runs of a table.
#[derive(Debug, Clone, Copy)]
struct Setting {
    mode: Mode,
    /// Whether the optional service reports the game's packets.
    heard: bool,
    /// The share of pings that one of the public servers leaves unanswered of its own accord.
    neglected: f64,
}

fn score(setting: Setting, seeds: std::ops::Range<u64>) -> Table {
    let Setting {
        mode,
        heard,
        neglected,
    } = setting;
    let mut table = Table::new();
    for seed in seeds {
        for place in PLACES {
            for (name, fault, seconds, wanted) in faults(place) {
                // With a single far target left, nobody can tell its own trouble from the provider's.
                let game = seed % 2 == 0 || neglected > 0.0;
                let mut world = World::new(seed, targets(false, game));
                if neglected > 0.0 {
                    let server = [SERVER_A, SERVER_B][seed as usize / 2 % 2];
                    world.net.faults.push(Fault::ServerSkips(server, neglected));
                }
                let now = world.now;
                world.engine.set_mode(now, mode);
                world.play(heard.then_some(GAME));
                // A short fault meets more pings at some times than at others.
                world.run(90.0 + seed as f64 * 0.77);
                world.run_with(fault, seconds);
                world.run(20.0);

                let mut run = Score {
                    wanted: wanted[usize::from(mode == Mode::Match)],
                    runs: 1,
                    ..Score::default()
                };
                let log = world.incidents.values();
                let log: Vec<_> = log.filter(|i| i.kind != FaultKind::Dns).collect();
                for incident in &log {
                    let wrong = u32::from(incident.segments != [place]);
                    let level = match incident.level {
                        Level::Low => continue,
                        Level::Medium => &mut run.medium,
                        Level::High => &mut run.high,
                    };
                    *level = (level.0 + 1, level.1 + wrong);
                }
                let named = run.medium.0 + run.high.0;
                let wrong = run.medium.1 + run.high.1;
                run.right = u32::from(named > 0 && wrong == 0);
                run.open = u32::from(named == 0 && !log.is_empty());
                run.missed = u32::from(log.is_empty());
                table.entry(name).or_default().add(&run);
            }
        }
    }
    table
}

fn check(setting: Setting) {
    const THREADS: u64 = 4;
    const SEEDS_EACH: u64 = 12;
    let mut table = Table::new();
    std::thread::scope(|scope| {
        let parts: Vec<_> = (0..THREADS)
            .map(|t| scope.spawn(move || score(setting, t * SEEDS_EACH..(t + 1) * SEEDS_EACH)))
            .collect();
        for part in parts {
            for (name, s) in part.join().unwrap() {
                table.entry(name).or_default().add(&s);
            }
        }
    });

    let mut all = Score::default();
    let mut text = format!(
        "{setting:?}\n{:<20}{:>6}{:>7}{:>6}{:>8}{:>16}{:>14}\n",
        "fault", "runs", "right", "open", "missed", "medium (wrong)", "high (wrong)"
    );
    for (name, s) in &table {
        all.add(s);
        text += &format!(
            "{name:<20}{:>6}{:>7}{:>6}{:>8}{:>10} ({:>3}){:>8} ({:>3})\n",
            s.runs, s.right, s.open, s.missed, s.medium.0, s.medium.1, s.high.0, s.high.1
        );
    }
    println!("{text}");

    let share = |(total, wrong): (u32, u32)| f64::from(wrong) / f64::from(total.max(1));
    assert!(share(all.high) <= 0.01, "too often sure and wrong\n{text}");
    assert!(share(all.medium) <= 0.10, "too often wrong\n{text}");
    let less = if setting.neglected > 0.0 { 0.9 } else { 1.0 };
    for (name, s) in &table {
        let right = f64::from(s.right) / f64::from(s.runs);
        assert!(
            right >= less * s.wanted,
            "{name} is located too seldom\n{text}"
        );
    }
}

#[test]
fn faults_are_located_in_normal_mode() {
    check(Setting {
        mode: Mode::Normal,
        heard: false,
        neglected: 0.0,
    });
}

#[test]
fn faults_are_located_in_match_mode() {
    check(Setting {
        mode: Mode::Match,
        heard: false,
        neglected: 0.0,
    });
}

#[test]
fn faults_are_located_while_the_game_is_heard() {
    check(Setting {
        mode: Mode::Match,
        heard: true,
        neglected: 0.0,
    });
}

#[test]
fn faults_are_located_while_a_public_server_neglects_pings() {
    for neglected in [0.05, 1.0] {
        check(Setting {
            mode: Mode::Match,
            heard: false,
            neglected,
        });
    }
}

/// How often each answer was given.
#[derive(Debug, Default, Clone, Copy)]
struct Told {
    up: u32,
    down: u32,
    open: u32,
}

impl Told {
    fn note(&mut self, direction: Option<Direction>) {
        *match direction {
            Some(Direction::Upload) => &mut self.up,
            Some(Direction::Download) => &mut self.down,
            None => &mut self.open,
        } += 1;
    }

    fn add(&mut self, other: Told) {
        self.up += other.up;
        self.down += other.down;
        self.open += other.open;
    }
}

/// Packets get lost on the way there, on the way back, or on both, for this share and time. Returns
/// what the log says at the end.
fn told(way: usize, seeds: std::ops::Range<u64>, rate: f64, seconds: f64) -> Told {
    let mut told = Told::default();
    for seed in seeds {
        let place = PLACES[seed as usize % PLACES.len()];
        let fault = [Fault::LossUp, Fault::LossDown, Fault::Loss][way](place, rate);
        let mut world = World::new(seed, targets(false, true));
        let now = world.now;
        world.engine.set_mode(now, Mode::Match);
        world.play(Some(GAME));
        world.run(90.0);
        world.run_with(fault, seconds);
        world.run(20.0);
        let incident = world.incidents.values().next_back();
        told.note(incident.and_then(|i| i.direction));
    }
    told
}

#[test]
fn the_lost_direction_is_told_right_or_not_at_all() {
    const THREADS: u64 = 4;
    const SEEDS_EACH: u64 = 12;
    let mut sums = [Told::default(); 3];
    let mut text = String::new();
    for (rate, seconds) in [(0.05, 120.0), (0.15, 60.0), (0.40, 30.0)] {
        for (way, sum) in sums.iter_mut().enumerate() {
            let mut all = Told::default();
            std::thread::scope(|scope| {
                let parts: Vec<_> = (0..THREADS)
                    .map(|t| t * SEEDS_EACH..(t + 1) * SEEDS_EACH)
                    .map(|seeds| scope.spawn(move || told(way, seeds, rate, seconds)))
                    .collect();
                for part in parts {
                    all.add(part.join().unwrap());
                }
            });
            let name = ["there", "back", "both ways"][way];
            text += &format!("{:>3.0}% lost {name:<10} {all:?}\n", rate * 100.0);
            sum.add(all);
        }
    }
    println!("{text}");

    let [there, back, both] = sums;
    let runs = f64::from(there.up + there.down + there.open);
    let share = |count: u32| f64::from(count) / runs;
    assert!(there.down + back.up == 0, "the wrong way round\n{text}");
    assert!(
        share(both.up + both.down) <= 0.05,
        "too often wrong\n{text}"
    );
    assert!(share(there.up) >= 0.95, "not told often enough\n{text}");
    assert!(share(back.down) >= 0.75, "not told often enough\n{text}");
}

#[test]
fn a_healthy_day_raises_no_alarm() {
    std::thread::scope(|scope| {
        for seed in 0..4 {
            scope.spawn(move || {
                let mut world = World::new(seed, targets(false, true));
                // One packet in a thousand vanishes even on a good line.
                world.net.stray_loss = 0.001;
                world.run(24.0 * 3600.0);
                assert!(
                    world.incidents.is_empty(),
                    "seed {seed}: {:#?}",
                    world.incidents
                );
            });
        }
    });
}
