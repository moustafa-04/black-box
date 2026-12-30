//! "After a match: a timeline with every lag moment and its likely cause. One clear conclusion."

use lagsight_core::diagnosis::{FaultKind, Level, Segment};
use lagsight_core::engine::{Effect, Record};
use lagsight_core::incident::{Change, Incident};
use lagsight_core::model::{Match, Role, Target};
use lagsight_core::pc::{Load, Share};
use lagsight_core::review::{reviews, Review};
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{targets, Fault, Rng, World, GAME};
use lagsight_core::store::Store;
use lagsight_core::text::{whole_session, Tone};
use std::net::SocketAddrV4;

const CABLE: Segment = Segment::RouterProvider;

/// The game runs, and all of this is recorded.
struct Evening {
    world: World,
    store: Store,
}

impl Evening {
    /// With the names that the app gives by itself.
    fn new(seed: u64, middle: bool) -> Evening {
        let named = targets(middle, true).into_iter().map(|t| Target {
            name: match t.role {
                Role::Router => "الراوتر".to_owned(),
                Role::Middle => "الراوتر الوسيط".to_owned(),
                Role::Provider => "MikroTik".to_owned(),
                _ => t.name,
            },
            ..t
        });
        let mut store = Store::in_memory().unwrap();
        let known = store.set_targets(&named.collect::<Vec<_>>()).unwrap();
        let mut world = World::new(seed, known);
        world.net.stray_loss = 0.0;
        world.engine.set_mode(world.now, Mode::Match);
        store.note_game(true, world.now.wall).unwrap();
        Evening { world, store }
    }

    /// Somebody listens to the game's packets, and a match has begun.
    fn playing(seed: u64) -> Evening {
        let mut evening = Evening::new(seed, false);
        evening.world.play(Some(GAME));
        evening.world.run(60.0);
        evening
    }

    /// Several times the same, with calm in between.
    fn suffer(&mut self, times: u32, fault: Fault, seconds: f64, pressed: bool) {
        for _ in 0..times {
            self.world.run_with(fault, seconds);
            self.world.run(0.8);
            if pressed {
                self.world.mark();
            }
            self.world.run(45.0);
        }
    }

    fn all(&mut self) -> Vec<Review> {
        self.world.save(&mut self.store).unwrap();
        reviews(&self.store, self.world.now.wall, 10).unwrap()
    }

    /// What is said once the match and the game are over.
    fn over(mut self) -> Review {
        self.world.play(None);
        let now = self.world.now.wall;
        self.store.note_game(false, now).unwrap();
        let mut all = self.all();
        assert_eq!(all.len(), 1, "{all:#?}");
        all.remove(0)
    }
}

fn load(program: &str, cpu_pct: f64, down_kbps: f64) -> Load {
    let share = |amount| {
        Some(Share {
            program: program.to_owned(),
            amount,
        })
    };
    Load {
        cpu_pct,
        down_kbps,
        up_kbps: 90.0,
        heaviest: share(down_kbps),
        busiest: share(cpu_pct * 0.8),
        ..Load::default()
    }
}

#[test]
fn one_clear_conclusion() {
    let mut evening = Evening::playing(1);
    evening.suffer(4, Fault::Cut(CABLE), 1.0, true);
    evening.suffer(1, Fault::Cut(Segment::Provider), 1.5, true);
    let said = evening.over();
    let wanted = "5 لحظات تأخّر، 4 منها بين الراوتر والـ\u{2068}MikroTik\u{2069}";
    assert_eq!(said.conclusion, wanted, "{said:#?}");
    assert_eq!((said.tone, said.level), (Tone::Bad, Some(Level::High)));
    assert_eq!(said.details[0], "أي من الكبل أو الراوتر الوسيط.");
    assert!(said
        .details
        .contains(&"والباقي: واحدة من المزوّد.".to_owned()));
    let counted: Vec<bool> = said.lags.iter().map(|l| l.counted).collect();
    assert_eq!(counted, [true, true, true, true, false]);
    assert!(said.lags.is_sorted_by_key(|l| l.start));
    assert!(said.end.is_some() && !said.whole_session);
    let advice = said.advice.unwrap();
    assert_eq!(advice.title, "الحل المقترح");
    // Short cuts speak for a weak cable. The one lag that came from the provider does not matter.
    assert!(advice.steps[0].text.starts_with("افحص الكبل"), "{advice:?}");
}

#[test]
fn a_calm_match_is_praised() {
    let mut evening = Evening::playing(2);
    evening.world.run(200.0);
    let said = evening.over();
    assert_eq!(said.conclusion, "لا لحظات تأخّر");
    assert_eq!((said.tone, said.level), (Tone::Good, None));
    assert!(said.lags.is_empty());
    assert_eq!(said.advice, None);
}

#[test]
fn a_glance_at_the_menu_is_no_match() {
    let mut evening = Evening::new(3, false);
    evening.world.run(40.0);
    evening
        .store
        .note_game(false, evening.world.now.wall)
        .unwrap();
    assert_eq!(evening.all(), []);
}

#[test]
fn what_was_felt_counts_even_if_all_is_well() {
    let mut evening = Evening::playing(4);
    for _ in 0..3 {
        evening.world.mark();
        evening.world.run(40.0);
    }
    let said = evening.over();
    assert_eq!(
        said.conclusion,
        "3 لحظات تأخّر، والقياسات كانت سليمة فيها كلها"
    );
    assert_eq!((said.tone, said.level), (Tone::Doubt, None));
    assert!(said.lags.iter().all(|l| l.felt && !l.counted));

    // One with a reason does not explain the others.
    let mut evening = Evening::playing(4);
    evening.suffer(1, Fault::Cut(CABLE), 2.0, true);
    evening.world.mark();
    evening.world.run(40.0);
    let said = evening.over();
    assert!(
        said.conclusion.starts_with("لحظتا تأخّر، واحدة منهما بين")
            && said.conclusion.ends_with("وواحدة بلا سبب ظاهر"),
        "{said:#?}"
    );
}

#[test]
fn a_fault_and_the_key_make_one_lag() {
    let mut evening = Evening::playing(5);
    evening.suffer(2, Fault::Cut(CABLE), 3.0, true);
    evening.suffer(1, Fault::Cut(CABLE), 3.0, false);
    let said = evening.over();
    let felt: Vec<bool> = said.lags.iter().map(|l| l.felt).collect();
    assert_eq!(felt, [true, true, false], "{said:#?}");
}

#[test]
fn what_a_game_does_not_need_is_left_out() {
    let mut evening = Evening::playing(6);
    evening.world.run_with(Fault::DnsDown, 150.0);
    evening.world.run_with(Fault::LargeLoss(CABLE, 0.6), 150.0);
    evening.world.run(60.0);
    let kinds = evening.world.incidents.values().map(|i| i.kind);
    assert_eq!(kinds.count(), 2, "both have been noticed");
    let said = evening.over();
    assert_eq!(said.lags, [], "{said:#?}");
}

#[test]
fn doubtful_alone_but_clear_together() {
    let mut evening = Evening::playing(7);
    evening.suffer(10, Fault::Cut(Segment::Game), 0.8, true);
    let said = evening.over();
    let doubtful = said.lags.iter().filter(|l| l.level == Some(Level::Low));
    assert!(doubtful.count() >= 5, "{said:#?}");
    assert_eq!(
        said.conclusion,
        "10 لحظات تأخّر، كلها من خادم اللعبة أو طريقه"
    );
    assert!(said.level > Some(Level::Low), "{said:#?}");
    assert!(said.details[0].contains("تكرار المكان"), "{said:#?}");
}

#[test]
fn different_places_are_not_forced_into_one() {
    let mut evening = Evening::playing(8);
    for place in [Segment::PcRouter, CABLE, Segment::Provider] {
        evening.suffer(1, Fault::Cut(place), 2.0, true);
    }
    let said = evening.over();
    assert_eq!(said.conclusion, "3 لحظات تأخّر من أماكن مختلفة");
    assert_eq!(said.advice, None);
    assert_eq!(
        said.details[0],
        "واحدة بين جهازك والراوتر، وواحدة بين الراوتر والـ\u{2068}MikroTik\u{2069}، وواحدة من المزوّد."
    );
    assert!(said.lags.iter().all(|l| !l.counted));
}

#[test]
fn a_visible_middle_makes_it_more_precise() {
    let mut evening = Evening::new(9, true);
    evening.world.play(Some(GAME));
    evening.world.run(60.0);
    evening.suffer(3, Fault::Cut(Segment::MiddleProvider), 2.0, true);
    let said = evening.over();
    assert_eq!(
        said.conclusion,
        "3 لحظات تأخّر، كلها بين الراوتر الوسيط والـ\u{2068}MikroTik\u{2069}"
    );
}

#[test]
fn this_pc_is_only_ever_a_likely_reason() {
    let mut evening = Evening::playing(10);
    for _ in 0..3 {
        evening.world.load = Some(load("chrome.exe", 99.0, 300.0));
        evening.world.run(20.0);
        evening.world.mark();
        evening.world.run(5.0);
        evening.world.load = Some(load("Overwatch.exe", 40.0, 300.0));
        evening.world.run(40.0);
    }
    let said = evening.over();
    assert_eq!(said.conclusion, "3 لحظات تأخّر، كلها بسبب جهازك نفسه");
    let advice = said.advice.unwrap();
    assert!(advice.steps[0].text.contains("chrome.exe"), "{advice:?}");
    assert_eq!(said.level, Some(Level::Medium));

    let mut evening = Evening::playing(11);
    for _ in 0..3 {
        evening.world.load = Some(load("steam.exe", 30.0, 42_000.0));
        evening.world.run_with(Fault::Delay(CABLE, 120.0), 9.0);
        evening.world.load = Some(load("Overwatch.exe", 30.0, 300.0));
        evening.world.mark();
        evening.world.run(60.0);
    }
    let said = evening.over();
    assert_eq!(
        said.conclusion,
        "3 لحظات تأخّر، كلها بسبب تنزيل أو رفع على جهازك"
    );
    assert_eq!(said.level, Some(Level::Medium));
}

#[test]
fn without_the_service_the_whole_session_counts() {
    let mut evening = Evening::new(12, false);
    let begun = evening.world.now.wall;
    evening.world.run(60.0);
    evening.suffer(3, Fault::Cut(CABLE), 2.0, true);
    let running = evening.all().remove(0);
    assert_eq!((running.start, running.end), (begun, None));
    assert_eq!(running.lags.len(), 3);
    assert!(running.whole_session);
    assert!(running.details.contains(&whole_session().to_owned()));
    let now = evening.world.now.wall;
    let said = evening.over();
    assert_eq!((said.start, said.end), (begun, Some(now)));
}

#[test]
fn every_match_is_judged_for_itself() {
    let mut evening = Evening::playing(13);
    evening.suffer(2, Fault::Cut(CABLE), 2.0, true);
    evening.world.play(None);
    // Whoever comes back to the same server sooner goes on with the same match.
    evening.world.run(310.0);
    evening.world.play(Some(GAME));
    evening.world.run(200.0);
    let all = evening.all();
    let lags: Vec<usize> = all.iter().map(|r| r.lags.len()).collect();
    assert_eq!(lags, [0, 2], "the newest comes first");
    assert_eq!(all[0].end, None, "it goes on");
    assert!(all[1].end.unwrap() < all[0].start);
}

/// Every match has the faults that reach into it, also where they reach into another one as well.
#[test]
fn a_fault_belongs_to_every_match_that_it_touches() {
    const MINUTE: i64 = 60_000;
    let at = |minute: i64| 1_800_000_000_000 + minute * MINUTE;
    let mut store = Store::in_memory().unwrap();
    // The clock was set back in the second game, so its matches overlap. The last one goes on.
    let played = [(100, 120), (200, 230), (215, 240), (300, 310)];
    for (start, end) in played {
        store.apply(Effect::Store(Record::Match(Match {
            start: at(start),
            end: at(end),
            server: SocketAddrV4::new(GAME, 26_503),
        })));
    }
    let faults = [
        (10, Some(105)), // hours before the first match
        (110, Some(111)),
        (120, Some(121)), // just when it is over
        (220, Some(221)), // in both
        (220, Some(222)),
        (230, Some(231)), // just when the first of the two is over
        (290, Some(300)), // until the last one begins
        (305, None),
    ];
    for (key, (start, end)) in (1..).zip(faults) {
        let fault = Incident {
            key,
            start: at(start),
            end: end.map(at),
            kind: FaultKind::Outage,
            segments: vec![CABLE],
            level: Level::High,
            confidence: 0.99,
            loss_pct: 100.0,
            added_ms: 0.0,
            hint: None,
            direction: None,
            stall_ms: None,
            usage: None,
        };
        store.apply(Effect::Store(Record::Incident(Change::Write(fault))));
    }
    for (began, closed) in [(99, Some(125)), (199, Some(245)), (299, None)] {
        store.note_game(true, at(began)).unwrap();
        if let Some(closed) = closed {
            store.note_game(false, at(closed)).unwrap();
        }
    }
    store.flush(at(311)).unwrap();

    let told = |now, limit| -> Vec<(i64, bool, Vec<i64>)> {
        let minute = |ms: i64| (ms - at(0)) / MINUTE;
        let all = reviews(&store, now, limit).unwrap().into_iter();
        let lags = |r: &Review| r.lags.iter().map(|l| minute(l.start)).collect();
        all.map(|r| (minute(r.start), r.end.is_none(), lags(&r)))
            .collect()
    };
    let wanted = [
        (300, true, vec![290, 305]),
        (215, false, vec![220, 220, 230]),
        (200, false, vec![220, 220]),
        (100, false, vec![10, 110]),
    ];
    let now = at(311);
    assert_eq!(told(now, 10), wanted);
    for limit in 0..4 {
        assert_eq!(told(now, limit), wanted[..limit as usize]);
    }
}

#[test]
fn a_server_that_falls_silent_is_only_mentioned() {
    let mut evening = Evening::playing(14);
    let fault = Fault::ServerStalls(30_000, 300);
    evening.world.run_with(fault, 240.0);
    let said = evening.over();
    assert_eq!((said.lags.len(), said.tone), (0, Tone::Good), "{said:#?}");
    let mentioned = said.details.iter().any(|d| d.starts_with("سكت الخادم"));
    assert!(mentioned, "{said:#?}");
}

#[test]
fn missing_data_is_admitted() {
    let mut evening = Evening::new(15, false);
    evening.world.run(100.0);
    evening.world.sleep(180.0, true);
    evening.world.run(100.0);
    let said = evening.over();
    let wanted = "لا توجد بيانات عن 3 دقائق من هذا الوقت.".to_owned();
    assert!(said.details.contains(&wanted), "{said:#?}");
    assert_eq!(said.lags, [], "sleep is no lag");
}

/// The user asked for one clear conclusion, so a clear one must not be wrong.
#[test]
fn a_conclusion_without_a_maybe_is_right() {
    let places = [
        (Segment::PcRouter, "بين جهازك والراوتر"),
        (CABLE, "بين الراوتر والـ"),
        (Segment::Provider, "من المزوّد"),
        (Segment::Game, "من خادم اللعبة أو طريقه"),
    ];
    let (mut clear, mut wrong) = (0, Vec::new());
    for seed in 0..80 {
        let mut rng = Rng::new(seed);
        let (weak, words) = places[seed as usize % 4];
        let mut evening = Evening::playing(seed + 100);
        evening.world.net.stray_loss = 0.000_5;
        let times = 2 + (rng.unit() * 5.0) as u32;
        for _ in 0..times {
            // One in five has nothing to do with it.
            let place = match rng.unit() < 0.8 {
                true => weak,
                false => places[(rng.unit() * 4.0) as usize].0,
            };
            let seconds = 0.2 + 1.3 * rng.unit();
            evening.suffer(1, Fault::Cut(place), seconds, rng.unit() < 0.7);
        }
        let said = evening.over();
        let named = said.lags.iter().filter(|l| l.counted).count() * 2 >= times as usize;
        if said.level > Some(Level::Low) && named {
            clear += 1;
            if !said.conclusion.contains(words) {
                wrong.push(said.conclusion);
            }
        }
    }
    assert!(clear >= 40, "only {clear} were clear");
    assert!(
        wrong.len() * 50 <= clear,
        "{clear} clear, wrong: {wrong:#?}"
    );
}
