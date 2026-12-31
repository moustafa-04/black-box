//! The way from the PC to the game server, link by link, as the window draws it.
//!
//! It repeats what the headline says and adds nothing to it: the link that is marked is the one
//! that the sentence blames.

use crate::diagnosis::{links_before, FaultKind, Segment};
use crate::engine::{FindingView, Snapshot, State, StationView};
use crate::model::Role;
use crate::runner::Listening;
use crate::text::{self, Quantity};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    Good,
    /// The fault is here.
    Bad,
    /// The fault may be here.
    Doubt,
    /// It suffers from the fault before it.
    Behind,
    /// There is nothing to say about it, or not yet.
    Unknown,
}

/// The kind of damage. Each one is drawn differently, so that nobody has to tell colors apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Harm {
    Cut,
    Loss,
    Delay,
}

/// One link and the device at its far end.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Leg {
    pub role: Role,
    pub name: String,
    pub condition: Condition,
    pub harm: Option<Harm>,
    pub says: String,
    /// How long the device takes to answer, or how bad the damage is.
    pub value: Option<Quantity>,
    /// Something about the device itself.
    pub remark: Option<String>,
    /// The remark is about a fault.
    pub trouble: bool,
}

/// `listening` tells how it stands with the game's own packets.
pub fn legs(snapshot: &Snapshot, listening: Listening) -> Vec<Leg> {
    let chain: Vec<&StationView> = stations(snapshot, Role::is_chain);
    let roles: Vec<Role> = chain.iter().map(|s| s.target.role).collect();
    let servers = stations(snapshot, |r| r == Role::Internet);
    let game = stations(snapshot, |r| r == Role::Game);

    let mut links: Vec<(Vec<Segment>, Leg)> = chain
        .iter()
        .enumerate()
        .map(|(i, s)| (links_before(&roles, i), leg(s.target.role, &[*s])))
        .collect();
    links.push((
        links_before(&roles, chain.len()),
        leg(Role::Internet, &servers),
    ));
    let heard = snapshot.server.is_some();
    let last = game_leg(&game, heard, listening);
    links.push((vec![Segment::Game], last));

    // A failing name service is no fault of any link.
    let fault = snapshot
        .finding
        .as_ref()
        .filter(|f| f.kind != FaultKind::Dns);
    match (snapshot.state, fault) {
        (State::Disconnected, _) => mark(&mut links, &[Segment::PcRouter], |leg| {
            leg.condition = Condition::Bad;
            leg.harm = Some(Harm::Cut);
            leg.says = text::unlinked(snapshot.link.state).to_owned();
            leg.value = None;
        }),
        (State::Problem | State::Uncertain, Some(finding)) => {
            let certain = snapshot.state == State::Problem && text::known_place(finding).is_some();
            mark(&mut links, &finding.segments, |leg| {
                leg.condition = if certain {
                    Condition::Bad
                } else {
                    Condition::Doubt
                };
                leg.harm = Some(harm(finding));
                leg.says = text::damage(finding, certain).to_owned();
                leg.value = text::extent(finding);
            });
        }
        // It works again, but this is where one would look first.
        (State::Settling, Some(finding)) => {
            let says = match text::known_place(finding) {
                Some(_) => text::was_here(),
                None => text::may_have_been_here(),
            };
            let hit = |link: &&mut (Vec<Segment>, Leg)| {
                link.0.iter().any(|s| finding.segments.contains(s))
            };
            for (_, leg) in links.iter_mut().filter(hit) {
                leg.condition = Condition::Doubt;
                leg.says = says.to_owned();
            }
        }
        // The way to the login page itself is measured like any other.
        (State::SignIn, _) => {
            let beyond = |link: &&mut (Vec<Segment>, Leg)| {
                matches!(link.1.role, Role::Internet | Role::Game)
            };
            for (_, leg) in links.iter_mut().filter(beyond) {
                leg.condition = Condition::Unknown;
                leg.says = text::unjudged(State::SignIn).to_owned();
                leg.value = None;
            }
        }
        (State::Healthy | State::Problem | State::Settling, _) => {}
        (state, _) => {
            for (_, leg) in &mut links {
                leg.condition = Condition::Unknown;
                leg.says = text::unjudged(state).to_owned();
                if state != State::Collecting {
                    leg.value = None;
                }
            }
        }
    }

    let mut legs: Vec<Leg> = links.into_iter().map(|(_, leg)| leg).collect();
    let finding = snapshot.finding.as_ref();
    if let Some(names) = finding.filter(|f| f.kind == FaultKind::Dns) {
        if let Some(internet) = legs.iter_mut().find(|l| l.role == Role::Internet) {
            internet.remark = Some(text::names_trouble(names.added_ms.is_some()).to_owned());
            internet.trouble = true;
        }
    }
    legs
}

fn stations(snapshot: &Snapshot, wanted: impl Fn(Role) -> bool) -> Vec<&StationView> {
    let all = snapshot.stations.iter();
    all.filter(|s| wanted(s.target.role)).collect()
}

/// A link as it looks while nothing is wrong with it.
fn leg(role: Role, ends: &[&StationView]) -> Leg {
    let name = match ends {
        [one] if role != Role::Internet => one.target.name.clone(),
        _ => text::role(role).to_owned(),
    };
    let silent = ends.iter().all(|s| s.silent);
    // Of several servers the fastest one shows best what the line can do.
    let answer = ends.iter().filter_map(|s| s.recent_us).min();
    // Nobody can say anything about the game server before there is a game. The link to a device
    // that ignores pings is known to work, because those behind it answer.
    let measured = !ends.is_empty() && (role != Role::Game || !silent);
    // A game server counts as silent until it answers, but at first it was hardly asked.
    let asked = ends
        .iter()
        .any(|s| role != Role::Game || s.figures.lost >= 3);
    Leg {
        role,
        name,
        condition: if measured {
            Condition::Good
        } else {
            Condition::Unknown
        },
        harm: None,
        says: if measured {
            text::link_fine().to_owned()
        } else {
            text::not_measured(Listening::Off).to_owned()
        },
        value: answer.map(text::reply_time),
        remark: (silent && asked).then(|| text::ignores_ping().to_owned()),
        trouble: false,
    }
}

/// The link to the game server. If the game's own packets are heard, there is no need for pings to
/// know that it works.
fn game_leg(ends: &[&StationView], heard: bool, listening: Listening) -> Leg {
    let mut leg = leg(Role::Game, ends);
    let stand_in = ends.iter().any(|s| s.stand_in && !s.silent);
    if heard {
        leg.condition = Condition::Good;
        leg.says = text::link_fine().to_owned();
    } else if leg.condition == Condition::Unknown {
        leg.says = text::not_measured(listening).to_owned();
    }
    if stand_in {
        leg.name = text::role(Role::Game).to_owned();
        leg.remark = Some(text::stand_in().to_owned());
    }
    leg
}

/// Marks the links where the fault is, and everything behind them.
fn mark(links: &mut [(Vec<Segment>, Leg)], places: &[Segment], damage: impl Fn(&mut Leg)) {
    let hit = |link: &(Vec<Segment>, Leg)| link.0.iter().any(|s| places.contains(s));
    let hits = links.iter().filter(|l| hit(l)).count();
    let mut passed = false;
    for link in links {
        if hit(link) {
            passed = true;
            damage(&mut link.1);
            if hits > 1 {
                link.1.value = None;
            }
        } else if passed && link.1.condition == Condition::Good {
            link.1.condition = Condition::Behind;
            link.1.says = text::behind().to_owned();
            link.1.value = None;
        }
    }
}

fn harm(finding: &FindingView) -> Harm {
    match finding.kind {
        FaultKind::Outage if !finding.restless => Harm::Cut,
        FaultKind::Delay => Harm::Delay,
        _ => Harm::Loss,
    }
}

/// The number that goes with a fault.
pub(crate) fn size(finding: &FindingView) -> Option<f64> {
    match finding.kind {
        FaultKind::Outage if finding.restless => Some(finding.share_pct),
        FaultKind::Loss | FaultKind::LargeLoss => Some(finding.share_pct),
        FaultKind::Stall => finding.stall_ms.map(f64::from),
        FaultKind::Delay => finding.added_ms,
        FaultKind::Outage | FaultKind::Dns => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{LinkInfo, LinkState};
    use crate::sim::{targets, Fault, World, GAME, QUIET_GAME, SERVER_A};
    use crate::text::{blame, headline};
    use crate::window::Shows;
    use Condition::*;

    fn after(targets: Vec<crate::model::Target>, faults: &[Fault], seconds: f64) -> Snapshot {
        let mut world = World::new(7, targets);
        world.run(90.0);
        world.net.faults.extend(faults);
        world.run(seconds);
        world.engine.snapshot()
    }

    fn legs(snapshot: &Snapshot) -> Vec<Leg> {
        super::legs(snapshot, Listening::Works)
    }

    fn conditions(legs: &[Leg]) -> Vec<Condition> {
        legs.iter().map(|l| l.condition).collect()
    }

    #[test]
    fn a_healthy_path_shows_how_fast_every_device_answers() {
        let legs = legs(&after(targets(true, true), &[], 10.0));
        assert_eq!(
            legs.iter().map(|l| l.role).collect::<Vec<_>>(),
            [
                Role::Router,
                Role::Middle,
                Role::Provider,
                Role::Internet,
                Role::Game
            ]
        );
        assert!(legs.iter().all(|l| l.condition == Good), "{legs:#?}");
        assert!(legs.iter().all(|l| l.says == "سليم" && l.remark.is_none()));
        let shown = |i: usize| legs[i].value.as_ref().unwrap().amount.parse::<f64>();
        assert!(shown(0).unwrap() < 2.0);
        // The faster of the two public servers answers after 40 ms.
        assert!((40.0..46.0).contains(&shown(3).unwrap()), "{legs:#?}");
        assert!((65.0..75.0).contains(&shown(4).unwrap()));
    }

    #[test]
    fn a_game_server_counts_as_measured_as_soon_as_it_is_heard() {
        let mut world = World::new(7, targets(false, true));
        world.net.faults.push(Fault::IgnoresPing(Role::Game));
        world.run(30.0);
        let game = |world: &World| legs(&world.engine.snapshot()).pop().unwrap();
        let before = game(&world);
        assert_eq!(
            (before.condition, &before.says[..]),
            (Unknown, "لا مباراة الآن")
        );
        world.play(Some(GAME));
        world.run(10.0);
        let after = game(&world);
        assert_eq!((after.condition, &after.says[..]), (Good, "سليم"));
        assert_eq!(after.remark.as_deref(), Some("لا يرد على ping"));
        assert_eq!(after.value, None);

        world.net.faults.push(Fault::ServerStalls(2_000, 500));
        world.run(30.0);
        let bad = game(&world);
        assert_eq!((bad.condition, &bad.says[..]), (Bad, "تتوقف حزمه"));
        assert_eq!(bad.harm, Some(Harm::Loss));
        let value = bad.value.unwrap();
        assert_eq!((&value.amount[..], value.unit), ("528", "ms"));
    }

    #[test]
    fn it_says_why_the_way_to_the_game_server_is_not_measured() {
        let snapshot = after(targets(false, false), &[], 10.0);
        for (listening, says) in [
            (Listening::Off, "لا يُقاس الآن"),
            (Listening::Unsupported, "لا يُقاس"),
            (Listening::Missing, "لا يُقاس"),
            (Listening::Fails { error: 5 }, "لا يُقاس"),
            (Listening::Works, "لا مباراة الآن"),
        ] {
            let last = super::legs(&snapshot, listening).pop().unwrap();
            assert_eq!((last.condition, &last.says[..]), (Unknown, says));
        }
    }

    #[test]
    fn a_device_that_stands_in_for_the_server_is_told_apart() {
        let mut world = World::new(7, targets(false, false));
        world.play(Some(QUIET_GAME));
        world.run(10.0);
        let hop = targets(false, true).pop().unwrap();
        world.measure(hop, QUIET_GAME, Shows::Delay);
        world.run(10.0);
        let leg = legs(&world.engine.snapshot()).pop().unwrap();
        assert_eq!(leg.name, "خادم اللعبة");
        assert_eq!(leg.remark.as_deref(), Some("الزمن لأقرب جهاز قبله"));
        assert!(leg.value.is_some());
    }

    #[test]
    fn the_fault_is_marked_and_what_follows_only_suffers() {
        use Segment::*;
        for (fault, expected, says, unit) in [
            (
                Fault::Cut(RouterProvider),
                [Good, Bad, Behind, Behind],
                "مقطوع",
                None,
            ),
            (
                Fault::Loss(PcRouter, 0.3),
                [Bad, Behind, Behind, Behind],
                "تضيع حزم",
                Some("%"),
            ),
            (
                Fault::Delay(Provider, 90.0),
                [Good, Good, Bad, Behind],
                "بطيء",
                Some("ms"),
            ),
            (
                Fault::Delay(Game, 90.0),
                [Good, Good, Good, Bad],
                "بطيء",
                Some("ms"),
            ),
        ] {
            let legs = legs(&after(targets(false, true), &[fault], 30.0));
            assert_eq!(conditions(&legs), expected, "{fault:?} {legs:#?}");
            let bad = legs.iter().find(|l| l.condition == Bad).unwrap();
            assert_eq!(bad.says, says, "{fault:?}");
            assert_eq!(bad.value.as_ref().map(|v| v.unit), unit, "{bad:?}");
            for leg in &legs {
                match leg.condition {
                    Good => assert!(leg.value.is_some() && leg.harm.is_none(), "{leg:?}"),
                    Behind => assert!(leg.value.is_none() && leg.harm.is_none(), "{leg:?}"),
                    _ => assert!(leg.harm.is_some()),
                }
            }
        }
    }

    #[test]
    fn an_unknown_place_is_not_drawn_as_a_certain_one() {
        let mut known = targets(false, true);
        known[1].answers_ping = false;
        let faults = [
            Fault::IgnoresPing(Role::Provider),
            Fault::Loss(Segment::Provider, 0.3),
        ];
        let legs = legs(&after(known, &faults, 40.0));
        assert_eq!(conditions(&legs), [Good, Doubt, Doubt, Behind]);
        assert!(legs[1..3].iter().all(|l| l.says == "ربما هنا"));
        assert!(legs[1..3].iter().all(|l| l.value.is_none()));
    }

    #[test]
    fn a_fault_that_has_just_gone_leaves_its_place_marked() {
        let mut world = World::new(7, targets(false, true));
        world.run(90.0);
        world.run_with(Fault::Cut(Segment::RouterProvider), 20.0);
        world.run(5.0);
        let legs = legs(&world.engine.snapshot());
        assert_eq!(conditions(&legs), [Good, Doubt, Good, Good]);
        assert_eq!(legs[1].says, "كان العطل هنا");
        // It works again.
        assert!(legs[1].harm.is_none() && legs[1].value.is_some());
    }

    #[test]
    fn a_line_that_comes_and_goes_is_not_drawn_as_cut() {
        let mut world = World::new(7, targets(false, true));
        world.run(90.0);
        for _ in 0..3 {
            world.run_with(Fault::Cut(Segment::RouterProvider), 4.0);
            world.run(6.0);
        }
        let legs = legs(&world.engine.snapshot());
        assert_eq!(conditions(&legs), [Good, Bad, Behind, Behind]);
        assert_eq!(legs[1].says, "يتقطع");
        assert_eq!(legs[1].harm, Some(Harm::Loss));
        assert_eq!(legs[1].value.as_ref().unwrap().unit, "%");
    }

    #[test]
    fn a_quiet_device_does_not_break_the_path() {
        let legs = legs(&after(
            targets(false, true),
            &[Fault::IgnoresPing(Role::Provider)],
            60.0,
        ));
        assert_eq!(conditions(&legs), [Good; 4]);
        assert_eq!(legs[1].value, None);
        assert_eq!(legs[1].remark.as_deref(), Some("لا يرد على ping"));
        assert!(!legs[1].trouble);
    }

    #[test]
    fn one_public_server_in_trouble_is_not_the_internet() {
        let legs = legs(&after(
            targets(false, true),
            &[Fault::ServerDown(SERVER_A)],
            40.0,
        ));
        assert_eq!(conditions(&legs), [Good; 4]);
        assert!(legs[2].value.is_some() && legs[2].remark.is_none());
    }

    #[test]
    fn a_failing_name_service_leaves_every_link_whole() {
        let legs = legs(&after(targets(false, true), &[Fault::DnsDown], 60.0));
        assert_eq!(conditions(&legs), [Good; 4]);
        let internet = &legs[2];
        assert_eq!(internet.remark.as_deref(), Some("الـDNS لا يرد"));
        assert!(internet.trouble);
    }

    #[test]
    fn nothing_is_claimed_without_data() {
        let world = World::new(1, targets(false, true));
        let waking = legs(&world.engine.snapshot());
        assert_eq!(conditions(&waking), [Unknown; 4]);
        assert!(waking.iter().all(|l| l.value.is_none()));

        let blocked = legs(&after(targets(false, true), &[Fault::PingsBlocked], 30.0));
        assert_eq!(conditions(&blocked), [Unknown; 4]);
        assert!(blocked.iter().all(|l| l.says == "محجوب"));
    }

    #[test]
    fn a_login_page_leaves_the_way_to_it_alone() {
        let stopped = legs(&after(targets(false, true), &[Fault::SignIn], 30.0));
        assert_eq!(conditions(&stopped), [Good, Good, Unknown, Unknown]);
        assert!(stopped[..2].iter().all(|l| l.value.is_some()));
        assert!(stopped[2..].iter().all(|l| l.says == "ينتظر الدخول"));
    }

    #[test]
    fn a_game_server_that_is_not_known_or_never_answered_is_not_judged() {
        let without = legs(&after(targets(false, false), &[], 10.0));
        assert_eq!(conditions(&without), [Good, Good, Good, Unknown]);
        assert_eq!(without[3].name, "خادم اللعبة");
        assert_eq!(without[3].remark, None);

        let mut world = World::new(3, targets(false, true));
        world.net.faults.push(Fault::IgnoresPing(Role::Game));
        world.run(60.0);
        let silent = legs(&world.engine.snapshot());
        assert_eq!(conditions(&silent), [Good, Good, Good, Unknown]);
        assert!(silent[3].remark.is_some());

        let mut world = World::new(7, targets(false, true));
        world.run(1.0);
        assert_eq!(legs(&world.engine.snapshot())[3].remark, None);
    }

    #[test]
    fn a_pulled_cable_is_drawn_at_the_pc() {
        for (state, says) in [
            (LinkState::Down, "مفصول"),
            (LinkState::NoGateway, "بلا عنوان"),
        ] {
            let mut world = World::new(2, targets(false, true));
            world.run(30.0);
            let link = LinkInfo {
                state,
                ..LinkInfo::default()
            };
            world.engine.on_link(world.now, link);
            world.net.faults.push(Fault::Unplugged);
            world.run(10.0);
            let legs = legs(&world.engine.snapshot());
            assert_eq!(conditions(&legs), [Bad, Behind, Behind, Behind]);
            assert_eq!(legs[0].says, says);
            assert!(legs.iter().all(|l| l.value.is_none()));
        }
    }

    /// The picture and the sentence come from the same verdict, whatever happens.
    #[test]
    fn the_marked_link_is_always_the_one_that_the_sentence_blames() {
        use Segment::*;
        let mut seen = 0;
        for middle in [false, true] {
            let cable = if middle {
                MiddleProvider
            } else {
                RouterProvider
            };
            for place in [PcRouter, cable, Provider, Game] {
                for fault in [
                    Fault::Cut(place),
                    Fault::Loss(place, 0.25),
                    Fault::Delay(place, 80.0),
                ] {
                    let mut world = World::new(11, targets(middle, true));
                    world.run(30.0);
                    world.net.faults.push(fault);
                    for second in 0..60 {
                        if second == 40 {
                            world.net.faults.clear();
                        }
                        world.run(1.0);
                        let snapshot = world.engine.snapshot();
                        let title = headline(&snapshot).title;
                        let legs = legs(&snapshot);
                        let bad: Vec<_> = legs.iter().filter(|l| l.condition == Bad).collect();
                        let named = [PcRouter, RouterMiddle, RouterProvider, MiddleProvider]
                            .into_iter()
                            .chain([Provider, Game])
                            .find(|s| title.ends_with(blame(*s)));
                        assert_eq!(bad.len(), usize::from(named.is_some()), "{title}");
                        if let (Some(place), [leg]) = (named, &bad[..]) {
                            let role = match place {
                                PcRouter => Role::Router,
                                RouterMiddle => Role::Middle,
                                RouterProvider | MiddleProvider => Role::Provider,
                                Provider => Role::Internet,
                                Game | Dns => Role::Game,
                            };
                            assert_eq!(leg.role, role, "{title}");
                            seen += 1;
                        }
                        if title == "ممتاز" {
                            assert!(legs.iter().all(|l| l.condition == Good), "{legs:#?}");
                        }
                    }
                }
            }
        }
        assert!(seen > 500, "{seen}");
    }
}
