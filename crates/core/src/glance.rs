//! What the small window during play says. As long as all is well that is the reply time and
//! nothing else, because nobody reads while playing.

use crate::diagnosis::FaultKind;
use crate::engine::{FindingView, Snapshot, State};
use crate::model::Role;
use crate::text::{self, Tone};
use serde::Serialize;

/// How long it says that a moment was noted.
const NOTED_MS: i64 = 3_000;
/// How long after the moment it goes on naming the reason. The first opinion takes four seconds.
const EXPLAINED_MS: i64 = 11_000;
/// A doubt has to last this long. Otherwise a few lost packets would open the window.
const DOUBT_LASTS_MS: i64 = 2_500;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Glance {
    pub tone: Tone,
    /// Milliseconds, measured as close to the game as something answers.
    pub ping: Option<String>,
    /// Where the trouble is, in a word or two.
    pub place: Option<String>,
    /// How bad it is, or what it comes from.
    pub damage: Option<String>,
}

/// Remembers what cannot be told from a single look.
#[derive(Debug, Default)]
pub struct Watcher {
    doubtful_since: Option<i64>,
}

impl Watcher {
    pub fn look(&mut self, snapshot: &Snapshot) -> Glance {
        let glance = judge(snapshot);
        if glance.tone != Tone::Doubt {
            self.doubtful_since = None;
            return glance;
        }
        let since = *self.doubtful_since.get_or_insert(snapshot.at);
        let weak = snapshot.state == State::Uncertain;
        if weak && (0..DOUBT_LASTS_MS).contains(&(snapshot.at - since)) {
            return calm(snapshot, Tone::Good);
        }
        glance
    }
}

fn judge(snapshot: &Snapshot) -> Glance {
    let tone = text::headline(snapshot).tone;
    let now = calm(snapshot, tone);
    let about = |place: String, damage: Option<String>| Glance {
        place: Some(place),
        damage,
        ..now.clone()
    };
    let felt = snapshot.moment.as_ref().map(|m| (m, snapshot.at - m.at));
    if let Some((_, 0..NOTED_MS)) = felt {
        return about(text::noted().to_owned(), None);
    }
    match (snapshot.state, &snapshot.finding) {
        (State::Problem | State::Uncertain | State::Settling, Some(finding)) => {
            let (place, damage) = trouble(snapshot, finding);
            Glance {
                // The last answer says nothing about a line that is dead.
                ping: now.ping.clone().filter(|_| !is_dead(snapshot, finding)),
                ..about(place, damage)
            }
        }
        (State::Disconnected, _) => about(
            text::this_pc().to_owned(),
            Some(text::unlinked(snapshot.link.state).to_owned()),
        ),
        (State::Healthy, _) => match (felt, &snapshot.strained) {
            (Some((moment, 0..EXPLAINED_MS)), _) => match &moment.verdict {
                Some(verdict) => about(text::suspect(verdict), None),
                None => about(text::noted().to_owned(), None),
            },
            (_, Some(load)) => Glance {
                tone: Tone::Doubt,
                ..about(text::this_pc().to_owned(), Some(text::strain(load)))
            },
            _ => now,
        },
        (State::PingBlocked, _) => about(text::blocked().to_owned(), None),
        (State::SignIn, _) => about(text::sign_in().to_owned(), None),
        (state, _) => about(text::unjudged(state).to_owned(), None),
    }
}

fn calm(snapshot: &Snapshot, tone: Tone) -> Glance {
    Glance {
        tone,
        ping: ping(snapshot).map(|us| text::reply_time(us).amount),
        place: None,
        damage: None,
    }
}

/// The game server's reply time. If it does not answer, the internet has to stand in for it.
fn ping(snapshot: &Snapshot) -> Option<u32> {
    let of = |role: Role| {
        let all = snapshot.stations.iter();
        let answering = all.filter(|s| s.target.role == role && !s.silent && !s.down);
        answering.filter_map(|s| s.recent_us).min()
    };
    of(Role::Game).or_else(|| of(Role::Internet))
}

fn is_dead(snapshot: &Snapshot, finding: &FindingView) -> bool {
    let over = snapshot.state == State::Settling;
    finding.kind == FaultKind::Outage && !finding.restless && !over
}

fn trouble(snapshot: &Snapshot, finding: &FindingView) -> (String, Option<String>) {
    let certain = snapshot.state != State::Uncertain;
    let place = match (text::known_place(finding), &finding.segments[..]) {
        (Some(place), _) if certain => text::word(place).to_owned(),
        (_, [place]) => text::perhaps(*place),
        _ => text::unclear().to_owned(),
    };
    if snapshot.state == State::Settling {
        return (place, Some(text::just_over().to_owned()));
    }
    if let Some(usage) = finding.own_traffic().filter(|_| certain) {
        return (text::begin(&text::own_use(usage)), usage.program.clone());
    }
    (place, text::extent_in_short(finding, snapshot.at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnosis::Segment;
    use crate::pc::{Load, Share};
    use crate::schedule::Mode;
    use crate::sim::{targets, Fault, World, GAME};

    struct Play {
        world: World,
        watcher: Watcher,
    }

    impl Play {
        fn new() -> Play {
            Play::with(Vec::new())
        }

        fn with(faults: Vec<Fault>) -> Play {
            let mut world = World::new(7, targets(false, true));
            world.net.stray_loss = 0.0;
            world.net.faults = faults;
            world.engine.set_mode(world.now, Mode::Match);
            world.load = Some(Load::default());
            world.run(120.0);
            Play {
                world,
                watcher: Watcher::default(),
            }
        }

        /// What it says after this time, having looked twice a second.
        fn after(&mut self, seconds: f64) -> Glance {
            for _ in 0..(seconds * 2.0) as u32 {
                self.world.run(0.5);
                self.watcher.look(&self.world.engine.snapshot());
            }
            self.watcher.look(&self.world.engine.snapshot())
        }

        fn during(&mut self, fault: Fault, seconds: f64) -> Glance {
            self.world.net.faults = vec![fault];
            self.after(seconds)
        }
    }

    fn text(glance: &Glance) -> (&str, &str) {
        (
            glance.place.as_deref().unwrap_or(""),
            glance.damage.as_deref().unwrap_or(""),
        )
    }

    #[test]
    fn it_says_no_more_than_the_ping_while_all_is_well() {
        let mut play = Play::new();
        let glance = play.after(1.0);
        assert_eq!(glance.tone, Tone::Good);
        assert_eq!(text(&glance), ("", ""));
        // That of the game server, which is further away than the others.
        let ping: f64 = glance.ping.unwrap().parse().unwrap();
        assert!((65.0..=67.0).contains(&ping), "{ping}");

        let glance = Play::with(vec![Fault::IgnoresPing(Role::Game)]).after(1.0);
        assert_eq!((glance.tone, text(&glance)), (Tone::Good, ("", "")));
        let ping: f64 = glance.ping.unwrap().parse().unwrap();
        assert!(ping < 60.0, "{ping}");
    }

    #[test]
    fn every_place_has_its_word() {
        for (place, word) in [
            (Segment::PcRouter, "الراوتر"),
            (Segment::RouterProvider, "الكبل"),
            (Segment::Provider, "المزوّد"),
        ] {
            let glance = Play::new().during(Fault::Cut(place), 10.0);
            assert_eq!(glance.tone, Tone::Bad);
            assert_eq!(glance.ping, None, "nothing answers");
            assert_eq!(text(&glance).0, word);
            assert!(text(&glance).1.contains("مقطوع منذ"), "{glance:?}");
        }
        let glance = Play::new().during(Fault::Delay(Segment::Game, 90.0), 20.0);
        assert_eq!(text(&glance).0, "الخادم");
        let added = text(&glance).1.trim_start_matches("\u{2066}+");
        assert!(
            added.starts_with('9') && added.ends_with(" ms\u{2069}"),
            "{added}"
        );
        assert!(glance.ping.unwrap().parse::<f64>().unwrap() > 150.0);
        let glance = Play::new().during(Fault::Loss(Segment::Provider, 0.3), 20.0);
        assert_eq!(text(&glance).0, "المزوّد");
        assert!(text(&glance).1.starts_with("ضياع"), "{glance:?}");
        assert!(glance.ping.is_some());
    }

    #[test]
    fn a_server_that_stops_is_named_with_its_longest_stop() {
        let mut play = Play::new();
        play.world.play(Some(GAME));
        play.after(60.0);
        let glance = play.during(Fault::ServerStalls(2_000, 500), 20.0);
        assert_eq!(glance.tone, Tone::Bad);
        assert_eq!(text(&glance), ("الخادم", "توقف \u{2066}528 ms\u{2069}"));
        assert!(glance.ping.is_some());
    }

    #[test]
    fn a_fault_that_is_over_says_so() {
        let mut play = Play::new();
        play.during(Fault::Cut(Segment::Provider), 6.0);
        play.world.net.faults.clear();
        let glance = play.after(2.0);
        assert_eq!(glance.tone, Tone::Doubt);
        assert_eq!(text(&glance), ("المزوّد", "زالت للتو"));
        assert!(glance.ping.is_some());
        assert_eq!(text(&play.after(60.0)), ("", ""));
    }

    #[test]
    fn the_word_for_a_guess_is_perhaps() {
        let mut play = Play::new();
        let mut opened = 0;
        play.world.net.faults = vec![Fault::Loss(Segment::Provider, 0.05)];
        for _ in 0..240 {
            let glance = play.after(0.5);
            if play.world.engine.snapshot().state == State::Uncertain && glance.place.is_some() {
                opened += 1;
                let word = text(&glance).0;
                assert!(word.starts_with("ربما") || word == "غير مؤكد", "{glance:?}");
                assert_eq!(glance.tone, Tone::Doubt);
            }
        }
        assert!(opened > 0);
    }

    #[test]
    fn a_short_doubt_does_not_open_it() {
        let mut play = Play::new();
        play.world.net.faults = vec![Fault::Loss(Segment::Provider, 0.05)];
        let doubtful = |s: &Snapshot| s.state == State::Uncertain;
        let mut snapshot = play.world.engine.snapshot();
        while !doubtful(&snapshot) {
            play.world.run(0.5);
            snapshot = play.world.engine.snapshot();
        }
        for (at, tone) in [(0, Tone::Good), (2_000, Tone::Good), (3_000, Tone::Doubt)] {
            let mut now = snapshot.clone();
            now.at += at;
            assert_eq!(play.watcher.look(&now).tone, tone, "after {at} ms");
        }
        snapshot.state = State::Healthy;
        play.watcher.look(&snapshot);
        snapshot.state = State::Uncertain;
        assert_eq!(play.watcher.look(&snapshot).tone, Tone::Good, "a new one");
    }

    #[test]
    fn the_moment_is_confirmed_and_then_explained() {
        let mut play = Play::new();
        play.world.run_with(Fault::Cut(Segment::Provider), 1.5);
        play.after(12.0);
        play.world.mark();
        assert_eq!(text(&play.after(0.0)), ("سُجّلت اللحظة", ""));
        assert_eq!(text(&play.after(3.5)), ("سُجّلت اللحظة", ""));
        assert_eq!(text(&play.after(2.0)), ("الأرجح: المزوّد", ""));
        assert_eq!(text(&play.after(6.0)), ("", ""));

        play.after(60.0);
        play.world.mark();
        assert_eq!(text(&play.after(6.0)), ("القياسات سليمة", ""));
    }

    #[test]
    fn a_press_is_confirmed_even_during_a_fault() {
        let mut play = Play::new();
        play.during(Fault::Cut(Segment::Provider), 6.0);
        play.world.mark();
        let glance = play.after(1.0);
        assert_eq!((glance.tone, text(&glance).0), (Tone::Bad, "سُجّلت اللحظة"));
        assert_eq!(text(&play.after(3.0)).0, "المزوّد");
    }

    #[test]
    fn this_pc_is_named_when_it_is_the_reason() {
        let share = |program: &str, amount| {
            Some(Share {
                program: program.to_owned(),
                amount,
            })
        };
        let mut play = Play::new();
        play.world.load = Some(Load {
            cpu_pct: 98.0,
            ..Load::default()
        });
        let glance = play.after(12.0);
        assert_eq!(glance.tone, Tone::Doubt);
        assert_eq!(text(&glance).0, "جهازك");
        assert!(text(&glance).1.starts_with("المعالج"), "{glance:?}");

        let mut play = Play::new();
        play.world.load = Some(Load {
            down_kbps: 40_000.0,
            heaviest: share("steam.exe", 39_000.0),
            ..Load::default()
        });
        let glance = play.during(Fault::Delay(Segment::RouterProvider, 120.0), 15.0);
        assert_eq!(text(&glance), ("تنزيل على جهازك", "steam.exe"));
    }

    #[test]
    fn nothing_is_claimed_without_data() {
        let mut play = Play::new();
        play.world.sleep(60.0, true);
        let glance = judge(&play.world.engine.snapshot());
        assert_eq!((glance.tone, glance.ping), (Tone::Waiting, None));
        let glance = play.during(Fault::PingsBlocked, 60.0);
        assert_eq!(text(&glance), ("القياس محجوب", ""));
    }
}
