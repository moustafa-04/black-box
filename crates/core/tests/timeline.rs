//! "A zoomable 24-hour timeline. Clicking any moment shows its details."

use blackbox_core::diagnosis::{Level, Segment};
use blackbox_core::engine::{Effect, Record};
use blackbox_core::incident::{Change, Incident};
use blackbox_core::look::{look, Look};
use blackbox_core::model::{GapReason, Role, Target};
use blackbox_core::moment::Moment;
use blackbox_core::pc::{Load, Share};
use blackbox_core::schedule::Mode;
use blackbox_core::sim::{targets, Fault, World, GAME, SERVER_A, SERVER_B};
use blackbox_core::store::{Store, DAY_MS, KEEP_RAW_MS};
use blackbox_core::text_ar::{self, Tone};
use blackbox_core::timeline::{self, Absence, Lane, Timeline};

const SECOND: i64 = 1_000;
const MINUTE: i64 = 60 * SECOND;

/// A pretend network whose records can be looked at.
struct Home {
    store: Store,
    world: World,
    begun: i64,
}

impl Home {
    fn new(targets: Vec<Target>) -> Home {
        let mut store = Store::in_memory().unwrap();
        let mut world = World::new(7, store.set_targets(&targets).unwrap());
        world.net.stray_loss = 0.0;
        Home {
            store,
            begun: world.now.wall,
            world,
        }
    }

    fn now(&self) -> i64 {
        self.world.now.wall
    }

    fn save(&mut self) {
        self.world.save(&mut self.store).unwrap();
    }

    /// Everything since the beginning.
    fn all(&self, step: i64) -> Timeline {
        timeline::read(&self.store, self.begun, self.now(), step, self.now()).unwrap()
    }

    fn look(&self, at: i64) -> Look {
        look(&self.store, at, self.now()).unwrap()
    }
}

fn usual() -> Home {
    let mut targets = targets(false, true);
    for target in &mut targets {
        match target.address {
            SERVER_A => target.name = "Cloudflare".to_owned(),
            SERVER_B => target.name = "Google".to_owned(),
            _ => {}
        }
    }
    Home::new(targets)
}

/// A line like many: the nearest public server stands next door, the other one far away.
fn next_door() -> Home {
    let mut home = usual();
    home.world.net.nearest_ms = 5.0;
    home
}

/// Everything the line shows between two times.
fn line(timeline: &Timeline, from: i64, to: i64) -> Vec<f64> {
    let within = timeline.points.iter().filter(|p| p.at >= from && p.at < to);
    within.filter_map(|p| p.ms).collect()
}

fn lanes(timeline: &Timeline) -> Vec<&[Lane]> {
    timeline.spans.iter().map(|s| &s.lanes[..]).collect()
}

#[test]
fn a_quiet_time_is_a_calm_line() {
    let mut home = usual();
    home.world.run(600.0);
    home.save();
    let shown = home.all(SECOND);
    assert_eq!((shown.from, shown.to), (home.begun, home.now()));
    assert_eq!(shown.step_ms, SECOND);
    assert!(shown.points.len() >= 598, "{}", shown.points.len());
    assert!(
        shown.spans.is_empty() && shown.voids.is_empty(),
        "{shown:#?}"
    );
    let mut without = 0;
    for point in &shown.points {
        assert_eq!(point.lost, 0);
        // A long packet says nothing about the usual ones, and the next ping may take a little
        // longer than a second to come.
        let Some(ms) = point.ms else {
            without += 1;
            continue;
        };
        assert!((40.0..80.0).contains(&ms), "{point:?}");
        assert!(point.high_ms.unwrap() >= ms && point.worst_ms >= point.high_ms);
    }
    assert!(without * 3 <= shown.points.len(), "{without}");
    let usual = shown.usual_ms.unwrap();
    assert!((40.0..42.0).contains(&usual), "{usual}");
    let rows: Vec<Lane> = shown.rows.iter().map(|r| r.lane).collect();
    use Lane::{Game, Pc, PcRouter, Provider, RouterProvider};
    assert_eq!(rows, [Pc, PcRouter, RouterProvider, Provider, Game]);
}

#[test]
fn the_line_does_not_jump_between_the_public_servers() {
    // In the first minute, nobody knows yet what is usual.
    for seconds in [50.0, 900.0] {
        let mut home = next_door();
        home.world.net.stray_loss = 0.03;
        home.world.run(seconds);
        home.save();
        for step in [1, 2, 5, 10, 60].map(|s| s * SECOND) {
            let shown = home.all(step);
            let line = line(&shown, i64::MIN, i64::MAX);
            assert!(line.len() * 3 >= shown.points.len() * 2, "{seconds} {step}");
            let near = |ms: &f64| (5.0..9.0).contains(ms);
            assert!(line.iter().all(near), "{seconds} {step}: {line:?}");
        }
    }
}

#[test]
fn another_server_goes_on_with_the_line_when_the_nearest_is_silent() {
    let mut home = next_door();
    home.world.run(300.0);
    let silent = home.now();
    home.world.net.faults = vec![Fault::ServerDown(SERVER_A)];
    home.world.run(60.0);
    let slow = home.now();
    let delay = Fault::Delay(Segment::Provider, 100.0);
    home.world.run_with(delay, 60.0);
    let better = home.now();
    home.world.net.faults.clear();
    home.world.run(60.0);
    home.save();
    let shown = home.all(SECOND);
    for (from, to) in [(home.begun, slow), (better + SECOND, home.now())] {
        let line = line(&shown, from, to);
        // The replies from far away vary a little more.
        let calm = !line.is_empty() && line.iter().all(|ms| (5.0..15.0).contains(ms));
        assert!(calm, "{line:?}");
    }
    // It is not known what the nearest one would have said, but the way there got as much longer.
    let slowly = line(&shown, slow + SECOND, better - 10 * SECOND);
    assert!(slowly.len() > 35, "{slowly:?}");
    assert!(slowly.iter().all(|ms| (65.0..145.0).contains(ms)));
    // The page draws the line through where nothing is known for a moment.
    let known = shown
        .points
        .iter()
        .filter(|p| p.at >= silent && p.ms.is_some());
    let known: Vec<i64> = known.map(|p| p.at).collect();
    assert!(known.windows(2).all(|w| w[1] - w[0] <= 15 * SECOND));
}

#[test]
fn a_fault_is_in_the_row_of_its_place_and_the_line_stops() {
    for (place, lane) in [
        (Segment::PcRouter, Lane::PcRouter),
        (Segment::RouterProvider, Lane::RouterProvider),
        (Segment::Provider, Lane::Provider),
    ] {
        let mut home = usual();
        home.world.run(300.0);
        let cut = home.now();
        home.world.run_with(Fault::Cut(place), 60.0);
        let mended = home.now();
        home.world.run(120.0);
        home.save();
        let shown = home.all(SECOND);
        assert_eq!(lanes(&shown), [[lane]]);
        let span = &shown.spans[0];
        assert!((span.start - cut).abs() < 1_500, "{span:?}");
        assert!((span.end.unwrap() - mended).abs() < 1_500, "{span:?}");
        assert_eq!((span.count, span.level), (1, Level::High));
        let during = |p: &&timeline::Point| p.at > cut && p.at + SECOND < mended;
        assert!(shown.points.iter().filter(during).all(|p| p.ms.is_none()));
        // An outage is not a time without data.
        assert!(shown.voids.is_empty(), "{:?}", shown.voids);
    }
}

#[test]
fn one_public_server_alone_leaves_no_trace() {
    let mut home = usual();
    home.world.run(120.0);
    home.world.run_with(Fault::ServerDown(SERVER_A), 120.0);
    home.save();
    let shown = home.all(SECOND);
    assert!(shown.spans.is_empty());
    assert!(shown.points.iter().all(|p| p.lost == 0), "{shown:#?}");
    // Every fifth ping is a long one, whose time does not count, and some seconds have none. It also
    // takes a moment until the other server goes on with the line.
    let timed = shown.points.iter().filter(|p| p.ms.is_some()).count();
    assert!((160..200).contains(&timed), "{timed}");
}

#[test]
fn sleep_is_a_hole_and_no_outage() {
    let mut home = usual();
    home.world.run(300.0);
    let asleep = home.now();
    home.world.sleep(1_800.0, true);
    let awake = home.now();
    home.world.run(300.0);
    home.save();
    for step in [SECOND, MINUTE] {
        let shown = home.all(step);
        assert!(shown.spans.is_empty());
        assert_eq!(shown.voids.len(), 1, "{:?}", shown.voids);
        let void = &shown.voids[0];
        assert_eq!(void.kind, Absence::Off);
        assert_eq!(void.text, text_ar::gap(GapReason::Sleep));
        assert!((void.start - asleep).abs() < 3 * SECOND, "{void:?}");
        assert!((void.end - awake).abs() < 3 * SECOND, "{void:?}");
    }
}

#[test]
fn blocked_pings_are_no_outage_either() {
    let mut home = usual();
    home.world.run(300.0);
    let blocked = home.now();
    home.world.run_with(Fault::PingsBlocked, 600.0);
    let free = home.now();
    home.world.run(300.0);
    home.save();
    for step in [SECOND, MINUTE] {
        let shown = home.all(step);
        assert!(shown.spans.is_empty(), "{:?}", shown.spans);
        assert_eq!(shown.voids.len(), 1, "{:?}", shown.voids);
        let void = &shown.voids[0];
        assert_eq!(void.kind, Absence::Blocked);
        assert!((void.start - blocked).abs() <= 2 * step, "{void:?}");
        assert!((void.end - free).abs() <= 2 * step, "{void:?}");
    }
}

#[test]
fn what_was_never_recorded_is_not_shown_as_anything() {
    let mut home = usual();
    home.world.run(300.0);
    home.save();
    let now = home.now() + 40 * SECOND;
    let day = timeline::read(&home.store, now - DAY_MS, now, 2 * MINUTE, now).unwrap();
    assert_eq!(day.step_ms, 2 * MINUTE);
    let before = &day.voids[0];
    assert_eq!((before.kind, before.start), (Absence::Before, day.from));
    assert_eq!(before.end, home.begun);
    assert_eq!(day.voids.len(), 1, "{:?}", day.voids);
    // Nothing has come in since then. That is worth a word once it takes too long.
    let closer = timeline::read(&home.store, home.begun, now, SECOND, now).unwrap();
    assert_eq!(closer.voids.len(), 1);
    assert_eq!(closer.voids[0].text, text_ar::NO_DATA);
    assert!((closer.voids[0].start - home.now()).abs() <= 2 * SECOND);
    let soon = home.now() + 10 * SECOND;
    let soon = timeline::read(&home.store, home.begun, soon, SECOND, soon).unwrap();
    assert!(soon.voids.is_empty(), "{:?}", soon.voids);

    let nothing = Store::in_memory().unwrap();
    let empty = timeline::read(&nothing, now - DAY_MS, now, MINUTE, now).unwrap();
    assert!(empty.points.is_empty() && empty.usual_ms.is_none());
    assert_eq!(empty.voids.len(), 1);
    assert_eq!(empty.voids[0].kind, Absence::Before);
}

#[test]
fn minutes_tell_the_same_as_the_pings_they_were_made_of() {
    let mut home = usual();
    home.world.run(600.0);
    home.world
        .run_with(Fault::Delay(Segment::Provider, 100.0), 300.0);
    home.world.run(90.0);
    home.save();
    let shown = home.all(MINUTE);
    assert_eq!(shown.points.len(), 17, "the last two are not over yet");
    for (i, point) in shown.points.iter().enumerate() {
        let ms = point.ms.unwrap();
        let slow = (10..15).contains(&i);
        assert_eq!(ms > 100.0, slow, "{i}: {point:?}");
        assert!(i == 16 || point.sent >= 59, "{i}: {point:?}");
    }
    let several = home.all(5 * MINUTE);
    assert_eq!(several.points.len(), 4);
    assert!(several.points[2].ms.unwrap() > 100.0);
    assert_eq!(several.points[0].sent, 300);
}

#[test]
fn after_a_week_only_the_minutes_are_left() {
    let mut home = usual();
    home.world.run(150.0);
    let felt = home.now();
    home.world.mark();
    home.world.run(1_050.0);
    home.save();
    let later = home.begun + 5 * MINUTE + KEEP_RAW_MS;
    home.store.flush(later).unwrap();
    let old = |from, to| timeline::read(&home.store, from, to, SECOND, later).unwrap();
    let shown = old(home.begun, home.now());
    assert_eq!(shown.step_ms, MINUTE);
    assert_eq!(shown.points.len(), 20);
    // What is not that old can still be seen from close by.
    let rest = old(home.begun + 5 * MINUTE, home.now());
    assert_eq!(rest.step_ms, SECOND);
    assert!(rest.points.len() > 890, "{}", rest.points.len());

    // Every ping around a felt moment stays. A little later, the minute tells more than their end.
    let look = |at| look(&home.store, at, later).unwrap();
    assert!(look(felt).devices.iter().all(|d| d.pings.len() > 55));
    for at in [home.begun + MINUTE, felt + 40 * SECOND] {
        let look = look(at);
        assert_eq!(look.title, text_ar::WAS_FINE);
        assert_eq!(look.devices.len(), 5);
        for device in look.devices {
            assert!(device.pings.is_empty(), "{device:?}");
            assert!((59..=61).contains(&device.sent), "{device:?}");
        }
    }
}

#[test]
fn faults_that_the_chart_cannot_show_apart_become_one() {
    let mut home = usual();
    home.world.run(300.0);
    for _ in 0..5 {
        home.world
            .run_with(Fault::Cut(Segment::RouterProvider), 5.0);
        home.world.run(25.0);
    }
    home.world
        .run_with(Fault::Cut(Segment::RouterProvider), 40.0);
    home.world.run(30.0);
    home.save();
    let close = home.all(SECOND);
    assert_eq!(close.spans.len(), 6, "{:#?}", close.spans);
    let far = home.all(2 * MINUTE);
    assert_eq!(lanes(&far), [[Lane::RouterProvider]]);
    let all = &far.spans[0];
    assert_eq!(all.count, 6);
    assert_eq!(
        (all.start, all.end),
        (close.spans[0].start, close.spans[5].end)
    );
    // It speaks of the longest one.
    let longest = &close.spans[5].text;
    assert!(all.text.ends_with(&longest[..]), "{}", all.text);
    assert!(all.text.starts_with("6 أعطال متقاربة"), "{}", all.text);
}

#[test]
fn a_fault_that_goes_on_has_no_end() {
    let mut home = usual();
    home.world.run(120.0);
    home.world.run_with(Fault::Cut(Segment::Provider), 30.0);
    home.save();
    let shown = home.all(SECOND);
    assert_eq!(shown.spans.len(), 1);
    assert_eq!(shown.spans[0].end, None);
    assert_eq!(home.look(home.now() - 5 * SECOND).period.unwrap().end, None);
}

#[test]
fn an_unclear_place_takes_more_than_one_row() {
    let mut home = usual();
    home.world
        .net
        .faults
        .push(Fault::IgnoresPing(Role::Provider));
    home.world.run(120.0);
    home.world.run_with(Fault::Cut(Segment::Provider), 30.0);
    home.world.run(30.0);
    home.save();
    let shown = home.all(SECOND);
    assert_eq!(lanes(&shown), [[Lane::RouterProvider, Lane::Provider]]);
    assert_eq!(shown.spans[0].level, Level::Low);
}

#[test]
fn an_intermediate_router_has_its_rows() {
    let mut home = Home::new(targets(true, false));
    home.world.run(120.0);
    home.world
        .run_with(Fault::Cut(Segment::MiddleProvider), 30.0);
    home.world.run(30.0);
    home.save();
    let shown = home.all(SECOND);
    let rows: Vec<Lane> = shown.rows.iter().map(|r| r.lane).collect();
    use Lane::{Game, MiddleProvider, Pc, PcRouter, Provider, RouterMiddle, RouterProvider};
    let wanted = [Pc, PcRouter, RouterMiddle, MiddleProvider, Provider, Game];
    assert_eq!(rows, wanted);
    assert_eq!(lanes(&shown), [[MiddleProvider]]);
    // Whoever takes it out of the route later still finds the fault on the cable.
    home.store.set_targets(&targets(false, false)).unwrap();
    let shown = home.all(SECOND);
    assert_eq!(shown.rows.len(), 5);
    assert_eq!(lanes(&shown), [[RouterProvider]]);
}

#[test]
fn what_this_pc_does_to_the_line_is_its_own_row() {
    let mut home = usual();
    home.world.load = Some(Load::default());
    home.world.run(120.0);
    home.world.load = Some(Load {
        down_kbps: 45_000.0,
        heaviest: Some(Share {
            program: "steam.exe".into(),
            amount: 44_000.0,
        }),
        ..Load::default()
    });
    let slow = Fault::Delay(Segment::RouterProvider, 90.0);
    home.world.run_with(slow, 30.0);
    let at = home.now() - 10 * SECOND;
    home.world.load = Some(Load::default());
    home.world.run(60.0);
    home.save();
    assert_eq!(lanes(&home.all(SECOND)), [[Lane::Pc]]);
    let said = home.look(at);
    assert!(said.title.contains("والسبب تحميل على جهازك"), "{said:#?}");
    assert!(said.pc.unwrap().contains("steam.exe"));
}

#[test]
fn names_have_a_row_only_after_they_failed() {
    let mut home = usual();
    home.world.run(60.0);
    home.world.run_with(Fault::DnsDown, 90.0);
    home.world.run(60.0);
    home.save();
    let shown = home.all(SECOND);
    assert_eq!(shown.rows.last().unwrap().lane, Lane::Dns);
    assert_eq!(lanes(&shown), [[Lane::Dns]]);
    // Pings went on, so nothing was blocked.
    assert!(shown.voids.is_empty());

    // When all has been well for a week, the row is only there for those who go back.
    let end = home.now();
    let row_at = |now: i64| {
        let shown = timeline::read(
            &home.store,
            now - 10 * MINUTE,
            now,
            SECOND,
            end + 8 * DAY_MS,
        );
        shown.unwrap().rows.iter().any(|row| row.lane == Lane::Dns)
    };
    assert!(row_at(end));
    assert!(!row_at(end + 8 * DAY_MS));
}

fn play(home: &mut Home) {
    home.world.engine.set_mode(home.world.now, Mode::Match);
    home.store.note_game(true, home.world.now.wall).unwrap();
    home.world.play(Some(GAME));
    home.world.run(120.0);
}

#[test]
fn a_felt_moment_is_a_flag_with_its_reason() {
    let mut home = usual();
    play(&mut home);
    home.world
        .run_with(Fault::Cut(Segment::RouterProvider), 1.5);
    home.world.run(1.0);
    let at = home.now();
    home.world.mark();
    home.world.run(60.0);
    home.save();
    let shown = home.all(SECOND);
    assert_eq!(shown.flags.len(), 1);
    let flag = &shown.flags[0];
    assert_eq!(
        (flag.at, &flag.lanes[..]),
        (at, &[Lane::RouterProvider][..])
    );
    assert!(flag.level >= Some(Level::Medium));
    assert_eq!((shown.games.len(), shown.matches.len()), (1, 1));
    assert_eq!(shown.games[0].end, None);

    let said = home.look(at);
    assert_eq!(said.title, flag.text);
    assert_eq!(said.tone, Tone::Bad);
    assert!(
        said.details.iter().any(|d| d.contains("متتالية")),
        "{said:#?}"
    );
    // It interrupted the game for as long.
    let longest = said.waits.iter().map(|w| w.ms).max().unwrap();
    assert!((1_400..1_700).contains(&longest), "{longest}");
}

#[test]
fn a_look_at_a_fault_shows_where_the_answers_stop() {
    let mut home = usual();
    home.world.run(300.0);
    let cut = home.now();
    home.world
        .run_with(Fault::Cut(Segment::RouterProvider), 20.0);
    home.world.run(100.0);
    home.save();
    let at = cut + 10 * SECOND;
    let said = home.look(at);
    assert!(said.title.starts_with("انقطاع من الكبل"), "{}", said.title);
    assert_eq!((said.tone, said.level), (Tone::Bad, Some(Level::High)));
    let period = said.period.unwrap();
    assert!(period.start <= at && period.end.unwrap() >= at);
    let roles: Vec<Role> = said.devices.iter().map(|d| d.role).collect();
    use Role::{Game, Internet, Provider, Router};
    assert_eq!(roles, [Router, Provider, Internet, Internet, Game]);
    for device in &said.devices {
        let fine = device.role == Router;
        let lost = if fine { 0..1 } else { 19..22 };
        assert!(lost.contains(&device.lost), "{device:?}");
        assert_eq!(device.pings.len() as u32, device.sent);
        assert!((58..62).contains(&device.sent), "{}", device.sent);
        for ping in &device.pings {
            assert!((said.from..said.to).contains(&ping.at));
            assert!(!ping.late);
        }
    }
    assert_eq!(
        (said.previous, said.next),
        (None, None),
        "it is the only one"
    );
}

#[test]
fn a_look_at_a_slow_time_shows_every_ping_that_came_late() {
    let mut home = usual();
    home.world.run(300.0);
    home.world
        .run_with(Fault::Delay(Segment::Provider, 100.0), 90.0);
    let at = home.now() - 45 * SECOND;
    home.save();
    let devices = home.look(at).devices;
    let late = |d: &blackbox_core::look::Device| d.pings.iter().filter(|p| p.late).count();
    for device in &devices {
        let behind = matches!(device.role, Role::Internet | Role::Game);
        // The long ones, too.
        let all = if behind { device.pings.len() } else { 0 };
        assert_eq!(late(device), all, "{}", device.name);
    }
}

#[test]
fn a_look_at_a_quiet_moment_says_so() {
    let mut home = usual();
    home.world.run(300.0);
    let cut = home.now();
    home.world.run_with(Fault::Cut(Segment::Provider), 20.0);
    home.world.run(100.0);
    home.save();
    let said = home.look(home.begun + 100 * SECOND);
    assert_eq!(
        (&said.title[..], said.tone),
        (text_ar::WAS_FINE, Tone::Good)
    );
    assert!(
        said.details[0].contains("لم تضع أي حزمة إلى الإنترنت"),
        "{said:#?}"
    );
    assert_eq!(said.previous, None);
    let next = said.next.unwrap();
    assert!(
        (next - cut - 10 * SECOND).abs() < 2 * SECOND,
        "in its middle"
    );
    // Shortly before the outage all was well, and what it swallowed later does not change that.
    let said = home.look(cut - 5 * SECOND);
    assert_eq!(said.title, text_ar::WAS_FINE);
    assert!(said.devices.last().unwrap().lost > 10);
}

#[test]
fn a_look_can_go_from_one_trouble_to_the_next() {
    let mut home = usual();
    home.world.run(120.0);
    let mut cuts = Vec::new();
    for _ in 0..3 {
        cuts.push(home.now());
        home.world.run_with(Fault::Cut(Segment::Provider), 10.0);
        home.world.run(120.0);
    }
    // The last one is too long to be seen as a whole, so its beginning counts.
    let long = home.now();
    home.world.run_with(Fault::Cut(Segment::Provider), 300.0);
    home.world.run(60.0);
    home.save();
    let near = |a: Option<i64>, b: i64| (a.unwrap() - b).abs() < 2 * SECOND;
    let mut at = home.begun;
    for cut in cuts {
        at = home.look(at).next.unwrap();
        assert!(near(Some(at), cut + 5 * SECOND), "{at} {cut}");
        assert_eq!(home.look(at).tone, Tone::Bad);
    }
    let in_the_middle = home.look(long + 150 * SECOND);
    assert_eq!(in_the_middle.next, None);
    assert_eq!(in_the_middle.previous, Some(at));
    assert!(near(home.look(at).next, long));
}

#[test]
fn the_way_from_one_trouble_to_the_next_ends_and_leaves_none_out() {
    let mut home = usual();
    home.world.run(120.0);
    home.world.run_with(Fault::Cut(Segment::Provider), 60.0);
    home.world.run(120.0);
    home.save();
    let example = home.store.incidents(1).unwrap().pop().unwrap();
    // One begins where another one ends, one lies within another, and somebody pressed the key.
    let faults = [(300, 400), (400, 410), (410, 500), (600, 900), (700, 704)];
    for (key, (start, end)) in (100..).zip(faults) {
        let fault = Incident {
            key,
            start: home.begun + start * SECOND,
            end: Some(home.begun + end * SECOND),
            ..example.clone()
        };
        let record = Record::Incident(Change::Write(fault));
        home.store.apply(Effect::Store(record));
    }
    let felt = Moment {
        at: home.begun + 800 * SECOND,
        verdict: None,
    };
    let record = Record::Moment(Box::new(felt));
    home.store.apply(Effect::Store(record));
    home.store.flush(home.now()).unwrap();

    let now = home.begun + 1_000 * SECOND;
    let look = |at| look(&home.store, at, now).unwrap();
    let first = example.start;
    let places = [300, 405, 410, 600, 702, 800].map(|s| home.begun + s * SECOND);
    let forwards = std::iter::successors(look(home.begun).next, |at| look(*at).next);
    let mut forwards: Vec<i64> = forwards.take(20).collect();
    assert_eq!(forwards, [&[first], &places[..]].concat());
    // Each of them is shown when it has its turn, and not another one that lasted as long.
    let periods = places.map(|at| look(at).period.unwrap().start - home.begun);
    assert_eq!(periods, [300, 400, 410, 600, 700, 600].map(|s| s * SECOND));

    let backwards = std::iter::successors(look(now).previous, |at| look(*at).previous);
    let backwards: Vec<i64> = backwards.take(20).collect();
    forwards.reverse();
    assert_eq!(backwards, forwards);
}

#[test]
fn a_look_at_nothing_says_why() {
    let mut home = usual();
    home.world.run(120.0);
    home.world.sleep(600.0, true);
    home.world.run(120.0);
    home.world.run_with(Fault::PingsBlocked, 600.0);
    home.save();
    let title = |at| home.look(at).title;
    assert_eq!(title(home.begun - MINUTE), text_ar::NOT_YET);
    let asleep = home.look(home.begun + 400 * SECOND);
    assert_eq!(asleep.title, text_ar::gap(GapReason::Sleep));
    assert_eq!(asleep.tone, Tone::Waiting);
    let period = asleep.period.unwrap();
    assert!((period.end.unwrap() - period.start - 600 * SECOND).abs() < 3 * SECOND);
    let blocked = home.look(home.now() - 100 * SECOND);
    assert_eq!(blocked.title, text_ar::BLOCKED_THEN);
    assert_eq!(blocked.tone, Tone::Doubt);

    let nothing = Store::in_memory().unwrap();
    assert_eq!(look(&nothing, 0, 0).unwrap().title, text_ar::NOT_YET);
}

#[test]
fn a_few_lost_packets_are_not_called_a_fault() {
    let mut home = usual();
    home.world.run(300.0);
    let at = home.now();
    home.world.net.stray_loss = 1.0;
    home.world.run(0.3);
    home.world.net.stray_loss = 0.0;
    home.world.run(60.0);
    home.save();
    let shown = home.all(SECOND);
    assert!(shown.spans.is_empty(), "{:?}", shown.spans);
    let said = home.look(at);
    assert_eq!(said.title, text_ar::WAS_FINE, "{said:#?}");
}

#[test]
fn a_look_speaks_about_the_same_server_as_the_line() {
    let mut home = next_door();
    home.world.run(300.0);
    let at = home.now();
    home.world.run(60.0);
    // The nearest one loses a packet, which the other one does not.
    home.world.net.faults = vec![Fault::ServerDown(SERVER_A)];
    home.world.run(0.9);
    home.world.net.faults.clear();
    home.world.run(60.0);
    // Then it leaves many unanswered, and still nothing is wrong with the line.
    let alone = home.now();
    home.world.net.faults = vec![Fault::ServerDown(SERVER_A)];
    home.world.run(12.0);
    home.world.net.faults.clear();
    home.world.run(60.0);
    home.save();

    let said = |at: i64| {
        let said = home.look(at);
        assert_eq!(said.title, text_ar::WAS_FINE, "{said:#?}");
        // The table below it has the same number.
        let outside = said.devices.iter().filter(|d| d.role == Role::Internet);
        let nearest = outside.filter_map(|d| d.median_ms).fold(1e3, f64::min);
        let sentence = said.details[0].clone();
        assert!(nearest < 6.0, "{nearest}");
        let ping = format!("{} ms", format!("{nearest:.1}").trim_end_matches(".0"));
        assert!(sentence.contains(&ping), "{ping} in {sentence}");
        sentence
    };
    let calm = said(at);
    assert!(calm.contains("لم تضع أي حزمة"), "{calm}");
    let one = said(at + 60 * SECOND);
    assert!(one.contains("ضاعت حزمة واحدة من"), "{one}");
    assert!(one.contains("Cloudflare"), "{one}");
    let many = said(alone);
    assert!(many.contains("وحده، فالسبب عنده لا في خطك"), "{many}");
}
