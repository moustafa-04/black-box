//! A fault that has stopped may be back a moment later. The window must not blink because of that,
//! and the log has to count the pauses. No time may be told of twice.

use lagsight_core::diagnosis::{FaultKind, Hint, Segment};
use lagsight_core::engine::State;
use lagsight_core::incident::Incident;
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, World, SERVER_A, SERVER_B};
use lagsight_core::text::headline;

const PLACE: Segment = Segment::RouterProvider;
const MODES: [Mode; 2] = [Mode::Normal, Mode::Match];

fn healthy(seed: u64, mode: Mode) -> World {
    let mut world = World::new(seed, targets(false, true));
    world.net.stray_loss = 0.0;
    world.engine.set_mode(world.now, mode);
    world.run(150.0);
    world
}

/// So many seconds of trouble and so many without, again and again.
fn flap(
    world: &mut World,
    fault: Fault,
    (on, off): (u32, u32),
    each_second: &mut dyn FnMut(&World),
) {
    for _ in 0..120 / (on + off) {
        for second in 0..on + off {
            world.net.faults = if second < on { vec![fault] } else { vec![] };
            world.run(1.0);
            each_second(world);
        }
    }
}

#[test]
fn a_line_is_not_called_healthy_the_moment_a_fault_stops() {
    for mode in MODES {
        for fault in [Fault::Cut(PLACE), Fault::Delay(PLACE, 90.0)] {
            for seed in 0..5 {
                let mut world = healthy(seed, mode);
                world.run_with(fault, 20.0);
                let mut states = Vec::new();
                for second in 1..=30 {
                    world.run(1.0);
                    let snapshot = world.engine.snapshot();
                    if states.last().is_none_or(|(_, s)| *s != snapshot.state) {
                        states.push((second, snapshot.state));
                    }
                    if snapshot.state == State::Settling {
                        let finding = snapshot.finding.unwrap();
                        assert_eq!(finding.segments, [PLACE]);
                        let lasted = finding.until.unwrap() - finding.since;
                        assert!((18_500..21_000).contains(&lasted), "{lasted} ms");
                    }
                }
                let [.., (settling, State::Settling), (healthy, State::Healthy)] = states[..]
                else {
                    panic!("{mode:?} {fault:?} {seed}: {states:?}");
                };
                assert!(settling <= 5 && (10..=16).contains(&healthy), "{states:?}");
            }
        }
    }
}

#[test]
fn a_line_that_comes_and_goes_does_not_make_the_window_blink() {
    for mode in MODES {
        for fault in [Fault::Cut(PLACE), Fault::Delay(PLACE, 90.0)] {
            for rhythm in [(1, 2), (2, 6), (3, 6)] {
                for seed in 0..5 {
                    let mut world = healthy(seed, mode);
                    let mut titles: Vec<String> = Vec::new();
                    flap(&mut world, fault, rhythm, &mut |world| {
                        let snapshot = world.engine.snapshot();
                        let title = headline(&snapshot).title;
                        // It would sound as if nothing was certain.
                        let remarks = snapshot.finding.is_some_and(|f| f.restless)
                            && !snapshot.notes.is_empty();
                        assert!(!remarks, "{:?}", snapshot.notes);
                        if titles.last() != Some(&title) {
                            titles.push(title);
                        }
                    });
                    let case = format!("{mode:?} {fault:?} {rhythm:?} {seed}");
                    assert!(titles.len() <= 6, "{case}: {titles:#?}");
                    let healthy = titles.iter().rposition(|t| t == "ممتاز");
                    assert!(healthy.is_none_or(|i| i <= 1), "{case}: {titles:#?}");
                    // One ping a second is not enough to find the place of so short a spell.
                    if mode == Mode::Match {
                        let last = titles.last().unwrap();
                        assert!(
                            last.contains("المشكلة من الكبل أو الراوتر الوسيط"),
                            "{case}"
                        );
                    }
                }
            }
        }
    }
}

/// On a weak line, every packet gets through for a moment now and then. That is no pause, and even
/// less the end.
#[test]
fn a_weak_line_is_not_said_to_come_and_go() {
    for mode in MODES {
        let (mut seconds, mut wrong) = (0, 0);
        for seed in 0..20 {
            let mut world = healthy(seed, mode);
            world.net.faults = vec![Fault::Loss(PLACE, 0.4)];
            world.run(20.0);
            for _ in 0..60 {
                world.run(1.0);
                let snapshot = world.engine.snapshot();
                let finding = snapshot.finding.expect("the line is weak");
                seconds += 1;
                wrong += u32::from(finding.restless || snapshot.state != State::Problem);
            }
        }
        assert!(wrong * 50 < seconds, "{mode:?}: {wrong} of {seconds} s");
    }
}

/// Nor does the window go back to what it said before while nothing changes on the line.
#[test]
fn the_window_does_not_waver_about_a_steady_fault() {
    for mode in MODES {
        let (mut runs, mut wavered) = (0, 0);
        for place in [Segment::PcRouter, PLACE, Segment::Provider] {
            for seed in 0..40 {
                let mut world = healthy(seed, mode);
                world.net.faults = vec![Fault::Loss(place, 0.4)];
                let mut titles: Vec<String> = Vec::new();
                for _ in 0..40 {
                    world.run(1.0);
                    let title = headline(&world.engine.snapshot()).title;
                    if titles.last() != Some(&title) {
                        titles.push(title);
                    }
                }
                runs += 1;
                wavered += u32::from((1..titles.len()).any(|i| titles[..i].contains(&titles[i])));
            }
        }
        // One ping a second leaves more doubt about the place at first.
        let share = if mode == Mode::Match { 0.1 } else { 0.2 };
        let limit = f64::from(runs) * share;
        assert!(f64::from(wavered) <= limit, "{mode:?}: {wavered} of {runs}");
    }
}

#[test]
fn the_log_counts_the_pauses() {
    for mode in MODES {
        for (rhythm, share) in [((2, 6), 25.0), ((3, 6), 33.0), ((4, 5), 44.0)] {
            let mut added = Vec::new();
            for seed in 0..8 {
                let mut world = healthy(seed, mode);
                flap(&mut world, Fault::Cut(PLACE), rhythm, &mut |_| {});
                world.net.faults.clear();
                world.run(30.0);
                let log: Vec<_> = world.incidents.values().collect();
                assert_eq!(log.len(), 1, "{log:#?}");
                let off = (log[0].loss_pct - share).abs();
                assert!(off < 7.0, "{mode:?} {rhythm:?} {seed}: {:#?}", log[0]);

                // How late the late replies are has nothing to do with the pauses.
                let mut world = healthy(seed, mode);
                flap(&mut world, Fault::Delay(PLACE, 90.0), rhythm, &mut |_| {});
                added.push(world.incidents.values().next().unwrap().added_ms);
            }
            let average = added.iter().sum::<f64>() / added.len() as f64;
            assert!(
                (average - 90.0).abs() < 8.0,
                "{mode:?} {rhythm:?}: {added:?}"
            );
        }
    }
}

#[test]
fn the_log_knows_how_much_a_crowded_line_lost() {
    // The queue is long all the time, and overflows for 20 seconds twice.
    const LOST: [f64; 5] = [0.0, 0.3, 0.0, 0.3, 0.0];
    for mode in MODES {
        let mut off = Vec::new();
        for seed in 0..8 {
            let mut world = healthy(seed, mode);
            let begin = world.now.wall;
            for lost in LOST {
                world.net.faults = vec![Fault::Delay(PLACE, 60.0), Fault::Loss(PLACE, lost)];
                world.run(20.0);
            }
            world.net.faults.clear();
            world.run(40.0);
            for incident in log(&world) {
                assert_eq!(incident.hint, Some(Hint::Congestion), "{incident:#?}");
                let (start, end) = (incident.start, incident.end.unwrap());
                let overflows = LOST.iter().zip(0..).map(|(lost, n)| {
                    let from = begin + n * 20_000;
                    let shared = end.min(from + 20_000) - start.max(from);
                    lost * shared.max(0) as f64
                });
                let share = 100.0 * overflows.sum::<f64>() / (end - start) as f64;
                if incident.kind == FaultKind::Loss {
                    off.push(incident.loss_pct - share);
                }
            }
        }
        let average = off.iter().sum::<f64>() / off.len() as f64;
        assert!(average.abs() < 4.0, "{mode:?}: {off:.0?}");
        assert!(off.iter().all(|o| o.abs() < 15.0), "{mode:?}: {off:.0?}");
    }
}

#[test]
fn a_crowded_line_is_not_taken_for_a_weak_cable() {
    for mode in MODES {
        for others in [
            Fault::Loss(Segment::Provider, 0.0),
            Fault::Loss(Segment::Provider, 0.3),
        ] {
            for seed in 0..12 {
                let mut world = healthy(seed, mode);
                let slow = Fault::Delay(PLACE, 60.0);
                for (fault, seconds) in [(others, 24), (Fault::Loss(PLACE, 0.6), 8)].repeat(2) {
                    world.net.faults = vec![slow, fault];
                    for _ in 0..seconds {
                        world.run(1.0);
                        let details = headline(&world.engine.snapshot()).details;
                        let cable = details
                            .iter()
                            .any(|d| d.contains("دون أن يزيد زمن الاستجابة"));
                        assert!(!cable, "{mode:?} {seed}: {details:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_restless_line_that_stays_dead_is_an_outage() {
    for mode in MODES {
        for seed in 0..5 {
            let mut world = healthy(seed, mode);
            flap(&mut world, Fault::Cut(PLACE), (2, 6), &mut |_| {});
            world.net.faults = vec![Fault::Cut(PLACE)];
            world.run(10.0);
            let snapshot = world.engine.snapshot();
            let finding = snapshot.finding.as_ref().unwrap();
            assert_eq!(finding.kind, FaultKind::Outage, "{finding:#?}");
            assert!(!finding.restless, "{finding:#?}");
            assert!(headline(&snapshot).title.starts_with("الإنترنت مقطوع"));
        }
    }
}

/// The faults of the line, one after the other.
fn log(world: &World) -> Vec<&Incident> {
    let faults = world.incidents.values();
    let mut log: Vec<_> = faults.filter(|i| i.kind != FaultKind::Dns).collect();
    log.sort_by_key(|i| i.start);
    log
}

#[test]
fn a_weak_line_is_not_told_of_twice() {
    // So few packets get lost that the line looks fine for minutes now and then.
    let mut entries = 0;
    let places = [Segment::PcRouter, PLACE, Segment::Provider];
    for (n, place) in places.into_iter().enumerate() {
        for mode in MODES {
            for seed in 0..3 {
                let mut world = healthy(seed + 10 * n as u64, mode);
                world.run_with(Fault::Loss(place, 0.01), 1_500.0);
                let log = log(&world);
                entries += log.len();
                for pair in log.windows(2) {
                    let [before, after] = pair else { continue };
                    let end = before.end.expect("only the last one goes on");
                    assert!(end < after.start, "{mode:?} {seed}: {before:?} {after:?}");
                }
            }
        }
    }
    assert!(
        (18..=30).contains(&entries),
        "{entries} entries for 18 faults"
    );
}

#[test]
fn what_is_over_does_not_count_for_what_comes_next() {
    for seed in 0..12 {
        let mut world = healthy(seed, Mode::Match);
        // Trouble of several others that looks like one fault for a while, and then no more.
        world.run_with(Fault::ServerDown(SERVER_A), 27.0);
        world.run_with(Fault::LossDown(Segment::Game, 0.6), 36.0);
        world.run_with(Fault::ServerDown(SERVER_B), 40.0);
        let stopped = world.now.wall;
        world.run(240.0);
        let began = world.now.wall;
        world.run_with(Fault::Loss(Segment::Game, 0.4), 30.0);
        world.run(60.0);
        for fault in log(&world) {
            let end = fault.end.unwrap_or(i64::MAX);
            let both = fault.start < stopped && end > began;
            assert!(!both, "{seed}: {fault:?} from {stopped} to {began}");
        }
    }
}
