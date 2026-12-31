//! A pretend home network whose faults can be switched on and off.
//!
//! The tests use it to check every diagnosis rule, and simulation mode uses it to show what each
//! fault looks like.

use crate::diagnosis::Segment;
use crate::engine::{Effect, Engine, Record};
use crate::incident::{Change, Incident};
use crate::model::*;
use crate::moment::Moment;
use crate::pc::{Counters, Load, Program, GAME as GAME_PROGRAM};
use crate::route::Echo;
use crate::runner::{Events, Listening, Platform, Report};
use crate::schedule::LARGE_PAYLOAD;
use crate::store::Store;
use crate::stream::{Packet, Second};
use crate::web::Answer;
use crate::window::Shows;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const ROUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 0, 1);
pub const MIDDLE: Ipv4Addr = Ipv4Addr::new(192, 168, 10, 1);
pub const PROVIDER: Ipv4Addr = Ipv4Addr::new(10, 20, 0, 1);
pub const SERVER_A: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
pub const SERVER_B: Ipv4Addr = Ipv4Addr::new(8, 8, 8, 8);
pub const GAME: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 7);
const GAME_PORT: u16 = 26_503;
/// Another one that never answers pings.
pub const QUIET_GAME: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 90);
/// Game servers send about 60 times per second.
const TICK_MS: i64 = 16;
/// A router deeper inside the provider's network, seen only when exploring the route.
pub const UPSTREAM: Ipv4Addr = Ipv4Addr::new(100, 64, 9, 1);
pub const DNS_ID: TargetId = 1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    /// Nothing passes this link.
    Cut(Segment),
    /// This share of packets vanishes on this link.
    Loss(Segment, f64),
    /// The same, but only on the way up or on the way down.
    LossUp(Segment, f64),
    LossDown(Segment, f64),
    /// The same, but only for long packets, as on a weak cable.
    LargeLoss(Segment, f64),
    /// So many packets in a row vanish on this link, then all of them get through until that number
    /// in all has passed.
    Hiccups(Segment, u32, u32),
    /// This link adds so many milliseconds, varying by up to a third.
    Delay(Segment, f64),
    /// This link takes so many milliseconds longer all the time, and wavers by so many more on
    /// average.
    Wavers(Segment, f64, f64),
    /// This share of packets takes up to so many milliseconds longer on this link, as over the air,
    /// where what was not understood is sent again.
    Resends(Segment, f64, f64),
    /// Every so many milliseconds this link keeps back what it is given, for as long as the second
    /// number says.
    Holds(Segment, f64, f64),
    /// The device forwards normally but never answers pings.
    IgnoresPing(Role),
    /// The device forwards normally but skips this share of pings.
    SkipsPings(Role, f64),
    /// The device forwards normally but answers only so many pings a second.
    LimitsPings(Role, f64),
    /// The device forwards normally but answers pings this many milliseconds late.
    AnswersLate(Role, f64),
    /// The same, but only every so many milliseconds, for as long as the second number says.
    BusyAtTimes(Role, f64, f64, f64),
    /// Every so many milliseconds the game server sends nothing for that long.
    ServerStalls(i64, i64),
    /// The same for the game itself, which then does nothing at all.
    GameHangs(i64, i64),
    /// One public server is in trouble. Everything else is fine.
    ServerDown(Ipv4Addr),
    /// One public server leaves this share of pings unanswered. It has better things to do.
    ServerSkips(Ipv4Addr, f64),
    /// The server never answers long pings.
    RefusesLarge(Ipv4Addr),
    DnsDown,
    /// Names are found, but only after so many milliseconds.
    DnsSlow(f64),
    /// Pings are blocked on this network, everything else works.
    PingsBlocked,
    /// A login page stands in front of everything.
    SignIn,
    /// The same, but it lets pings through.
    SignInForPages,
    /// The cable is out of the PC, and Windows knows it.
    Unplugged,
}

/// A small, fast and repeatable random generator (SplitMix64).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in 0..1.
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn exponential(&mut self, mean: f64) -> f64 {
        -mean * (1.0 - self.unit()).ln()
    }
}

#[derive(Debug, Clone)]
pub struct Network {
    pub medium: Medium,
    /// Another one stands for another network, with a router at the same address.
    pub mark: Option<NetworkMark>,
    rng: Rng,
    pub faults: Vec<Fault>,
    /// Packets that `Fault::Hiccups` has counted.
    passed: u32,
    /// How many pings a device with a limit may still answer, and since when.
    allowed: Vec<(Role, f64, f64)>,
    /// Stray loss that every real line has.
    pub stray_loss: f64,
    /// How long it takes to look at one hop of the route.
    pub hop_takes: Duration,
    /// How far away the nearer one of the public servers is.
    pub nearest_ms: f64,
}

/// How far along the path a link or a target is.
fn depth(segment: Segment) -> u8 {
    match segment {
        Segment::PcRouter => 0,
        Segment::RouterMiddle | Segment::RouterProvider => 1,
        Segment::MiddleProvider => 2,
        Segment::Provider => 3,
        Segment::Game | Segment::Dns => 4,
    }
}

/// What small delays add to it on average.
fn wavers_ms(fastest: f64) -> f64 {
    0.2 + fastest * 0.02
}

/// How long something has to wait that arrives at this time, where everything is kept back every so
/// many milliseconds, for `lasts` milliseconds.
fn kept_back(at: f64, every: f64, lasts: f64) -> f64 {
    (lasts - at.rem_euclid(every)).max(0.0)
}

fn crosses(role: Role, segment: Segment) -> bool {
    let reach = match role {
        Role::Router => 0,
        Role::Middle => 1,
        Role::Provider => 2,
        Role::Internet | Role::Dns => 3,
        Role::Game => 4,
    };
    depth(segment) <= reach
}

impl Network {
    pub fn new(seed: u64) -> Self {
        Network {
            medium: Medium::Ethernet,
            mark: None,
            rng: Rng::new(seed),
            faults: Vec::new(),
            passed: 0,
            allowed: Vec::new(),
            stray_loss: 0.0005,
            hop_takes: Duration::ZERO,
            nearest_ms: 40.0,
        }
    }

    /// The round trip when nothing gets in its way.
    fn fastest_ms(&self, role: Role, address: Ipv4Addr) -> f64 {
        match (role, address) {
            (Role::Router, _) => 0.5,
            (Role::Middle, _) => 0.8,
            (Role::Provider, _) => 1.6,
            (Role::Game, _) => 65.0,
            (_, SERVER_B) => 48.0,
            _ => self.nearest_ms,
        }
    }

    /// Round-trip time in microseconds, or `None` when the packet is lost. It is sent at this time,
    /// in milliseconds.
    pub fn ping(&mut self, role: Role, address: Ipv4Addr, large: bool, at: i64) -> Option<u32> {
        let at = at as f64;
        let base = self.fastest_ms(role, address);
        let mut ms = base + self.rng.exponential(wavers_ms(base));
        let mut lost = self.rng.unit() < self.stray_loss;
        for fault in self.faults.clone() {
            match fault {
                Fault::Cut(s) => lost |= crosses(role, s),
                Fault::Loss(s, p) | Fault::LossUp(s, p) | Fault::LossDown(s, p) => {
                    lost |= crosses(role, s) && self.rng.unit() < p;
                }
                Fault::LargeLoss(s, p) => {
                    lost |= large && crosses(role, s) && self.rng.unit() < p;
                }
                Fault::Hiccups(s, lost_ones, all) if crosses(role, s) => {
                    lost |= self.passed % all < lost_ones;
                    self.passed += 1;
                }
                Fault::Delay(s, extra) if crosses(role, s) => {
                    ms += extra * (1.0 + (self.rng.unit() - 0.5) * 0.66);
                }
                Fault::Wavers(s, longer, by) if crosses(role, s) => {
                    ms += longer + self.rng.exponential(by);
                }
                Fault::Resends(s, share, longer) if crosses(role, s) => {
                    if self.rng.unit() < share {
                        ms += longer * self.rng.unit();
                    }
                }
                Fault::Holds(s, every, lasts) if crosses(role, s) => {
                    // The home is close to it, so it passes there right away and at the very end.
                    ms += kept_back(at, every, lasts);
                    ms += kept_back(at + ms, every, lasts);
                }
                Fault::IgnoresPing(r) => lost |= r == role,
                Fault::SkipsPings(r, p) => lost |= r == role && self.rng.unit() < p,
                Fault::LimitsPings(r, each_second) if r == role => {
                    lost |= !self.is_allowed(r, each_second, at);
                }
                Fault::AnswersLate(r, extra) if r == role => ms += extra,
                Fault::BusyAtTimes(r, every, lasts, extra) if r == role => {
                    if kept_back(at + ms, every, lasts) > 0.0 {
                        ms += extra;
                    }
                }
                Fault::ServerDown(a) => lost |= a == address,
                Fault::ServerSkips(a, p) => lost |= a == address && self.rng.unit() < p,
                Fault::RefusesLarge(a) => lost |= large && a == address,
                Fault::PingsBlocked | Fault::Unplugged => lost = true,
                Fault::SignIn => lost |= matches!(role, Role::Internet | Role::Game),
                _ => {}
            }
        }
        (!lost).then_some((ms * 1000.0) as u32)
    }

    /// How many milliseconds later than usual a packet of the game arrives that is sent at this
    /// time. `None` when it does not. What the game sends is noted before it can get lost.
    pub fn deliver(&mut self, incoming: bool, at: i64) -> Option<f64> {
        let mut late = 0.0;
        let mut lost = incoming && self.rng.unit() < self.stray_loss / 2.0;
        for fault in &self.faults {
            let on_the_way = |s: Segment| incoming && crosses(Role::Game, s);
            match *fault {
                Fault::Cut(s) => lost |= on_the_way(s),
                // A ping has to get through twice.
                Fault::Loss(s, p) => {
                    lost |= on_the_way(s) && self.rng.unit() < 1.0 - (1.0 - p).sqrt();
                }
                Fault::LossDown(s, p) => lost |= on_the_way(s) && self.rng.unit() < p,
                Fault::Hiccups(s, lost_ones, all) => {
                    lost |= on_the_way(s) && self.passed % all < lost_ones;
                }
                Fault::Delay(s, extra) if on_the_way(s) => late += extra,
                Fault::Holds(s, every, lasts) if on_the_way(s) => {
                    late += kept_back(at as f64 + late, every, lasts);
                }
                Fault::ServerStalls(every, lasts) => lost |= incoming && at % every < lasts,
                Fault::GameHangs(every, lasts) => lost |= at % every < lasts,
                Fault::Unplugged | Fault::SignIn => lost = true,
                _ => {}
            }
        }
        (!lost).then_some(late)
    }

    /// Routers keep count of what they answer. What is left of one second can be used in the next.
    fn is_allowed(&mut self, role: Role, each_second: f64, at: f64) -> bool {
        const AT_ONCE: f64 = 2.0;
        let index = self.allowed.iter().position(|a| a.0 == role);
        let index = index.unwrap_or_else(|| {
            self.allowed.push((role, AT_ONCE, at));
            self.allowed.len() - 1
        });
        let (_, left, since) = &mut self.allowed[index];
        *left = (*left + (at - *since).max(0.0) * each_second / 1_000.0).min(AT_ONCE);
        *since = at.max(*since);
        let allowed = *left >= 1.0;
        *left -= f64::from(u8::from(allowed));
        allowed
    }

    fn line_is_cut(&self) -> bool {
        self.faults.iter().any(|f| match f {
            Fault::Cut(s) => depth(*s) <= 3,
            Fault::Unplugged => true,
            _ => false,
        })
    }

    pub fn resolve(&mut self) -> Option<u32> {
        let dead = self.line_is_cut() || self.faults.contains(&Fault::DnsDown);
        let slow = self.faults.iter().find_map(|f| match f {
            Fault::DnsSlow(ms) => Some(ms * 1_000.0),
            _ => None,
        });
        let slow = slow.unwrap_or(0.0);
        (!dead).then(|| (slow + 18_000.0 + self.rng.exponential(6_000.0)) as u32)
    }

    /// A page takes two round trips. What gets lost is sent again a few times before Windows gives
    /// up, so it takes a really bad line to stop it.
    pub fn ask_web(&mut self) -> Answer {
        let mut passes = 1.0;
        for fault in &self.faults {
            if let Fault::Loss(s, p) | Fault::LossUp(s, p) | Fault::LossDown(s, p) = fault {
                if crosses(Role::Internet, *s) {
                    passes *= 1.0 - p;
                }
            }
        }
        let mut arrives = |tries| passes == 1.0 || (0..tries).any(|_| self.rng.unit() < passes);
        match arrives(3) && arrives(4) && !self.line_is_cut() {
            true if self.faults.contains(&Fault::SignIn)
                || self.faults.contains(&Fault::SignInForPages) =>
            {
                Answer::SignIn
            }
            true => Answer::Works,
            false => Answer::Nothing,
        }
    }

    /// What Windows says about the connection.
    pub fn link(&self) -> LinkInfo {
        if self.faults.contains(&Fault::Unplugged) {
            return LinkInfo {
                state: LinkState::Down,
                ..LinkInfo::default()
            };
        }
        LinkInfo {
            state: LinkState::Up,
            medium: self.medium,
            gateway: Some(ROUTER),
            speed_mbps: Some(1_000),
            network: self.mark,
        }
    }
}

/// Targets of the usual setup, with or without the optional ones.
pub fn targets(middle: bool, game: bool) -> Vec<Target> {
    let all = [
        (2, Role::Router, ROUTER, true),
        (3, Role::Middle, MIDDLE, middle),
        (4, Role::Provider, PROVIDER, true),
        (5, Role::Internet, SERVER_A, true),
        (6, Role::Internet, SERVER_B, true),
        (7, Role::Game, GAME, game),
    ];
    all.into_iter()
        .filter(|t| t.3)
        .map(|(id, role, address, _)| Target {
            id,
            role,
            name: role.as_str().to_owned(),
            address,
            via_ttl: None,
            answers_ping: true,
        })
        .collect()
}

/// The conversation of the pretend game with its server.
#[derive(Debug)]
struct Talk {
    server: SocketAddrV4,
    /// The next packets, in milliseconds.
    next: i64,
    /// The latest one that arrived, in microseconds.
    arrived: i64,
}

impl Talk {
    fn new(server: Ipv4Addr, from: i64) -> Talk {
        Talk {
            server: SocketAddrV4::new(server, GAME_PORT),
            next: from,
            arrived: from * 1_000,
        }
    }

    /// Everything that is sent before this time.
    fn until(&mut self, time: i64, net: &mut Network) -> Vec<Packet> {
        let mut packets = Vec::new();
        while self.next < time {
            for incoming in [true, false] {
                let Some(late) = net.deliver(incoming, self.next) else {
                    continue;
                };
                let mut at = self.next * 1_000 + (late * 1_000.0) as i64;
                if incoming {
                    // Nothing overtakes on the way.
                    at = at.max(self.arrived + 1);
                    self.arrived = at;
                }
                packets.push(Packet {
                    at,
                    incoming,
                    size: if incoming { 380 } else { 92 },
                    remote: self.server,
                });
            }
            self.next += TICK_MS;
        }
        packets
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Arrival {
    Probe { token: u64, rtt_us: u32 },
    Dns { token: u64, rtt_us: u32 },
    Web { answer: Answer },
}

/// Runs an engine against the pretend network in virtual time.
#[derive(Debug)]
pub struct World {
    pub engine: Engine,
    pub net: Network,
    pub now: Now,
    roles: Vec<(Ipv4Addr, Role)>,
    arrivals: BinaryHeap<Reverse<(i64, Arrival)>>,
    pub sent: Vec<(i64, ProbeRequest)>,
    pub lookups: Vec<i64>,
    /// What each check of the web found.
    pub web_checks: Vec<Answer>,
    pub samples: Vec<Sample>,
    pub gaps: Vec<Gap>,
    pub incidents: BTreeMap<u64, Incident>,
    pub moments: BTreeMap<i64, Moment>,
    /// What the PC does all the time. The engine hears of it once a second.
    pub load: Option<Load>,
    pub loads: Vec<(i64, Load)>,
    next_load: i64,
    talk: Option<Talk>,
    next_report: i64,
    /// Every second of the match.
    pub traffic: Vec<Second>,
    /// By their beginnings.
    pub matches: BTreeMap<i64, Match>,
    /// Game servers that were to be measured.
    pub approaches: Vec<SocketAddrV4>,
}

/// The optional service reports this often, and its news are this old by then.
const REPORT_EVERY_MS: i64 = 100;
const REPORT_AGE_MS: i64 = 150;

impl World {
    pub fn new(seed: u64, targets: Vec<Target>) -> Self {
        World::at(seed, targets, 1_800_000_000_000)
    }

    /// Begins at this time of the wall clock.
    pub fn at(seed: u64, targets: Vec<Target>, wall: i64) -> Self {
        let now = Now {
            mono: 1_000_000,
            wall,
        };
        World {
            roles: targets.iter().map(|t| (t.address, t.role)).collect(),
            engine: Engine::new(now, targets, DNS_ID, None),
            net: Network::new(seed),
            now,
            arrivals: BinaryHeap::new(),
            sent: Vec::new(),
            lookups: Vec::new(),
            web_checks: Vec::new(),
            samples: Vec::new(),
            gaps: Vec::new(),
            incidents: BTreeMap::new(),
            moments: BTreeMap::new(),
            load: None,
            loads: Vec::new(),
            next_load: now.mono,
            talk: None,
            next_report: i64::MAX,
            traffic: Vec::new(),
            matches: BTreeMap::new(),
            approaches: Vec::new(),
        }
    }

    /// The game talks to this server from now on, and the optional service listens. `None` ends the
    /// game.
    pub fn play(&mut self, server: Option<Ipv4Addr>) {
        self.talk = server.map(|address| Talk::new(address, self.now.mono));
        self.next_report = self.now.mono;
        if server.is_none() {
            self.next_report = i64::MAX;
            let effects = self.engine.end_game(self.now);
            self.apply(effects);
        }
    }

    /// Writes everything that has been recorded so far into a database.
    pub fn save(&self, store: &mut Store) -> crate::store::Result<()> {
        self.save_as(store, 0)
    }

    /// The same for one of several worlds. Each needs its own number, because they all count their
    /// incidents from the start.
    pub fn save_as(&self, store: &mut Store, nth: u64) -> crate::store::Result<()> {
        let samples = self.samples.iter().map(|s| Record::Sample(*s));
        let gaps = self.gaps.iter().map(|g| Record::Gap(*g));
        let incidents = self.incidents.values().map(|i| Incident {
            key: i.key + (nth << 48),
            ..i.clone()
        });
        let incidents = incidents.map(|i| Record::Incident(Change::Write(i)));
        let moments = self.moments.values().cloned();
        let moments = moments.map(|m| Record::Moment(Box::new(m)));
        let loads = self
            .loads
            .iter()
            .map(|(at, l)| Record::Load(*at, l.clone()));
        let traffic = self.traffic.iter().map(|s| Record::Traffic(s.at, *s));
        let matches = self.matches.values().map(|m| Record::Match(*m));
        let records = samples.chain(gaps).chain(incidents).chain(moments);
        for record in records.chain(loads).chain(traffic).chain(matches) {
            store.apply(Effect::Store(record));
        }
        store.flush(self.now.wall)
    }

    /// What becomes of an approach to the game server.
    pub fn measure(&mut self, target: Target, server: Ipv4Addr, shows: Shows) {
        self.roles.push((target.address, target.role));
        self.engine.set_game(self.now, target, server, shows);
    }

    pub fn run(&mut self, seconds: f64) {
        let end = self.now.mono + (seconds * 1000.0) as i64;
        while self.now.mono < end {
            let arrival = self.arrivals.peek().map_or(i64::MAX, |a| a.0 .0);
            let next = arrival.min(self.engine.next_wakeup());
            let next = next.min(self.next_load).min(self.next_report);
            self.advance((next.min(end) - self.now.mono).max(0));
            if self.now.mono >= self.next_load {
                self.next_load = self.now.mono + 1_000;
                if let Some(load) = self.load.clone() {
                    let effects = self.engine.on_load(self.now, load);
                    self.apply(effects);
                }
            }
            if self.now.mono >= self.next_report {
                self.next_report = self.now.mono + REPORT_EVERY_MS;
                let until = self.now.mono - REPORT_AGE_MS;
                let talk = self.talk.as_mut();
                let packets = talk.map(|t| t.until(until, &mut self.net));
                let packets = packets.unwrap_or_default();
                let effects = self.engine.on_packets(self.now, packets, until * 1_000 - 1);
                self.apply(effects);
            }
            while let Some(Reverse((at, arrival))) = self.arrivals.peek().copied() {
                if at > self.now.mono {
                    break;
                }
                self.arrivals.pop();
                let effects = match arrival {
                    Arrival::Probe { token, rtt_us } => {
                        self.engine
                            .on_probe(self.now, token, Outcome::Reply { rtt_us })
                    }
                    Arrival::Dns { token, rtt_us } => {
                        self.engine.on_dns(self.now, token, Some(rtt_us))
                    }
                    Arrival::Web { answer } => {
                        self.engine.on_web(self.now, answer);
                        Vec::new()
                    }
                };
                self.apply(effects);
            }
            let effects = self.engine.poll(self.now);
            self.apply(effects);
        }
    }

    /// The user feels lag.
    pub fn mark(&mut self) {
        let effects = self.engine.mark(self.now);
        self.apply(effects);
    }

    /// Runs with a fault, then takes it away again.
    pub fn run_with(&mut self, fault: Fault, seconds: f64) {
        self.net.faults.push(fault);
        self.run(seconds);
        self.net.faults.pop();
    }

    /// The PC sleeps: nothing runs, and packets on their way are gone.
    pub fn sleep(&mut self, seconds: f64, announced: bool) {
        if announced {
            let effects = self.engine.on_suspend(self.now);
            self.apply(effects);
        }
        self.arrivals.clear();
        self.advance((seconds * 1000.0) as i64);
        if announced {
            self.engine.on_resume(self.now);
        }
    }

    fn advance(&mut self, ms: i64) {
        self.now.mono += ms;
        self.now.wall += ms;
    }

    fn apply(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Send(request) => {
                    self.sent.push((self.now.mono, request));
                    let role = self
                        .roles
                        .iter()
                        .find(|r| r.0 == request.address)
                        .map_or(Role::Internet, |r| r.1);
                    let large = request.payload >= LARGE_PAYLOAD;
                    let sent = self.now.mono;
                    if let Some(rtt_us) = self.net.ping(role, request.address, large, sent) {
                        let at = sent + i64::from(rtt_us / 1000);
                        let token = request.token;
                        self.arrivals
                            .push(Reverse((at, Arrival::Probe { token, rtt_us })));
                    }
                }
                Effect::ResolveDns { token } => {
                    self.lookups.push(self.now.mono);
                    if let Some(rtt_us) = self.net.resolve() {
                        let at = self.now.mono + i64::from(rtt_us / 1000);
                        self.arrivals
                            .push(Reverse((at, Arrival::Dns { token, rtt_us })));
                    }
                }
                Effect::CheckWeb => {
                    let answer = self.net.ask_web();
                    self.web_checks.push(answer);
                    let wait = if answer == Answer::Nothing { 1_500 } else { 60 };
                    self.arrivals
                        .push(Reverse((self.now.mono + wait, Arrival::Web { answer })));
                }
                Effect::Store(Record::Sample(sample)) => self.samples.push(sample),
                Effect::Store(Record::Gap(gap)) => self.gaps.push(gap),
                Effect::Store(Record::Incident(Change::Write(incident))) => {
                    self.incidents.insert(incident.key, incident);
                }
                Effect::Store(Record::Incident(Change::Discard(key))) => {
                    self.incidents.remove(&key);
                }
                Effect::Store(Record::Moment(moment)) => {
                    self.moments.insert(moment.at, *moment);
                }
                Effect::Store(Record::Load(at, load)) => self.loads.push((at, load)),
                Effect::Store(Record::Traffic(at, second)) => {
                    self.traffic.push(Second { at, ..second });
                }
                Effect::Store(Record::Match(game)) => {
                    self.matches.insert(game.start, game);
                }
                Effect::Approach(server) => self.approaches.push(server),
                Effect::Retract { since } => self
                    .samples
                    .retain(|s| s.ts < since || matches!(s.outcome, Outcome::Reply { .. })),
            }
        }
    }
}

const OTHER_GAME: &str = "cs2.exe";

/// What the pretend PC does.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub cpu_pct: f64,
    /// The program that is behind most of it.
    pub busy: &'static str,
    pub down_kbps: f64,
    pub up_kbps: f64,
    /// The program that is behind that.
    pub loads: &'static str,
    /// How often the game runs. An older one may still hang while the next one is played.
    pub games: usize,
    /// How often another game runs.
    pub others: usize,
}

impl Activity {
    pub const IDLE: Activity = Activity {
        cpu_pct: 4.0,
        busy: "explorer.exe",
        down_kbps: 20.0,
        up_kbps: 8.0,
        loads: "OneDrive.exe",
        games: 0,
        others: 0,
    };
    /// The game and little else.
    pub const PLAYING: Activity = Activity {
        cpu_pct: 41.0,
        busy: "Discord.exe",
        down_kbps: 310.0,
        up_kbps: 95.0,
        loads: GAME_PROGRAM,
        games: 1,
        others: 0,
    };
}

/// Counts what the pretend PC has done, as Windows does.
#[derive(Debug, Clone)]
struct Desk {
    activity: Activity,
    since: Instant,
    counted: Counters,
}

impl Desk {
    /// The unit that Windows counts processor time in is 100 nanoseconds.
    const PROCESSORS: f64 = 8.0;

    fn new() -> Desk {
        let program = |id, name: &str| Program {
            id,
            name: name.to_owned(),
            ..Program::default()
        };
        Desk {
            activity: Activity::IDLE,
            since: Instant::now(),
            counted: Counters {
                programs: vec![program(4, "System"), program(1_000, "explorer.exe")],
                ..Counters::default()
            },
        }
    }

    fn count(&mut self) -> Counters {
        let now = Instant::now();
        let passed = now.duration_since(self.since).as_secs_f64();
        self.since = now;
        let did = self.activity.clone();
        let time = passed * 1e7 * Self::PROCESSORS;
        let busy = time * did.cpu_pct / 100.0;
        let bytes = |kbps: f64| (kbps * 1000.0 / 8.0 * passed) as u64;
        let counted = &mut self.counted;
        counted.time += time as u64;
        counted.idle += (time - busy) as u64;
        counted.received += bytes(did.down_kbps);
        counted.sent += bytes(did.up_kbps);
        for name in [did.busy, did.loads, GAME_PROGRAM, OTHER_GAME] {
            let wanted = match name {
                GAME_PROGRAM => did.games,
                OTHER_GAME => did.others,
                _ => 1,
            };
            let programs = &mut counted.programs;
            let running = programs.iter().filter(|p| p.name == name).count();
            // The oldest ones end first.
            for _ in wanted..running {
                let oldest = programs.iter().position(|p| p.name == name);
                programs.remove(oldest.expect("it runs"));
            }
            for _ in running..wanted {
                let latest = programs.iter().map(|p| p.id).max().unwrap_or(0);
                programs.push(Program {
                    id: latest + 4,
                    name: name.to_owned(),
                    ..Program::default()
                });
            }
        }
        for program in &mut counted.programs {
            if program.name == did.busy {
                program.time += (busy * 0.6) as u64;
            }
            if program.name == did.loads {
                program.moved += bytes(did.down_kbps + did.up_kbps);
            }
        }
        counted.clone()
    }
}

/// The pretend network in real time, in the place of Windows.
#[derive(Debug, Clone)]
pub struct Pretend {
    net: Arc<Mutex<Network>>,
    desk: Arc<Mutex<Desk>>,
    replies: Sender<(Instant, u64, u32)>,
    events: Events,
    /// Dropping it ends the game.
    playing: Arc<Mutex<Option<Sender<()>>>>,
}

impl Pretend {
    pub fn new(seed: u64, events: Events) -> Self {
        let (replies, inbox) = channel();
        let own_events = events.clone();
        std::thread::spawn(move || {
            let mut waiting: BinaryHeap<Reverse<(Instant, u64, u32)>> = BinaryHeap::new();
            loop {
                let wait = waiting.peek().map_or(Duration::from_secs(60), |next| {
                    next.0 .0.saturating_duration_since(Instant::now())
                });
                match inbox.recv_timeout(wait) {
                    Ok(reply) => waiting.push(Reverse(reply)),
                    Err(RecvTimeoutError::Timeout) => {
                        if let Some(Reverse((_, token, rtt_us))) = waiting.pop() {
                            events.probe(token, Outcome::Reply { rtt_us });
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Pretend {
            net: Arc::new(Mutex::new(Network::new(seed))),
            desk: Arc::new(Mutex::new(Desk::new())),
            replies,
            events: own_events,
            playing: Arc::default(),
        }
    }

    pub fn set_activity(&self, activity: Activity) {
        let mut desk = self.desk.lock().unwrap_or_else(|e| e.into_inner());
        desk.count();
        desk.activity = activity;
    }

    /// For switching faults on and off while it runs.
    pub fn network(&self) -> MutexGuard<'_, Network> {
        self.net.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Reports the packets of a pretend game until it ends, like the optional service does. The match
/// has been on for a minute by then, because what is usual can only be learned from what was.
fn report_game(net: &Mutex<Network>, events: &Events, ended: &Receiver<()>) {
    const PLAYED_MS: i64 = 60_000;
    let every = Duration::from_millis(REPORT_EVERY_MS as u64);
    let now = || events.at(Instant::now()) / 1_000;
    let begun = now();
    let mut talk = Talk::new(GAME, begun - PLAYED_MS);
    let mut report = |until: i64| {
        let mut net = net.lock().unwrap_or_else(|e| e.into_inner());
        events.report(Report {
            packets: talk.until(until, &mut net),
            until: until * 1_000 - 1,
            ..Report::default()
        })
    };
    events.listening(Listening::Works);
    let mut past = (begun - PLAYED_MS..begun).step_by(1_000);
    let mut heard = past.all(&mut report);
    while heard && ended.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {
        heard = report(now());
    }
}

fn role_of(address: Ipv4Addr) -> Role {
    match address {
        ROUTER => Role::Router,
        MIDDLE => Role::Middle,
        PROVIDER => Role::Provider,
        GAME | QUIET_GAME => Role::Game,
        _ => Role::Internet,
    }
}

impl Platform for Pretend {
    fn send(&self, request: ProbeRequest) {
        let large = request.payload >= LARGE_PAYLOAD;
        let role = role_of(request.address);
        let now = Instant::now();
        let sent = self.events.at(now) / 1_000;
        if let Some(rtt_us) = self.network().ping(role, request.address, large, sent) {
            let at = now + Duration::from_micros(rtt_us.into());
            let _ = self.replies.send((at, request.token, rtt_us));
        }
    }

    fn resolve(&self) -> Option<u32> {
        self.network().resolve()
    }

    fn link(&self) -> LinkInfo {
        self.network().link()
    }

    fn echo(&self, address: Ipv4Addr, ttl: Option<u8>, _timeout_ms: u32) -> Echo {
        // The others need the network meanwhile.
        let takes = self.network().hop_takes;
        std::thread::sleep(takes);
        let now = self.events.at(Instant::now()) / 1_000;
        let mut net = self.network();
        let path = [ROUTER, PROVIDER, UPSTREAM];
        let hop = ttl.and_then(|ttl| path.get(usize::from(ttl) - 1));
        let role = hop.map_or(role_of(address), |h| role_of(*h));
        let answer = net.ping(role, *hop.unwrap_or(&address), false, now);
        match (answer, hop) {
            (Some(rtt_us), Some(from)) => Echo::Expired {
                from: *from,
                rtt_us,
            },
            (Some(rtt_us), None) => Echo::Reply { rtt_us },
            (None, _) => Echo::Nothing,
        }
    }

    fn counters(&self) -> Option<Counters> {
        let mut desk = self.desk.lock().unwrap_or_else(|e| e.into_inner());
        Some(desk.count())
    }

    fn ask_web(&self) -> Answer {
        self.network().ask_web()
    }

    fn listen(&self, on: bool) {
        let mut playing = self.playing.lock().unwrap_or_else(|e| e.into_inner());
        *playing = on.then(|| {
            let (end, ended) = channel();
            let (net, events) = (self.net.clone(), self.events.clone());
            std::thread::spawn(move || report_game(&net, &events, &ended));
            end
        });
    }
}
