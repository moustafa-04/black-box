//! Simulation mode: the real engine on a pretend network whose faults the user switches on and off.
//!
//! It runs beside the real monitor and keeps everything in memory, so nothing pretended ever gets
//! into the real records.

use crate::diagnosis::Segment;
use crate::model::{Role, Target};
use crate::runner::{Events, Monitor, Storage};
use crate::sim::{targets, Activity, Fault, Pretend};
use crate::text;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scenario {
    Fine,
    RouterLoss,
    CableWeak,
    UploadLoss,
    CableBusy,
    OwnDownload,
    CableFlaps,
    CableCut,
    ProviderSlow,
    ProviderCut,
    GameSlow,
    ServerStalls,
    BusyPc,
    Unplugged,
    NamesFail,
    NamesSlow,
    PingsBlocked,
    SignIn,
    SilentDevice,
    UnclearPlace,
    WeakEvidence,
    Sleep,
    FirstRun,
}

impl Scenario {
    pub const ALL: [Scenario; 23] = [
        Scenario::Fine,
        Scenario::RouterLoss,
        Scenario::CableWeak,
        Scenario::UploadLoss,
        Scenario::CableBusy,
        Scenario::OwnDownload,
        Scenario::CableFlaps,
        Scenario::CableCut,
        Scenario::ProviderSlow,
        Scenario::ProviderCut,
        Scenario::GameSlow,
        Scenario::ServerStalls,
        Scenario::BusyPc,
        Scenario::Unplugged,
        Scenario::NamesFail,
        Scenario::NamesSlow,
        Scenario::PingsBlocked,
        Scenario::SignIn,
        Scenario::SilentDevice,
        Scenario::UnclearPlace,
        Scenario::WeakEvidence,
        Scenario::Sleep,
        Scenario::FirstRun,
    ];

    /// What the pretend network does wrong.
    pub fn faults(self, middle_router: bool) -> Vec<Fault> {
        let cable = if middle_router {
            Segment::MiddleProvider
        } else {
            Segment::RouterProvider
        };
        match self {
            Scenario::Fine | Scenario::BusyPc | Scenario::Sleep | Scenario::FirstRun => vec![],
            Scenario::RouterLoss => vec![Fault::Loss(Segment::PcRouter, 0.4)],
            Scenario::CableWeak => vec![Fault::Loss(cable, 0.4)],
            Scenario::UploadLoss => vec![Fault::LossUp(cable, 0.3)],
            Scenario::CableBusy | Scenario::OwnDownload => vec![Fault::Delay(cable, 90.0)],
            // About ten packets a second cross the cable.
            Scenario::CableFlaps => vec![Fault::Hiccups(cable, 35, 90)],
            Scenario::CableCut => vec![Fault::Cut(cable)],
            Scenario::ProviderSlow => vec![Fault::Delay(Segment::Provider, 120.0)],
            Scenario::ProviderCut => vec![Fault::Cut(Segment::Provider)],
            Scenario::GameSlow => vec![Fault::Delay(Segment::Game, 110.0)],
            Scenario::ServerStalls => vec![Fault::ServerStalls(2_000, 500)],
            Scenario::Unplugged => vec![Fault::Unplugged],
            Scenario::NamesFail => vec![Fault::DnsDown],
            Scenario::NamesSlow => vec![Fault::DnsSlow(1_000.0)],
            Scenario::PingsBlocked => vec![Fault::PingsBlocked],
            Scenario::SignIn => vec![Fault::SignIn],
            Scenario::SilentDevice => vec![Fault::IgnoresPing(Role::Provider)],
            Scenario::UnclearPlace => {
                vec![Fault::IgnoresPing(Role::Provider), Fault::Loss(cable, 0.4)]
            }
            Scenario::WeakEvidence => vec![Fault::Hiccups(Segment::Provider, 1, 14)],
        }
    }

    /// What the pretend PC does meanwhile.
    pub fn activity(self) -> Activity {
        match self {
            Scenario::OwnDownload => Activity {
                down_kbps: 46_000.0,
                up_kbps: 900.0,
                loads: "steam.exe",
                ..Activity::PLAYING
            },
            Scenario::BusyPc => Activity {
                cpu_pct: 99.0,
                busy: "chrome.exe",
                ..Activity::PLAYING
            },
            // During a game nobody is told of it, because a game needs no names.
            Scenario::NamesSlow => Activity::IDLE,
            _ => Activity::PLAYING,
        }
    }

    fn setup(self) -> Setup {
        match self {
            Scenario::UnclearPlace => Setup::SilentProvider,
            Scenario::FirstRun => Setup::Nothing,
            _ => Setup::Usual,
        }
    }
}

/// What the pretend monitor knows about the route when it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setup {
    Usual,
    /// The provider's device is known never to answer pings.
    SilentProvider,
    Nothing,
}

/// The faults worth seeing, one after the other, each followed by a healthy pause.
const TOUR: [Scenario; 13] = [
    Scenario::CableWeak,
    Scenario::CableCut,
    Scenario::OwnDownload,
    Scenario::ProviderSlow,
    Scenario::GameSlow,
    Scenario::ServerStalls,
    Scenario::UploadLoss,
    Scenario::BusyPc,
    Scenario::RouterLoss,
    Scenario::ProviderCut,
    Scenario::Unplugged,
    Scenario::NamesFail,
    Scenario::SilentDevice,
];
const TOUR_PAUSE: Duration = Duration::from_secs(16);
const TOUR_FAULT: Duration = Duration::from_secs(16);

/// A new monitor sees a healthy line for this long before trouble starts, as in real life.
const SETTLE: Duration = Duration::from_secs(4);
const NAP: Duration = Duration::from_secs(6);

/// What the window shows about the simulation itself.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub scenario: Scenario,
    /// What is being pretended, in words.
    pub pretends: String,
    pub tour: bool,
}

pub struct Simulation {
    names: Vec<Target>,
    stage: Mutex<Stage>,
}

struct Stage {
    monitor: Arc<Monitor>,
    network: Pretend,
    events: Events,
    setup: Setup,
    scenario: Scenario,
    since: Instant,
    /// Faults that wait for a new monitor to settle.
    faults_at: Option<Instant>,
    asleep: bool,
    /// The next stop of the tour.
    tour: Option<usize>,
}

impl Simulation {
    /// The devices get the names from the user's own route.
    pub fn start(route: &[Target]) -> Simulation {
        Simulation {
            stage: Mutex::new(Stage::new(route, Setup::Usual)),
            names: route.to_vec(),
        }
    }

    fn stage(&self) -> MutexGuard<'_, Stage> {
        self.stage.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The monitor on the pretend network. A scenario can replace it, so ask again every time.
    pub fn monitor(&self) -> Arc<Monitor> {
        self.stage().monitor.clone()
    }

    pub fn view(&self) -> View {
        let stage = self.stage();
        View {
            scenario: stage.scenario,
            pretends: text::pretends(stage.scenario),
            tour: stage.tour.is_some(),
        }
    }

    pub fn play(&self, scenario: Scenario) {
        let mut stage = self.stage();
        stage.tour = None;
        stage.enter(&self.names, scenario, Instant::now());
    }

    /// Goes through the faults by itself.
    pub fn set_tour(&self, on: bool) {
        let mut stage = self.stage();
        if on && stage.tour.is_none() {
            stage.tour = Some(0);
            stage.enter(&self.names, Scenario::Fine, Instant::now());
        } else if !on {
            stage.tour = None;
        }
    }

    /// Keeps the show going. Call it about once a second.
    pub fn tick(&self, now: Instant) {
        self.stage().tick(&self.names, now);
    }
}

impl Stage {
    fn new(names: &[Target], setup: Setup) -> Stage {
        let route = match setup {
            Setup::Nothing => Vec::new(),
            _ => pretend_route(names, setup == Setup::SilentProvider),
        };
        let mut parts = None;
        let monitor = Monitor::start(Storage::Memory(route), |events| {
            let network = Pretend::new(u64::from(std::process::id()), events.clone());
            // Which also means four times as many pings, so that every fault shows up in seconds.
            network.set_activity(Activity::PLAYING);
            match setup {
                Setup::Usual => {}
                Setup::SilentProvider => network
                    .network()
                    .faults
                    .push(Fault::IgnoresPing(Role::Provider)),
                // Looking for a real route takes a while.
                Setup::Nothing => network.network().hop_takes = Duration::from_millis(900),
            }
            parts = Some((network.clone(), events));
            network
        });
        let (network, events) = parts.expect("the monitor asks for its platform at once");
        Stage {
            monitor: Arc::new(monitor),
            network,
            events,
            setup,
            scenario: Scenario::Fine,
            since: Instant::now(),
            faults_at: None,
            asleep: false,
            tour: None,
        }
    }

    fn enter(&mut self, names: &[Target], scenario: Scenario, now: Instant) {
        if self.asleep {
            self.events.resume();
            self.asleep = false;
        }
        let about_names = |s| matches!(s, Scenario::NamesFail | Scenario::NamesSlow);
        let had_names = about_names(self.scenario);
        if scenario.setup() != self.setup || scenario == Scenario::FirstRun {
            let tour = self.tour;
            *self = Stage::new(names, scenario.setup());
            self.tour = tour;
            self.faults_at = Some(now + SETTLE);
        } else {
            self.faults_at = None;
            self.network.network().faults = scenario.faults(has_middle(names));
            self.network.set_activity(scenario.activity());
            // Whoever tries one fault after the other does not mean one that moves.
            if scenario != Scenario::Fine {
                self.monitor.start_over();
            }
        }
        self.scenario = scenario;
        self.since = now;
        if about_names(scenario) || had_names {
            self.monitor.check_names();
        }
        if scenario == Scenario::Sleep {
            self.events.suspend();
            self.asleep = true;
        }
    }

    fn tick(&mut self, names: &[Target], now: Instant) {
        if self.faults_at.is_some_and(|at| now >= at) {
            self.faults_at = None;
            self.network.network().faults = self.scenario.faults(has_middle(names));
        }
        let lasted = now.saturating_duration_since(self.since);
        if self.asleep && lasted >= NAP {
            self.enter(names, Scenario::Fine, now);
        }
        if let Some(next) = self.tour {
            if self.scenario == Scenario::Fine && lasted >= TOUR_PAUSE {
                self.tour = Some((next + 1) % TOUR.len());
                self.enter(names, TOUR[next], now);
            } else if self.scenario != Scenario::Fine && lasted >= TOUR_FAULT {
                self.enter(names, Scenario::Fine, now);
            }
        }
    }
}

fn has_middle(names: &[Target]) -> bool {
    names.iter().any(|t| t.role == Role::Middle)
}

/// The pretend devices under the names of the real ones, with a game server that answers.
fn pretend_route(names: &[Target], silent_provider: bool) -> Vec<Target> {
    let mut route = targets(has_middle(names), true);
    let mut known = names.to_vec();
    for target in &mut route {
        // Taken out, because there are two public servers.
        let position = known.iter().position(|t| t.role == target.role);
        target.name = match position {
            Some(i) => known.remove(i).name,
            None => text::role(target.role).to_owned(),
        };
        if target.role == Role::Provider {
            target.answers_ping = !silent_provider;
        }
    }
    route
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::Mode;
    use crate::sim::{World, GAME};
    use crate::text::headline;

    fn title(world: &World) -> String {
        headline(&world.engine.snapshot()).title
    }

    /// Runs until the window says this, and returns whether it did in time.
    fn says(world: &mut World, wanted: &str, within: f64) -> bool {
        let mut waited = 0.0;
        while title(world) != wanted && waited < within {
            world.run(0.25);
            waited += 0.25;
        }
        title(world) == wanted
    }

    /// What the app has to make of a scenario, and within how many seconds.
    fn verdict(scenario: Scenario, middle_router: bool) -> (&'static str, f64) {
        let cable = |cut: bool| match (middle_router, cut) {
            (false, false) => "المشكلة من الكبل أو الراوتر الوسيط",
            (true, false) => "المشكلة بين الراوتر الوسيط وجهاز المزوّد",
            (false, true) => "الإنترنت مقطوع، والمشكلة من الكبل أو الراوتر الوسيط",
            (true, true) => "الإنترنت مقطوع، والمشكلة بين الراوتر الوسيط وجهاز المزوّد",
        };
        let flapping = match middle_router {
            false => "الإنترنت يتقطع، والمشكلة من الكبل أو الراوتر الوسيط",
            true => "الإنترنت يتقطع، والمشكلة بين الراوتر الوسيط وجهاز المزوّد",
        };
        match scenario {
            Scenario::Fine
            | Scenario::BusyPc
            | Scenario::Sleep
            | Scenario::FirstRun
            | Scenario::SilentDevice => ("ممتاز", 0.0),
            Scenario::RouterLoss => ("المشكلة بين جهازك والراوتر", 10.0),
            Scenario::CableWeak => (cable(false), 12.0),
            // Fewer packets get lost than on the weak cable, so it depends more on when they do.
            Scenario::UploadLoss => (cable(false), 20.0),
            Scenario::CableBusy | Scenario::OwnDownload => (cable(false), 3.0),
            // Cut at first, and then once more. If a ping to the router gets lost at the same time,
            // it takes the third time to tell where.
            Scenario::CableFlaps => (flapping, 14.0),
            Scenario::CableCut => (cable(true), 5.0),
            Scenario::ProviderSlow => ("المشكلة من المزوّد", 3.0),
            Scenario::ProviderCut => ("الإنترنت مقطوع، والمشكلة من المزوّد", 5.0),
            Scenario::GameSlow => ("المشكلة من خادم اللعبة أو طريقه", 5.0),
            Scenario::ServerStalls => ("المشكلة من خادم اللعبة أو طريقه", 4.0),
            Scenario::Unplugged => ("جهازك غير متصل بالشبكة", 4.0),
            Scenario::NamesFail => ("المواقع لا تُفتح، والمشكلة من الـDNS", 15.0),
            Scenario::NamesSlow => ("المواقع تُفتح ببطء، والمشكلة من الـDNS", 15.0),
            Scenario::PingsBlocked => ("القياس محجوب، والإنترنت يعمل", 11.0),
            Scenario::SignIn => ("الشبكة تطلب تسجيل الدخول", 11.0),
            Scenario::UnclearPlace => ("توجد مشكلة، ومكانها غير مؤكد", 9.0),
            Scenario::WeakEvidence => ("غير مؤكد", 20.0),
        }
    }

    /// `heard` says whether anybody listens to the game's packets.
    fn try_all(middle_router: bool, heard: bool) {
        const SEEDS: u64 = 20;
        for scenario in Scenario::ALL {
            if scenario == Scenario::ServerStalls && !heard {
                continue;
            }
            let (wanted, limit) = verdict(scenario, middle_router);
            let silent_provider = scenario.setup() == Setup::SilentProvider;
            // Evidence can be so weak that nothing is noticed for a while, or so lucky that it is
            // strong at once.
            let weak = scenario == Scenario::WeakEvidence;
            // A stray ping that the server does not answer in between makes the place unsure.
            let may_miss = weak || scenario == Scenario::ServerStalls;
            let mut missed = 0;
            for seed in 0..SEEDS {
                let names = targets(middle_router, false);
                let mut world = World::new(seed, pretend_route(&names, silent_provider));
                if silent_provider {
                    world.net.faults.push(Fault::IgnoresPing(Role::Provider));
                }
                world.engine.set_mode(world.now, Mode::Match);
                world.play(heard.then_some(GAME));
                world.run(20.0);
                assert_eq!(title(&world), "ممتاز");

                world.net.faults = scenario.faults(middle_router);
                if scenario.activity().games == 0 {
                    world.play(None);
                    world.engine.set_mode(world.now, Mode::Normal);
                }
                world.engine.on_link(world.now, world.net.link());
                world.engine.check_names(world.now);
                let named = says(&mut world, wanted, limit);
                assert!(
                    named || may_miss,
                    "{scenario:?} {seed}: {:?}",
                    title(&world)
                );
                missed += u64::from(!named);
                world.run(10.0);

                world.net.faults.clear();
                world.engine.on_link(world.now, world.net.link());
                world.engine.check_names(world.now);
                // It takes a while to be sure that rare losses are over, and longer if few of them
                // happened to come last. Another one, as every line has now and then, would look
                // as if they went on.
                world.net.stray_loss = 0.0;
                let limit = if weak { 35.0 } else { 25.0 };
                let recovered = says(&mut world, "ممتاز", limit);
                assert!(recovered, "{scenario:?} {seed}: {:?}", title(&world));
            }
            assert!(missed <= SEEDS / 10, "{scenario:?}: {missed} times");
        }
    }

    #[test]
    fn every_scenario_gets_its_sentence_in_time_and_recovers() {
        try_all(false, true);
    }

    #[test]
    fn so_it_does_with_a_middle_router() {
        try_all(true, true);
    }

    #[test]
    fn so_it_does_without_the_service() {
        try_all(false, false);
        try_all(true, false);
    }

    #[test]
    fn what_this_pc_does_is_part_of_the_show() {
        let simulation = Simulation::start(&targets(false, true));
        // The first answer can take a while on a busy machine.
        let begun = (0..30).any(|_| simulation.monitor().status().is_some());
        assert!(begun);
        let details = |scenario, wanted: &str| {
            simulation.play(scenario);
            let end = Instant::now() + Duration::from_secs(25);
            loop {
                let status = simulation.monitor().status().expect("it answers");
                assert!(status.game.is_some() || Instant::now() < end);
                if status.headline.details.iter().any(|d| d.contains(wanted)) {
                    return;
                }
                assert!(Instant::now() < end, "{:#?}", status.headline);
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        details(Scenario::OwnDownload, "steam.exe");
        details(Scenario::BusyPc, "chrome.exe");
        details(Scenario::ServerStalls, "تتوقف حزم الخادم");
        details(Scenario::UploadLoss, "الضائع هو ما يرسله جهازك");
    }
}
