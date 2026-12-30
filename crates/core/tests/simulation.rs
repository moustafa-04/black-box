//! Simulation mode in real time, as the window and the tray use it.

use lagsight_core::diagnosis::Segment;
use lagsight_core::incident::Incident;
use lagsight_core::model::{GapReason, Role, Target};
use lagsight_core::route;
use lagsight_core::runner::Status;
use lagsight_core::sim::targets;
use lagsight_core::simulation::{Scenario, Simulation};
use lagsight_core::store::Store;
use lagsight_core::text;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn route_with_names() -> Vec<Target> {
    let mut route = targets(false, false);
    route[0].name = "راوتر الصالة".into();
    route
}

/// On a busy machine the first answer of a new monitor can take a while.
#[track_caller]
fn answer(simulation: &Simulation) -> Status {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(status) = simulation.monitor().status() {
            return status;
        }
        assert!(Instant::now() < end, "it never answers");
    }
}

/// A simulation that has begun.
fn start(route: &[Target]) -> Simulation {
    let simulation = Simulation::start(route);
    answer(&simulation);
    simulation
}

/// Keeps the show going until something is true, as the shell does.
#[track_caller]
fn wait_for(simulation: &Simulation, seconds: u64, what: impl Fn(&Status) -> bool) -> Status {
    let mut end = Instant::now() + Duration::from_secs(seconds);
    loop {
        simulation.tick(Instant::now());
        // Some scenarios begin with a new monitor.
        let asked = Instant::now();
        let status = answer(simulation);
        end += asked.elapsed();
        if what(&status) {
            return status;
        }
        assert!(Instant::now() < end, "it never happened: {status:#?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Every simulation has a pretended day behind it. What happens from now on is what counts here.
fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_millis() as i64
}

fn incidents(simulation: &Simulation, since: i64) -> Vec<Incident> {
    let all = |store: &mut Store| store.incidents(100).unwrap();
    let mut all = simulation.monitor().query(all).unwrap();
    all.retain(|incident| incident.start >= since);
    all
}

fn says(title: &str) -> impl Fn(&Status) -> bool + '_ {
    move |status| status.headline.title == title
}

#[test]
fn a_fault_shows_up_under_the_real_names_and_goes_away() {
    let simulation = start(&route_with_names());
    let status = wait_for(&simulation, 5, says("ممتاز"));
    assert!(status.route_confirmed);
    assert_eq!(status.legs[0].name, "راوتر الصالة");
    assert_eq!(status.legs[3].role, Role::Game);

    simulation.play(Scenario::CableCut);
    assert_eq!(simulation.view().scenario, Scenario::CableCut);
    wait_for(
        &simulation,
        10,
        says("الإنترنت مقطوع، والمشكلة من الكبل أو الراوتر الوسيط"),
    );
    simulation.play(Scenario::Unplugged);
    wait_for(&simulation, 6, says("جهازك غير متصل بالشبكة"));
    simulation.play(Scenario::Fine);
    wait_for(&simulation, 5, says("عاد الإنترنت للتو"));
    wait_for(&simulation, 14, says("ممتاز"));

    // The recorded events of the simulation are its own and can be looked at.
    let events = simulation
        .monitor()
        .query(|store| text::events(store, 10).unwrap())
        .unwrap();
    assert!(!events.is_empty());
}

/// Even right after its start, the simulation does not take a slow line for the usual thing.
#[test]
fn a_slow_line_stays_as_slow_as_it_is() {
    let begun = now();
    let simulation = start(&[]);
    wait_for(&simulation, 5, says("ممتاز"));
    simulation.play(Scenario::ProviderSlow);
    wait_for(&simulation, 5, says("المشكلة من المزوّد"));
    let mut logged = Vec::new();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_secs(1));
        simulation.tick(Instant::now());
        let status = simulation.monitor().status().unwrap();
        assert_eq!(status.headline.title, "المشكلة من المزوّد");
        let added = status.snapshot.finding.unwrap().added_ms.unwrap();
        assert!((added - 120.0).abs() < 25.0, "{added} ms");
        let incidents = incidents(&simulation, begun);
        assert_eq!(incidents.len(), 1);
        logged.push(incidents[0].added_ms);
    }
    // The log keeps up with it, though by itself it is only refreshed now and then.
    assert!(logged.iter().all(|ms| (ms - 120.0).abs() < 25.0));
    logged.dedup();
    assert!(logged.len() > 10, "{logged:?}");
}

/// What is usual is known from the first moment, although the day behind it is still made up.
#[test]
fn a_slow_line_can_be_chosen_at_once() {
    let simulation = Simulation::start(&[]);
    simulation.play(Scenario::ProviderSlow);
    wait_for(&simulation, 5, says("المشكلة من المزوّد"));
    let moments = |store: &mut Store| store.moments(100).unwrap().len();
    assert_eq!(simulation.monitor().query(moments), Some(7));
}

#[test]
fn it_can_be_ended_and_begun_again_before_its_day_is_made_up() {
    let simulation = Simulation::start(&[]);
    // Each of them begins with a new monitor.
    for scenario in [Scenario::UnclearPlace, Scenario::Fine, Scenario::FirstRun] {
        simulation.play(scenario);
    }
    drop(simulation);
    let simulation = start(&[]);
    wait_for(&simulation, 5, says("ممتاز"));
    let games = |store: &mut Store| store.games(100).unwrap().len();
    // Three matches behind it, and the one that goes on.
    assert_eq!(simulation.monitor().query(games), Some(4));
}

/// Whoever clicks through the faults sees each one on its own, and finds each one in the log.
#[test]
fn one_fault_right_after_another_is_a_new_one() {
    let begun = now();
    let simulation = start(&[]);
    wait_for(&simulation, 5, says("ممتاز"));
    simulation.play(Scenario::CableBusy);
    wait_for(&simulation, 5, says("المشكلة من الكبل أو الراوتر الوسيط"));

    let clicked = now();
    simulation.play(Scenario::ProviderSlow);
    let status = wait_for(&simulation, 5, says("المشكلة من المزوّد"));
    assert!(status.snapshot.finding.unwrap().since >= clicked);
    let incidents = incidents(&simulation, begun);
    let places: Vec<_> = incidents.iter().map(|i| i.segments.as_slice()).collect();
    assert_eq!(places, [[Segment::Provider], [Segment::RouterProvider]]);
    assert!(incidents[1].end.is_some_and(|end| end <= clicked));
}

#[test]
fn a_failing_name_service_is_not_waited_for() {
    let simulation = start(&[]);
    wait_for(&simulation, 5, says("ممتاز"));
    simulation.play(Scenario::NamesFail);
    let wanted = "المواقع لا تُفتح، والمشكلة من الـDNS";
    wait_for(&simulation, 12, says(wanted));
    simulation.play(Scenario::Fine);
    wait_for(&simulation, 5, says("ممتاز"));
}

#[test]
fn sleep_leaves_a_gap_and_no_outage() {
    let begun = now();
    let simulation = start(&[]);
    wait_for(&simulation, 5, says("ممتاز"));
    simulation.play(Scenario::Sleep);
    wait_for(&simulation, 2, says("لا توجد بيانات بعد"));
    // It wakes up by itself.
    wait_for(&simulation, 12, says("ممتاز"));
    assert_eq!(simulation.view().scenario, Scenario::Fine);
    let gaps = |store: &mut Store| store.gaps(10).unwrap();
    let mut gaps = simulation.monitor().query(gaps).unwrap();
    gaps.retain(|gap| gap.end >= begun);
    assert_eq!(incidents(&simulation, begun), []);
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].reason, GapReason::Sleep);
    assert!(gaps[0].end - gaps[0].start >= 5_000);
}

#[test]
fn a_fault_can_be_chosen_while_the_computer_sleeps() {
    let simulation = start(&[]);
    wait_for(&simulation, 5, says("ممتاز"));
    simulation.play(Scenario::Sleep);
    wait_for(&simulation, 2, says("لا توجد بيانات بعد"));
    simulation.play(Scenario::Unplugged);
    wait_for(&simulation, 3, says("جهازك غير متصل بالشبكة"));
}

#[test]
fn the_first_run_can_be_seen_again() {
    let simulation = start(&route_with_names());
    simulation.play(Scenario::FirstRun);
    let status = wait_for(&simulation, 3, |s| s.tracing);
    assert!(!status.route_confirmed && status.route.is_none());
    let status = wait_for(&simulation, 20, |s| s.route.is_some());
    let route = status.route.unwrap();
    assert!(route.complete, "{route:#?}");
    let roles: Vec<_> = route::suggest(&route).iter().map(|t| t.role).collect();
    assert_eq!(roles[..2], [Role::Router, Role::Provider]);

    // Afterwards everything is as before.
    simulation.play(Scenario::Fine);
    let status = wait_for(&simulation, 5, says("ممتاز"));
    assert!(status.route_confirmed);
}

#[test]
fn an_unclear_place_is_admitted() {
    let simulation = start(&[]);
    simulation.play(Scenario::UnclearPlace);
    wait_for(&simulation, 20, says("توجد مشكلة، ومكانها غير مؤكد"));
}

#[test]
fn the_tour_goes_on_by_itself() {
    let simulation = start(&[]);
    simulation.set_tour(true);
    assert!(simulation.view().tour);
    let mut now = Instant::now();
    let mut seen = Vec::new();
    for _ in 0..300 {
        now += Duration::from_secs(1);
        simulation.tick(now);
        let scenario = simulation.view().scenario;
        if seen.last() != Some(&scenario) {
            seen.push(scenario);
        }
    }
    assert_eq!(
        seen[..4],
        [
            Scenario::Fine,
            Scenario::CableWeak,
            Scenario::Fine,
            Scenario::CableCut
        ]
    );
    assert!(seen.len() >= 18, "{seen:?}");

    // Whoever picks a fault wants to see that one, and keep it.
    simulation.play(Scenario::ProviderSlow);
    simulation.tick(now + Duration::from_secs(100));
    let view = simulation.view();
    assert!(!view.tour);
    assert_eq!(view.scenario, Scenario::ProviderSlow);
}
