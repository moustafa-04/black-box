//! "A zoomable 24-hour timeline. Clicking any moment shows its details."

use blackbox_core::diagnosis::{Level, Segment};
use blackbox_core::look::{look, Look};
use blackbox_core::model::{GapReason, Role, Target};
use blackbox_core::pc::{Load, Share};
use blackbox_core::schedule::Mode;
use blackbox_core::sim::{targets, Fault, World, GAME, SERVER_A};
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
    Home::new(targets(false, true))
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
    for point in &shown.points {
        // The faster one of the two public servers.
        let ms = point.ms.unwrap();
        assert!((40.0..80.0).contains(&ms), "{point:?}");
        assert!(point.high_ms.unwrap() >= ms && point.worst_ms >= point.high_ms);
        assert_eq!(point.lost, 0);
    }
    let usual = shown.usual_ms.unwrap();
    assert!((40.0..42.0).contains(&usual), "{usual}");
    let rows: Vec<Lane> = shown.rows.iter().map(|r| r.lane).collect();
    use Lane::{Game, Pc, PcRouter, Provider, RouterProvider};
    assert_eq!(rows, [Pc, PcRouter, RouterProvider, Provider, Game]);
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
    // Every fifth ping is a long one, whose time does not count.
    let timed = shown.points.iter().filter(|p| p.ms.is_some()).count();
    assert!((200..240).contains(&timed), "{timed}");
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
        assert!((void.start - blocked).abs() <= step, "{void:?}");
        assert!((void.end - free).abs() <= step, "{void:?}");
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
    home.world.run(1_200.0);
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

    let look = look(&home.store, home.begun + MINUTE, later).unwrap();
    assert_eq!(look.title, text_ar::WAS_FINE);
    assert_eq!(look.devices.len(), 5);
    assert!(look
        .devices
        .iter()
        .all(|d| d.pings.is_empty() && d.sent == 60));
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
    assert!(said.details[0].contains("لم تضع أي حزمة"), "{said:#?}");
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
