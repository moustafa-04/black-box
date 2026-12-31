//! Decides what to send and when, and turns the results into samples, verdicts, incidents and
//! gaps.
//!
//! The engine does no I/O and never reads a clock. The caller passes the time in and carries out
//! the returned effects, so tests can push days of traffic through it in seconds.

use crate::baseline::{self, Baseline, Minute};
use crate::diagnosis::{self, FaultKind, Finding, Hint, Level, Note, Segment};
use crate::incident::{self, Change, Incident, Tracker};
use crate::model::*;
use crate::moment::{self, Moment};
use crate::pc::{History, Load, Part, Usage};
use crate::route::CLOUDFLARE;
use crate::schedule::{self, Mode};
use crate::stream::{Direction, Packet, Second, ServerView, Stream};
use crate::waits::Waits;
use crate::web::Answer;
use crate::window::{Counts, Entry, Figures, Kind, Shows, Window, ANSWERS_IN_ONE};
use serde::Serialize;
use std::net::{Ipv4Addr, SocketAddrV4};

/// The loop runs at least once a second. A longer silence means the PC slept or froze.
const STALL_MS: i64 = 4_000;
/// After waking up or starting, the network needs a moment. Failures before the first reply are
/// ignored for this long.
const WAKE_LIMIT_MS: i64 = 30_000;
/// If Windows announced sleep but the PC is still running after this long, it did not sleep.
const SLEEP_DOUBT_MS: i64 = 10_000;
/// Losses this close to an unannounced pause were caused by it.
const RETRACT_MS: i64 = 5_000;

const DNS_TIMEOUT_MS: i64 = 5_000;
/// A failed lookup is repeated soon, because one failure proves nothing.
const DNS_RETRY_MS: i64 = 3_000;
/// A page asks for many names one after the other, so it takes seconds to open when each of them
/// takes this much longer than a ping. Windows asks the second server after about a second, so this
/// is also what one that is dead looks like.
const DNS_SLOW_US: u32 = 500_000;
/// Every name can be slow once. These are different ones in a row.
const DNS_SLOW_TIMES: u32 = 3;
const WEB_EVERY_MS: i64 = 5_000;
/// Once it is clear that the web works, there is no hurry to ask again.
const WEB_AGAIN_MS: i64 = 30_000;
/// On a new network, and after the start, somebody may have to sign in first.
const SIGN_IN_FIRST_MS: i64 = 4_000;

const SILENT_AFTER: u32 = 20;
/// Many routers answer only so many pings a second. That shows when a game starts and they are asked
/// more often. For so long, what they leave out is not held against the line.
const TRIAL_MS: i64 = 10_000;
/// Later on, one that begins with it is found within this time.
const WATCH_MS: i64 = 20_000;
/// It leaves out at least this share of them. If the line had lost them, it would have lost as many
/// of those that go further, and that they fared so much better is no more likely than this.
const LIMITED: f64 = 0.1;
/// At the end of the trial that is asked once, and later on twice a second.
const LUCKY_ONCE: f64 = 0.03;
const LUCKY: f64 = 0.0005;
const FIGURES_MS: i64 = 60_000;
/// Short enough to follow a change, long enough for a number that does not flicker.
const RECENT_MS: i64 = 8_000;
/// Silence for this long is called an outage, even on a line that keeps coming and going.
const HICCUP_MS: i64 = 4_000;
const LARGE_TRIES: u8 = 5;
const LARGE_RETEST_MS: i64 = 3_600_000;

/// By then the packets around a moment have arrived or are lost, which is enough for an opinion.
const FIRST_LOOK_MS: i64 = 4_000;
/// Whoever presses the key twice means the same moment.
const SAME_MOMENT_MS: i64 = 3_000;
/// How long the window goes on talking about the latest moment.
const REMEMBER_MOMENT_MS: i64 = 120_000;
/// Faults that ended this long ago are still of use. They explain moments, and what was measured
/// while they lasted does not show what is usual.
const REMEMBER_FAULT_MS: i64 = 900_000;
/// Whoever comes back to the same game server this soon goes on with the same match.
const SAME_MATCH_MS: i64 = 300_000;
/// A game server that was heard this lately is there, whatever becomes of the pings.
const HEARD_MS: i64 = 2_000;
/// A ping that an interruption has hit was sent this close to it.
const EDGE_MS: i64 = 1_000;
/// Shorter waits for the game's next packet are not worth a word.
const STALL_WORTH_MS: u32 = 100;

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Send(ProbeRequest),
    ResolveDns {
        token: u64,
    },
    /// Fetch something from the web, to tell a dead line from one where only pings are blocked.
    CheckWeb,
    Store(Record),
    /// Forget losses recorded since this wall-clock time.
    Retract {
        since: i64,
    },
    /// The game talks to this server. Find out how it can be measured, and tell `set_game`.
    Approach(SocketAddrV4),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Sample(Sample),
    Gap(Gap),
    Incident(Change),
    /// What this PC did in the time before this.
    Load(i64, Load),
    /// Replaces what was stored about the same moment.
    Moment(Box<Moment>),
    /// What the game and its server did in the second after this.
    Traffic(i64, Second),
    /// Replaces the one with the same beginning.
    Match(Match),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waiting for the network after start or sleep.
    Waking,
    Collecting,
    Healthy,
    /// The fault has just gone. It may return at any moment, so it is too early to say healthy.
    Settling,
    /// Something may be wrong, but the evidence is weak.
    Uncertain,
    Problem,
    /// Windows says the PC itself has no network.
    Disconnected,
    /// Pings are filtered here, but the internet works.
    PingBlocked,
    /// The network lets nothing through before somebody signs in on a page of it.
    SignIn,
}

#[derive(Debug, Clone, Serialize)]
pub struct FindingView {
    pub kind: FaultKind,
    pub segments: Vec<Segment>,
    pub level: Level,
    pub confidence: f64,
    /// How many of the packets are lost, or late when it is a delay.
    pub share_pct: f64,
    pub added_ms: Option<f64>,
    pub hint: Option<Hint>,
    /// Which way the packets get lost.
    pub direction: Option<Direction>,
    /// The longest that the game waited for a packet.
    pub stall_ms: Option<u32>,
    /// What this PC has to do with it, if the line is slow.
    pub usage: Option<Usage>,
    /// Wall-clock milliseconds.
    pub since: i64,
    /// When it stopped, if it did.
    pub until: Option<i64>,
    /// It stops and comes back again and again. Then all of this is about the whole time since it
    /// began, with its pauses.
    pub restless: bool,
}

impl FindingView {
    /// What this PC itself sends and receives, if that is why the line is slow.
    pub fn own_traffic(&self) -> Option<&Usage> {
        let congested = self.hint == Some(Hint::Congestion);
        let usage = self.usage.as_ref();
        usage.filter(|u| congested && u.part == Part::Cause)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StationView {
    #[serde(flatten)]
    pub target: Target,
    pub figures: Figures,
    /// Median reply time of the last seconds.
    pub recent_us: Option<u32>,
    pub baseline_us: Option<u32>,
    pub silent: bool,
    /// Not answering right now.
    pub down: bool,
    /// Whether it only stands in for what lies behind it.
    pub stand_in: bool,
}

/// The latest name lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum DnsView {
    Unchecked,
    Works { rtt_us: u32 },
    Fails,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub at: i64,
    pub mode: Mode,
    pub state: State,
    pub finding: Option<FindingView>,
    pub notes: Vec<Note>,
    pub stations: Vec<StationView>,
    pub dns: DnsView,
    pub link: LinkInfo,
    /// The PC now uses a different router than the one that was set up.
    pub gateway_changed: bool,
    /// What this PC is doing.
    pub load: Option<Load>,
    /// The same, if this PC has been too busy lately to run a game smoothly.
    pub strained: Option<Load>,
    /// The latest moment at which the user felt lag, unless that is long ago.
    pub moment: Option<Moment>,
    /// The game server, while the game talks to one and somebody listens.
    pub server: Option<ServerView>,
    /// Set when the reply times go up and down a lot even while nothing is wrong.
    pub wavers: Option<Wavers>,
}

/// A habit of the line, and not a fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Wavers {
    /// One answer in 20 takes so much longer.
    pub us: u32,
    /// It is the Wi-Fi between the PC and the router, and not the line.
    pub at_home: bool,
}

/// Less than this is hard to feel.
const WAVERS_US: u32 = 20_000;
/// The same for Wi-Fi, where the user can do something about it.
const WIFI_WAVERS_US: u32 = 8_000;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Large {
    Untested {
        tries: u8,
    },
    Works,
    /// Drops large pings on principle, so losing them says nothing.
    Refused {
        again_at: i64,
    },
}

#[derive(Debug)]
struct StationState {
    target: Target,
    /// Where packets go that are to expire at it.
    toward: Ipv4Addr,
    /// A router close to the game server answers when it likes. Its delay is of use, its silence is
    /// not.
    shows: Shows,
    window: Window,
    baseline: Baseline,
    period: i64,
    /// Its next turn, and when that is due.
    turn: i64,
    next_due: i64,
    count: u32,
    silent: bool,
    /// Since when it looks as if it answers only so many pings a second, and is asked less often.
    limited: Option<i64>,
    replied: bool,
    lost_in_row: u32,
    /// Whether the answers were late that together are not one result yet.
    unfinished: Vec<bool>,
    /// How many of those were lost while devices behind this one answered.
    ignored: u32,
    /// When the latest packet that got an answer was sent.
    answered_at: i64,
    large: Large,
}

impl StationState {
    fn new(target: Target) -> StationState {
        StationState {
            // Many game servers never answer pings. Until one does, its silence means nothing.
            silent: !target.answers_ping || target.role == Role::Game,
            target,
            toward: CLOUDFLARE,
            shows: Shows::Everything,
            window: Window::default(),
            baseline: Baseline::default(),
            period: 0,
            turn: 0,
            next_due: 0,
            count: 0,
            limited: None,
            replied: false,
            lost_in_row: 0,
            unfinished: Vec::new(),
            ignored: 0,
            answered_at: i64::MIN,
            large: Large::Untested { tries: 0 },
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct InFlight {
    token: u64,
    target: TargetId,
    sent: Now,
    deadline: i64,
    large: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Waking {
        until: i64,
        gap: Option<(i64, GapReason)>,
    },
    Asleep {
        since: i64,
        gap: (i64, GapReason),
    },
    Live,
}

#[derive(Debug, Default)]
struct Dns {
    next_due: i64,
    asked: Option<(u64, Now)>,
    failures: u32,
    first_failure: i64,
    last_failure: i64,
    last: Option<Option<u32>>,
    /// The latest lookups in a row that took too long: when they were sent, and how long they took.
    slow: Vec<(i64, u32)>,
    /// Lookups sent up to here failed because the line was down, not because of DNS.
    excused_until: i64,
}

/// A moment that is not explained for good yet.
#[derive(Debug, Clone, Copy)]
struct Felt {
    at: Now,
    looked: bool,
}

/// The second opinion on the outage that is going on.
#[derive(Debug, Default)]
struct Web {
    asked_at: Option<i64>,
    /// Whether the web works, and since when that has been the answer.
    answer: Option<(i64, bool)>,
    /// The last two checks agree.
    confirmed: bool,
    /// The last time that it worked.
    worked_at: Option<i64>,
}

/// Whether somebody has to sign in before this network lets anything through.
#[derive(Debug, Default)]
struct SignIn {
    /// The next look, if one is planned.
    due: Option<i64>,
    /// So many times in a row a login page came in place of the real one.
    seen: u32,
}

impl SignIn {
    fn check_at(due: i64) -> SignIn {
        SignIn {
            due: Some(due),
            seen: 0,
        }
    }
}

#[derive(Debug)]
pub struct Engine {
    mode: Mode,
    stations: Vec<StationState>,
    dns_target: TargetId,
    phase: Phase,
    last: Now,
    live_since: i64,
    floor: i64,
    next_token: u64,
    inflight: Vec<InFlight>,
    /// When the pattern of the probes began.
    pattern_since: i64,
    next_eval: i64,
    next_minute: i64,
    dns: Dns,
    web: Web,
    sign_in: SignIn,
    /// The first ping that got lost because pings are blocked, while they are.
    blocked_since: Option<i64>,
    /// Since when the devices on the way are asked more often, and whether it is clear by now which
    /// of them put up with it.
    faster_since: Option<i64>,
    on_trial: bool,
    link: LinkInfo,
    link_down_since: Option<i64>,
    path_faults: Tracker,
    dns_faults: Tracker,
    /// Faults of the line that are over.
    past_faults: Vec<Incident>,
    state: State,
    finding: Option<FindingView>,
    notes: Vec<Note>,
    loads: History,
    stream: Stream,
    /// The match that is on, or else the latest one.
    game: Option<Match>,
    playing: bool,
    felt: Vec<Felt>,
    /// The latest one.
    moment: Option<Moment>,
    waits: Waits,
    /// How much later than usual a reply may be, as far as it is known.
    margin_us: u32,
}

/// Smaller changes of it make no difference.
const LEARNED_US: u32 = 3_000;

impl Engine {
    /// `last_seen` is the time of the last stored measurement, if there is one.
    pub fn new(
        now: Now,
        targets: Vec<Target>,
        dns_target: TargetId,
        last_seen: Option<i64>,
    ) -> Self {
        let mut engine = Engine {
            mode: Mode::Normal,
            stations: Vec::new(),
            dns_target,
            phase: Phase::Waking {
                until: now.mono + WAKE_LIMIT_MS,
                gap: last_seen.map(|t| (t, GapReason::AppClosed)),
            },
            last: now,
            live_since: now.mono,
            floor: now.mono - 1,
            next_token: 1,
            inflight: Vec::new(),
            pattern_since: now.mono,
            next_eval: now.mono,
            next_minute: now.mono + 60_000,
            dns: Dns::default(),
            web: Web::default(),
            sign_in: SignIn::check_at(now.mono + SIGN_IN_FIRST_MS),
            blocked_since: None,
            faster_since: None,
            on_trial: false,
            link: LinkInfo::default(),
            link_down_since: None,
            path_faults: Tracker::new(0),
            dns_faults: Tracker::new(1 << 32),
            past_faults: Vec::new(),
            state: State::Waking,
            finding: None,
            notes: Vec::new(),
            loads: History::default(),
            stream: Stream::default(),
            game: None,
            playing: false,
            felt: Vec::new(),
            moment: None,
            waits: Waits::new(2 << 32),
            margin_us: u32::MAX - LEARNED_US,
        };
        engine.set_targets(now, targets);
        engine
    }

    /// Replaces the probed targets. History of targets that stay is kept.
    pub fn set_targets(&mut self, now: Now, targets: Vec<Target>) -> Vec<Effect> {
        let mut old = std::mem::take(&mut self.stations);
        for target in targets.into_iter().filter(|t| t.role != Role::Dns) {
            let kept = old
                .iter()
                .position(|s| s.target.id == target.id && s.target.address == target.address)
                .map(|i| old.swap_remove(i));
            self.stations.push(match kept {
                Some(state) => StationState { target, ..state },
                None => StationState::new(target),
            });
        }
        // Where the game goes has nothing to do with the devices at home.
        if self.playing && !self.stations.iter().any(|s| s.target.role == Role::Game) {
            let game = old.into_iter().find(|s| s.target.role == Role::Game);
            self.stations.extend(game);
        }
        self.stations.sort_by_key(|s| s.target.role);
        self.floor = now.mono;
        self.reschedule(now);
        self.close_incidents(now)
    }

    /// The PC is on another network, with other devices and another way to everything.
    pub fn change_network(&mut self, now: Now, targets: Vec<Target>) -> Vec<Effect> {
        let mut effects = self.close_incidents(now);
        self.explain_waits(now, true, &mut effects);
        self.explain_moments(now, true, &mut effects);
        self.stations.clear();
        self.past_faults.clear();
        self.sign_in = SignIn::check_at(now.mono + SIGN_IN_FIRST_MS);
        effects.extend(self.set_targets(now, targets));
        // It needs a moment, as after sleep. Until something answers, nothing is claimed.
        match self.phase {
            Phase::Asleep { .. } => {}
            Phase::Waking { gap, .. } => self.wake(now, gap),
            Phase::Live => self.wake(now, None),
        }
        if let Some(server) = self.stream.server().filter(|_| self.playing) {
            effects.push(Effect::Approach(server));
        }
        effects
    }

    /// Measures the server that the game talks to, or a device close to it. `shows` tells what can
    /// be learned from that.
    pub fn set_game(&mut self, now: Now, target: Target, server: Ipv4Addr, shows: Shows) {
        if self.stream.server().is_none_or(|s| *s.ip() != server) {
            return;
        }
        self.stations.retain(|s| s.target.role != Role::Game);
        self.stations.push(StationState {
            toward: server,
            shows,
            ..StationState::new(target)
        });
        self.reschedule(now);
    }

    /// The game has been closed.
    pub fn end_game(&mut self, now: Now) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.explain_waits(now, true, &mut effects);
        effects.extend(self.end_match());
        self.stream.end();
        // What else stands for a game server was there before.
        if self.stations.iter().any(|s| s.toward != CLOUDFLARE) {
            self.stations.retain(|s| s.toward == CLOUDFLARE);
            self.reschedule(now);
        }
        effects
    }

    /// Teaches a target's usual latency from stored minutes, oldest first.
    pub fn seed_baseline(&mut self, target: TargetId, minutes: impl IntoIterator<Item = Minute>) {
        if let Some(s) = self.stations.iter_mut().find(|s| s.target.id == target) {
            if s.baseline.is_new() {
                s.baseline.seed(minutes);
            }
        }
    }

    pub fn set_mode(&mut self, now: Now, mode: Mode) {
        if self.mode != mode {
            self.mode = mode;
            self.faster_since = (mode == Mode::Match).then_some(now.mono);
            self.end_trial();
            // Every match finds out anew, so that no mistake lasts.
            for s in &mut self.stations {
                s.limited = None;
            }
            self.on_trial = mode == Mode::Match;
            self.reschedule(now);
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Runs everything that is due.
    pub fn poll(&mut self, now: Now) -> Vec<Effect> {
        let mut out = Vec::new();
        self.tick(now, &mut out);
        if matches!(self.phase, Phase::Asleep { .. }) {
            return out;
        }
        self.expire(now, &mut out);
        if let Phase::Waking { until, .. } = self.phase {
            if now.mono >= until {
                self.go_live(now, &mut out);
            }
        }
        self.send_due(now, &mut out);
        if self.phase == Phase::Live {
            self.dns_due(now, &mut out);
        }
        if now.mono >= self.next_minute {
            self.next_minute = now.mono + 60_000;
            for s in &mut self.stations {
                let figures = s.window.figures(now.mono - 60_000, now.mono);
                let minute = figures.median_us.zip(figures.high_us);
                if let Some((median, high)) = minute.filter(|_| figures.sent >= 20) {
                    let jitter = figures.jitter_us.unwrap_or(0);
                    s.baseline.push_minute(Minute::new(median, high, jitter));
                }
            }
            out.extend(self.current_match());
        }
        if now.mono >= self.next_eval {
            self.next_eval = now.mono + self.mode.evaluate_every_ms();
            self.evaluate(now, &mut out);
            self.explain_waits(now, false, &mut out);
            self.explain_moments(now, false, &mut out);
        }
        out
    }

    /// When `poll` must be called again at the latest (monotonic).
    pub fn next_wakeup(&self) -> i64 {
        if let Phase::Asleep { since, .. } = self.phase {
            return since + SLEEP_DOUBT_MS;
        }
        let sends = self.stations.iter().map(|s| s.next_due);
        let deadlines = self.inflight.iter().map(|p| p.deadline);
        sends
            .chain(deadlines)
            .chain([self.next_eval])
            .min()
            .unwrap_or(self.next_eval)
    }

    pub fn on_probe(&mut self, now: Now, token: u64, outcome: Outcome) -> Vec<Effect> {
        let mut out = Vec::new();
        self.tick(now, &mut out);
        // Unknown tokens are answers that came after their deadline or from before a gap.
        if let Some(i) = self.inflight.iter().position(|p| p.token == token) {
            let probe = self.inflight.swap_remove(i);
            self.finish(now, probe, outcome, &mut out);
        }
        out
    }

    /// `rtt_us` is `None` when the lookup failed.
    pub fn on_dns(&mut self, now: Now, token: u64, rtt_us: Option<u32>) -> Vec<Effect> {
        let mut out = Vec::new();
        self.tick(now, &mut out);
        if let Some((asked, sent)) = self.dns.asked {
            if asked == token {
                self.finish_dns(now, sent, rtt_us, &mut out);
            }
        }
        out
    }

    pub fn on_web(&mut self, now: Now, answer: Answer) {
        let worked = answer == Answer::Works;
        self.sign_in = match answer {
            Answer::SignIn => SignIn {
                due: Some(now.mono + WEB_EVERY_MS),
                seen: self.sign_in.seen + 1,
            },
            _ => SignIn::default(),
        };
        self.web.confirmed = self.web.answer.is_some_and(|(_, before)| before == worked);
        if !self.web.confirmed {
            self.web.answer = Some((now.mono, worked));
        }
        if worked {
            self.web.worked_at = Some(now.mono);
        }
    }

    pub fn on_link(&mut self, now: Now, link: LinkInfo) {
        let down = matches!(link.state, LinkState::Down | LinkState::NoGateway);
        self.link_down_since = match (down, self.link_down_since) {
            (true, None) => Some(now.mono),
            (true, since) => since,
            (false, _) => None,
        };
        self.link = link;
    }

    /// What this PC did since the last time.
    pub fn on_load(&mut self, now: Now, load: Load) -> Vec<Effect> {
        self.loads.push(now.mono, load.clone());
        vec![Effect::Store(Record::Load(now.wall, load))]
    }

    /// The game's packets that were reported since the last time. None is missing up to `until`, in
    /// monotonic microseconds.
    pub fn on_packets(&mut self, now: Now, packets: Vec<Packet>, until: i64) -> Vec<Effect> {
        let mut out = Vec::new();
        self.tick(now, &mut out);
        for second in self.stream.advance(packets, until) {
            let record = Record::Traffic(now.wall_at(second.at), second);
            out.push(Effect::Store(record));
        }
        for wait in self.stream.take_waits() {
            self.waits.push(wait);
        }
        self.follow_match(now, &mut out);
        out
    }

    /// Some of the game's packets were not reported.
    pub fn on_missed_packets(&mut self) {
        self.stream.skip();
    }

    /// The server that the game talks to.
    pub fn server(&self) -> Option<SocketAddrV4> {
        self.stream.server()
    }

    /// Everything that the game is connected to, in words.
    pub fn connections(&self) -> String {
        self.stream.describe()
    }

    /// The user feels lag right now. It is written down at once and explained a little later.
    pub fn mark(&mut self, now: Now) -> Vec<Effect> {
        let latest = self.felt.last().map(|f| f.at.mono);
        if latest.is_some_and(|at| now.mono - at < SAME_MOMENT_MS) {
            return Vec::new();
        }
        self.felt.push(Felt {
            at: now,
            looked: false,
        });
        let moment = Moment {
            at: now.wall,
            verdict: None,
        };
        self.moment = Some(moment.clone());
        vec![Effect::Store(Record::Moment(Box::new(moment)))]
    }

    /// The next name lookup is due now.
    pub fn check_names(&mut self, now: Now) {
        self.dns.next_due = now.mono;
    }

    /// Windows is about to sleep. What is still on its way will never be answered.
    pub fn on_suspend(&mut self, now: Now) -> Vec<Effect> {
        let mut effects = Vec::new();
        self.tick(now, &mut effects);
        if matches!(self.phase, Phase::Asleep { .. }) {
            return effects;
        }
        let gap = match self.phase {
            Phase::Waking { gap: Some(gap), .. } => gap,
            _ => (now.wall, GapReason::Sleep),
        };
        effects.extend(self.close_incidents(now));
        self.explain_waits(now, true, &mut effects);
        self.explain_moments(now, true, &mut effects);
        effects.extend(self.end_match());
        self.stream.end();
        self.inflight.clear();
        self.dns.asked = None;
        self.phase = Phase::Asleep {
            since: now.mono,
            gap,
        };
        self.state = State::Waking;
        self.finding = None;
        effects
    }

    pub fn on_resume(&mut self, now: Now) {
        if let Phase::Asleep { gap, .. } = self.phase {
            self.wake(now, Some(gap));
        }
        self.last = now;
    }

    /// Forgets what has been wrong until now, so that what follows is judged on its own.
    pub fn start_over(&mut self, now: Now) -> Vec<Effect> {
        let mut effects = self.close_incidents(now);
        self.floor = now.mono;
        if self.phase == Phase::Live && self.state != State::Healthy {
            self.wake(now, None);
        }
        if matches!(self.phase, Phase::Waking { .. }) {
            self.go_live(now, &mut effects);
            self.state = State::Collecting;
        }
        effects
    }

    pub fn snapshot(&self) -> Snapshot {
        let now = self.last;
        let router = self
            .stations
            .iter()
            .find(|s| s.target.role == Role::Router)
            .map(|s| s.target.address);
        Snapshot {
            at: now.wall,
            mode: self.mode,
            state: self.state,
            finding: self.finding.clone(),
            notes: self.notes.clone(),
            stations: self
                .stations
                .iter()
                .map(|s| StationView {
                    target: s.target.clone(),
                    figures: s.window.figures(now.mono - FIGURES_MS, now.mono),
                    recent_us: s.window.figures(now.mono - RECENT_MS, now.mono).median_us,
                    baseline_us: s.baseline.value(),
                    silent: s.silent,
                    down: s.lost_in_row >= 3,
                    stand_in: s.shows == Shows::Delay,
                })
                .collect(),
            dns: match self.dns.last {
                None => DnsView::Unchecked,
                Some(Some(rtt_us)) => DnsView::Works { rtt_us },
                Some(None) => DnsView::Fails,
            },
            link: self.link,
            gateway_changed: matches!(
                (router, self.link.gateway),
                (Some(a), Some(b)) if a != b
            ),
            load: self.loads.latest().cloned(),
            strained: self.loads.strain(now.mono - RECENT_MS, now.mono),
            moment: self
                .moment
                .clone()
                .filter(|m| now.wall - m.at < REMEMBER_MOMENT_MS),
            server: self.stream.view(),
            wavers: self.wavers(),
        }
    }

    fn wavers(&self) -> Option<Wavers> {
        let least = |role: Role| {
            let these = self.stations.iter().filter(|s| s.target.role == role);
            let usual = these.filter_map(|s| s.baseline.usual());
            usual.map(|usual| usual.wavers_us).min()
        };
        let router = least(Role::Router).unwrap_or(0);
        let line = least(Role::Internet)?.saturating_sub(router);
        let at_home = router > line;
        let (us, enough) = match at_home {
            true if self.link.medium == Medium::Wifi => (router, WIFI_WAVERS_US),
            // A cable does not waver. If it does, it is a fault.
            true => return None,
            false => (line, WAVERS_US),
        };
        (us >= enough).then_some(Wavers { us, at_home })
    }

    // ---- time and sleep -------------------------------------------------------------------

    /// Comes first in every call that brings news, whatever order the news arrives in after sleep.
    fn tick(&mut self, now: Now, out: &mut Vec<Effect>) {
        self.notice_pause(now, out);
        self.last = now;
    }

    /// Notices sleep, freezes and clock changes from the time that passed since the last call.
    fn notice_pause(&mut self, now: Now, out: &mut Vec<Effect>) {
        let passed = now.mono - self.last.mono;
        let clock_jump = (now.wall - self.last.wall) - passed;
        if let Phase::Asleep { since, gap } = self.phase {
            let slept = passed > STALL_MS || clock_jump > STALL_MS;
            if slept || now.mono - since >= SLEEP_DOUBT_MS {
                self.wake(now, Some(gap));
            }
            return;
        }
        // On Windows the monotonic clock keeps counting during sleep, so a jump of the wall clock
        // alone means that somebody or something set the time.
        let reason = if passed > STALL_MS {
            GapReason::Paused
        } else if clock_jump.abs() > STALL_MS {
            GapReason::ClockChange
        } else {
            return;
        };
        let gap = match self.phase {
            Phase::Waking { gap, .. } => gap,
            _ => Some((self.last.wall, reason)),
        };
        // Packets lost just before an unannounced pause were lost because of it.
        let since = self.last.wall - RETRACT_MS;
        out.push(Effect::Retract { since });
        let recent = |i: &Incident| i.start >= since;
        if self.path_faults.current().is_some_and(recent) {
            out.extend(self.path_faults.discard().map(incident));
        }
        out.extend(self.close_incidents(self.last));
        self.explain_waits(self.last, true, out);
        self.explain_moments(self.last, true, out);
        self.wake(now, gap);
    }

    fn wake(&mut self, now: Now, gap: Option<(i64, GapReason)>) {
        self.inflight.clear();
        self.dns = Dns {
            last: self.dns.last,
            ..Dns::default()
        };
        self.web = Web::default();
        self.blocked_since = None;
        self.phase = Phase::Waking {
            until: now.mono + WAKE_LIMIT_MS,
            gap,
        };
        self.state = State::Waking;
        self.finding = None;
        self.notes.clear();
        self.reschedule(now);
    }

    /// Measuring counts from `since` on; everything before it was a gap.
    fn go_live(&mut self, since: Now, out: &mut Vec<Effect>) {
        if let Phase::Waking {
            gap: Some((start, reason)),
            ..
        } = self.phase
        {
            if since.wall > start {
                out.push(Effect::Store(Record::Gap(Gap {
                    start,
                    end: since.wall,
                    reason,
                })));
            }
        }
        self.phase = Phase::Live;
        self.live_since = since.mono;
        self.floor = since.mono - 1;
        self.dns.next_due = since.mono;
        self.stream.forget_results();
        for s in &mut self.stations {
            s.window.clear();
            s.lost_in_row = 0;
            s.ignored = 0;
        }
    }

    fn close_incidents(&mut self, now: Now) -> Vec<Effect> {
        [self.path_faults.close(now), self.dns_faults.close(now)]
            .into_iter()
            .flatten()
            .map(incident)
            .collect()
    }

    /// Brings the running incidents up to date in storage.
    pub fn write_progress(&self) -> Vec<Effect> {
        [&self.path_faults, &self.dns_faults]
            .into_iter()
            .filter_map(|faults| faults.progress(self.last))
            .map(incident)
            .chain(self.current_match())
            .collect()
    }

    // ---- the match --------------------------------------------------------------------------

    /// Notices when the game begins to talk to a server, or stops doing so.
    fn follow_match(&mut self, now: Now, out: &mut Vec<Effect>) {
        let known = self.game.filter(|_| self.playing);
        let server = self.stream.server();
        if server != known.map(|m| m.server) {
            out.extend(self.end_match());
        }
        let (Some(server), Some((since, heard))) = (server, self.stream.session()) else {
            return;
        };
        let (start, end) = (now.wall_at(since), now.wall_at(heard));
        if self.playing {
            self.game = self.game.map(|m| Match { end, ..m });
            return;
        }
        self.playing = true;
        let same = |m: &Match| m.server == server && start - m.end < SAME_MATCH_MS;
        let start = self.game.filter(same).map_or(start, |m| m.start);
        self.game = Some(Match { start, end, server });
        out.extend(self.current_match());
        let mut others = self.stations.iter();
        let measured = others.any(|s| s.target.address == *server.ip() || s.toward == *server.ip());
        if !measured {
            out.push(Effect::Approach(server));
        }
    }

    fn current_match(&self) -> Option<Effect> {
        let current = self.game.filter(|_| self.playing)?;
        Some(Effect::Store(Record::Match(current)))
    }

    fn end_match(&mut self) -> Option<Effect> {
        let last = self.current_match();
        self.playing = false;
        last
    }

    // ---- sending and receiving ------------------------------------------------------------

    fn reschedule(&mut self, now: Now) {
        let mode = self.mode;
        let periods: Vec<i64> = self
            .stations
            .iter()
            .map(|s| match s.limited {
                Some(_) => Mode::Normal.period_ms(s.target.role),
                None => mode.period_ms(s.target.role),
            })
            .collect();
        let turns = schedule::stagger(&periods);
        for ((s, period), turn) in self.stations.iter_mut().zip(periods).zip(turns) {
            s.period = period;
            s.turn = turn;
            s.next_due = now.mono + schedule::sent_after(turn);
        }
        self.pattern_since = now.mono;
        self.next_eval = now.mono;
    }

    fn send_due(&mut self, now: Now, out: &mut Vec<Effect>) {
        let timeout = self.mode.timeout_ms();
        for (i, s) in self.stations.iter_mut().enumerate() {
            if now.mono < s.next_due {
                continue;
            }
            // It may be too late for some. Sending them in a burst would measure nothing.
            while s.next_due <= now.mono {
                s.turn += s.period;
                s.next_due = self.pattern_since + schedule::sent_after(s.turn);
            }
            s.count = s.count.wrapping_add(1);
            // The offset keeps the large packets of different targets apart.
            let turn = (s.count.wrapping_add(i as u32)) % schedule::LARGE_EVERY == 0;
            let refused = matches!(s.large, Large::Refused { again_at } if now.mono < again_at);
            // Whether long packets reach the game server is no question, because it gets none.
            let large = turn && !refused && s.target.role != Role::Game;
            let token = self.next_token;
            self.next_token += 1;
            self.inflight.push(InFlight {
                token,
                target: s.target.id,
                sent: now,
                deadline: now.mono + timeout,
                large,
            });
            out.push(Effect::Send(ProbeRequest {
                token,
                address: s.target.address,
                via_ttl: s.target.via_ttl,
                toward: s.toward,
                payload: if large {
                    schedule::LARGE_PAYLOAD
                } else {
                    schedule::SMALL_PAYLOAD
                },
                timeout_ms: timeout as u32,
            }));
        }
    }

    fn expire(&mut self, now: Now, out: &mut Vec<Effect>) {
        while let Some(i) = self.inflight.iter().position(|p| p.deadline <= now.mono) {
            let probe = self.inflight.swap_remove(i);
            self.finish(now, probe, Outcome::Lost(LossCause::Timeout), out);
        }
        if let Some((_, sent)) = self.dns.asked {
            if now.mono - sent.mono >= DNS_TIMEOUT_MS {
                self.finish_dns(now, sent, None, out);
            }
        }
    }

    fn finish(&mut self, now: Now, probe: InFlight, outcome: Outcome, out: &mut Vec<Effect>) {
        let replied = matches!(outcome, Outcome::Reply { .. });
        if matches!(self.phase, Phase::Waking { .. }) {
            if !replied {
                return;
            }
            self.go_live(probe.sent, out);
        }
        if probe.sent.mono < self.live_since {
            return;
        }
        let mut home = self.stations.iter();
        let router = home.find(|s| s.target.role == Role::Router);
        let router = router.and_then(|s| s.baseline.usual());
        let outside = self.stations.iter();
        let outside = outside.filter(|s| s.target.role == Role::Internet);
        let margin = baseline::late_margin_us(outside.filter_map(|s| s.baseline.usual()), router);
        if margin > self.margin_us + LEARNED_US {
            // The line turns out to waver, so what was taken for late before was not.
            for s in &mut self.stations {
                if let Some(usual) = s.baseline.value() {
                    s.window.forgive(usual + margin);
                }
            }
            self.margin_us = margin;
        }
        self.margin_us = self.margin_us.min(margin);
        let Some(i) = self
            .stations
            .iter()
            .position(|s| s.target.id == probe.target)
        else {
            return;
        };
        let role = self.stations[i].target.role;
        let passed_on = self
            .stations
            .iter()
            .any(|s| s.target.role > role && s.answered_at >= probe.sent.mono);
        let s = &mut self.stations[i];

        if probe.large {
            match (s.large, replied) {
                (_, true) => s.large = Large::Works,
                (Large::Works, false) => {}
                (_, false) => {
                    // Only blame the size while small packets get through.
                    if s.lost_in_row == 0 {
                        let tries = match s.large {
                            Large::Untested { tries } => tries + 1,
                            _ => LARGE_TRIES,
                        };
                        s.large = if tries >= LARGE_TRIES {
                            Large::Refused {
                                again_at: now.mono + LARGE_RETEST_MS,
                            }
                        } else {
                            Large::Untested { tries }
                        };
                    }
                    return;
                }
            }
        }

        let rtt_us = match outcome {
            Outcome::Reply { rtt_us } => Some(rtt_us),
            Outcome::Lost(_) => None,
        };
        if replied {
            s.replied = true;
            s.silent = false;
            s.lost_in_row = 0;
            s.ignored = 0;
            s.answered_at = s.answered_at.max(probe.sent.mono);
        } else if !probe.large {
            s.lost_in_row += 1;
            s.ignored += u32::from(passed_on);
        }
        if s.shows == Shows::Delay && !replied {
            return;
        }
        let usual = s.baseline.value();
        let mut late = matches!((rtt_us, usual), (Some(rtt), Some(b)) if rtt > b + margin);
        let mut shows = s.shows;
        // What was sent before that is known may still be on its way.
        let asked_too_often = s.limited.is_some_and(|at| probe.sent.mono <= at);
        if (self.on_trial && role.is_chain() || asked_too_often) && !replied && passed_on {
            shows = Shows::Nothing;
        }
        if shows == Shows::Delay {
            s.unfinished.push(late);
            late = s.unfinished.iter().all(|late| *late);
            match s.unfinished.len() {
                ANSWERS_IN_ONE.. => s.unfinished.clear(),
                _ => shows = Shows::Nothing,
            }
        }
        if let (Some(rtt), false) = (rtt_us, probe.large) {
            s.baseline.push_sample(rtt);
        }
        s.window.push(Entry {
            at: probe.sent.mono,
            rtt_us,
            late,
            large: probe.large,
            shows,
        });
        out.push(Effect::Store(Record::Sample(Sample {
            ts: probe.sent.wall,
            target: probe.target,
            outcome,
            large: probe.large,
        })));
    }

    /// Finds the devices that answer only so many pings a second, and asks those less often.
    fn notice_limits(&mut self, now: Now) {
        let Some(since) = self.faster_since else {
            return;
        };
        let trial_over = now.mono - since >= TRIAL_MS;
        if !trial_over {
            return;
        }
        let from = if self.on_trial {
            since
        } else {
            since.max(now.mono - WATCH_MS)
        };
        let mut behind = Counts::default();
        for s in &self.stations {
            let counts = !s.target.role.is_chain() && !s.silent && s.shows == Shows::Everything;
            if counts {
                behind.add(s.window.lost_since(from));
            }
        }
        let lucky = if self.on_trial { LUCKY_ONCE } else { LUCKY };
        let mut changed = false;
        let asked_often =
            |s: &&mut StationState| s.target.role.is_chain() && !s.silent && s.limited.is_none();
        for s in self.stations.iter_mut().filter(asked_often) {
            let own = s.window.lost_since(from);
            if own.bad < 3 || own.share() < LIMITED {
                continue;
            }
            // The share itself is only known roughly.
            let share = own.share();
            let rough = (share * (1.0 - share) / f64::from(own.total)).sqrt();
            if chance_of(behind, share - rough) < lucky {
                s.limited = Some(now.mono);
                s.window.forget_lost(from, i64::MAX);
                changed = true;
            }
        }
        self.end_trial();
        if changed {
            self.reschedule(now);
        }
    }

    /// What was lost meanwhile by those that have no limit was lost on the line.
    fn end_trial(&mut self) {
        if let (true, Some(since)) = (self.on_trial, self.faster_since) {
            for s in self
                .stations
                .iter_mut()
                .filter(|s| s.shows == Shows::Everything)
            {
                s.window.count_lost(since - 1);
            }
        }
        self.on_trial = false;
    }

    fn dns_due(&mut self, now: Now, out: &mut Vec<Effect>) {
        if self.dns.asked.is_none() && now.mono >= self.dns.next_due {
            let token = self.next_token;
            self.next_token += 1;
            self.dns.asked = Some((token, now));
            out.push(Effect::ResolveDns { token });
        }
    }

    fn finish_dns(&mut self, now: Now, sent: Now, rtt_us: Option<u32>, out: &mut Vec<Effect>) {
        let far = self.stations.iter();
        let far = far.filter(|s| s.target.role == Role::Internet);
        let recent = |s: &StationState| s.window.figures(now.mono - RECENT_MS, now.mono).median_us;
        let ping = far.filter_map(recent).min().unwrap_or(0);
        let playing = self.mode == Mode::Match;
        let dns = &mut self.dns;
        dns.asked = None;
        dns.last = Some(rtt_us);
        // A game needs no names.
        let slow = rtt_us.filter(|rtt| *rtt >= ping + DNS_SLOW_US && !playing);
        match slow {
            Some(rtt) if sent.mono > dns.excused_until => dns.slow.push((sent.mono, rtt)),
            _ => dns.slow.clear(),
        }
        if slow.is_some() {
            dns.failures = 0;
            dns.next_due = now.mono + DNS_RETRY_MS;
        } else if rtt_us.is_some() {
            dns.failures = 0;
            dns.next_due = sent.mono + schedule::DNS_PERIOD_MS;
        } else {
            if sent.mono > dns.excused_until {
                if dns.failures == 0 {
                    dns.first_failure = sent.mono;
                }
                dns.failures += 1;
                dns.last_failure = sent.mono;
            }
            dns.next_due = now.mono + DNS_RETRY_MS;
        }
        out.push(Effect::Store(Record::Sample(Sample {
            ts: sent.wall,
            target: self.dns_target,
            outcome: match rtt_us {
                Some(rtt_us) => Outcome::Reply { rtt_us },
                None => Outcome::Lost(LossCause::Timeout),
            },
            large: false,
        })));
    }

    // ---- judging --------------------------------------------------------------------------

    fn evaluate(&mut self, now: Now, out: &mut Vec<Effect>) {
        if self.phase != Phase::Live {
            return;
        }
        self.notice_silent(now);
        self.notice_limits(now);

        let horizon = self.horizon(now);
        // Once a fault has stopped for certain, its packets say nothing about the next one.
        if let Some(fault) = self.path_faults.closed() {
            if diagnosis::has_stopped(&self.witnesses(), fault, horizon) {
                self.floor = self.floor.max(fault.2);
                self.path_faults.settle();
            }
        }
        let mut verdict = diagnosis::judge(&self.witnesses(), horizon, self.floor);
        self.floor = verdict.floor;
        self.notes = std::mem::take(&mut verdict.notes);
        let troubles = self.troubles(now);
        if let Some(finding) = &mut verdict.active {
            ask_stream(&self.stream, finding, horizon, &troubles);
        }
        for finding in &mut verdict.over {
            ask_stream(&self.stream, finding, finding.last_bad, &troubles);
        }

        // Windows knows at once when the cable is out. That beats waiting for lost packets.
        let unplugged = self.link_down_since.map(|since| {
            let first = since.max(self.live_since);
            let own_link = Segment::PcRouter;
            Finding {
                p_fault: 1.0,
                confidence: 1.0,
                evidence: f64::INFINITY,
                hint: Some(Hint::Cut),
                ..Finding::stated(FaultKind::Outage, own_link, Level::High, first, now.mono)
            }
        });
        let disconnected = unplugged.is_some();
        let mut active = unplugged.or(verdict.active);
        if let Some(f) = &mut active {
            let own_link = f.segments == [Segment::PcRouter];
            if own_link && self.link.medium == Medium::Wifi && f.kind != FaultKind::Outage {
                f.hint = Some(Hint::Wifi);
            }
        }

        // Where nothing outside ever answered a ping, silence may as well come from a filter. The
        // web decides which one it is, before anything is claimed.
        let heard = self.heard_from_outside();
        let silence = active.as_ref().filter(|f| {
            let nothing_yet = !heard && f.kind != FaultKind::Delay;
            !disconnected && (f.kind == FaultKind::Outage || nothing_yet)
        });
        let blocked = match silence {
            None => {
                self.web = Web::default();
                false
            }
            Some(f) => {
                let pause = match self.web.answer {
                    Some((_, true)) if self.web.confirmed => WEB_AGAIN_MS,
                    _ => WEB_EVERY_MS,
                };
                if self.web.asked_at.is_none_or(|t| now.mono - t >= pause) {
                    self.web.asked_at = Some(now.mono);
                    out.push(Effect::CheckWeb);
                }
                // The web answered while pings sent after that still vanished. Where pings used to
                // work, one page alone may have slipped through a loose cable.
                (self.web.confirmed || !heard)
                    && matches!(self.web.answer, Some((at, true)) if at > f.first_bad && horizon > at)
            }
        };
        if self.sign_in.due.is_some_and(|due| now.mono >= due) {
            self.sign_in.due = None;
            out.push(Effect::CheckWeb);
        }
        // One odd answer proves little while everything gets through.
        let sign_in = !disconnected && self.sign_in.seen >= if silence.is_some() { 1 } else { 2 };
        let blocked = blocked || sign_in;
        let silent_since = silence.map(|f| f.first_bad);
        match (blocked, self.blocked_since) {
            (true, None) => self.blocked_since = silent_since,
            (false, Some(since)) => {
                // They get through again, or now the line is dead as well. What was lost before
                // that says nothing about the line.
                let until = self.web.worked_at.filter(|_| silent_since.is_some());
                self.forget_lost(since, until.unwrap_or(horizon));
                self.blocked_since = None;
                return self.evaluate(now, out);
            }
            _ => {}
        }
        let web_failed = matches!(self.web.answer, Some((_, false)));
        let undecided = silent_since.is_some() && !heard && !blocked && !web_failed;
        if blocked || undecided {
            active = None;
        }
        if blocked {
            out.extend(self.path_faults.discard().map(incident));
        } else {
            let changes = self.path_faults.update(now, active.as_ref(), &verdict.over);
            self.remember(now, &changes);
            out.extend(self.waits.give_way(&changes).into_iter().map(incident));
            out.extend(changes.into_iter().map(incident));
            self.look_for_own_traffic(now);
        }

        // Without a working line, failed lookups are only a symptom.
        let line_down = active.as_ref().is_some_and(Finding::is_sure);
        if line_down || undecided || sign_in {
            self.dns.failures = 0;
            self.dns.excused_until = now.mono;
        }
        if active.is_some() || blocked || self.mode == Mode::Match {
            // Whatever makes the line bad makes lookups slow as well.
            self.dns.slow.clear();
        }
        let names = (self.dns.failures >= 2).then(|| {
            let level = match self.dns.failures {
                2 => Level::Medium,
                _ => Level::High,
            };
            let (first, last) = (self.dns.first_failure, self.dns.last_failure);
            Finding {
                evidence: f64::from(self.dns.failures),
                ..Finding::stated(FaultKind::Dns, Segment::Dns, level, first, last)
            }
        });
        let names = names.or_else(|| slow_names(&self.dns.slow));
        let changes = self.dns_faults.update(now, names.as_ref(), &[]);
        out.extend(changes.into_iter().map(incident));

        let certain = active.is_some() && (line_down || self.path_faults.is_certain());
        let answers = self.has_enough_data(horizon) && !undecided && !blocked;
        let quiet = active.is_none() && answers;
        let lull = self.path_faults.lull(now).filter(|_| quiet);
        let restless = self.path_faults.restless(now).filter(|_| quiet);
        if lull.is_some() {
            // The window still talks about the fault, and that these packets may belong to it.
            self.notes
                .retain(|n| !matches!(n, Note::TooFewToJudge { .. }));
        }
        self.state = if disconnected {
            State::Disconnected
        } else if sign_in {
            State::SignIn
        } else if blocked {
            State::PingBlocked
        } else if certain || names.is_some() || restless.is_some() {
            State::Problem
        } else if active.is_some() {
            State::Uncertain
        } else if lull.is_some() {
            State::Settling
        } else if answers {
            State::Healthy
        } else {
            State::Collecting
        };
        self.finding = match (active, names) {
            (Some(fault), None) => Some(self.settled(now, &fault)),
            (Some(fault), Some(_)) if line_down => Some(self.settled(now, &fault)),
            (_, Some(names)) => Some(view(now, &names)),
            (None, None) => restless
                .or(lull.map(|incident| (incident, false)))
                .map(|(incident, comes_and_goes)| looking_back(incident, comes_and_goes)),
        };
    }

    /// Everything sent up to then has been answered or given up.
    fn horizon(&self, now: Now) -> i64 {
        let waiting = |p: &&InFlight| {
            self.stations
                .iter()
                .any(|s| s.target.id == p.target && !s.silent && s.shows == Shows::Everything)
        };
        let sent = self.inflight.iter().filter(waiting).map(|p| p.sent.mono);
        sent.min().map_or(now.mono, |first| first - 1)
    }

    fn witnesses(&self) -> diagnosis::Witnesses<'_> {
        let stations = self.stations.iter().map(|s| diagnosis::Station {
            id: s.target.id,
            role: s.target.role,
            window: &s.window,
            baseline_us: s.baseline.value(),
            silent: s.silent,
            shows: s.shows,
        });
        diagnosis::Witnesses {
            stations: stations.collect(),
            stream: self.stream.server().map(|_| self.stream.window()),
            over_wifi: self.link.medium == Medium::Wifi,
        }
    }

    /// The times of all faults that are known of, in monotonic milliseconds.
    fn troubles(&self, now: Now) -> Vec<(i64, i64)> {
        let running = self.path_faults.current();
        incident::times(self.past_faults.iter().chain(running), now)
    }

    /// Keeps the faults that are over for a while.
    fn remember(&mut self, now: Now, changes: &[Change]) {
        for change in changes {
            let key = match change {
                Change::Write(incident) => incident.key,
                Change::Discard(key) => *key,
            };
            self.past_faults.retain(|i| i.key != key);
            if let Change::Write(incident) = change {
                self.past_faults.push(incident.clone());
            }
        }
        let recent = now.wall - REMEMBER_FAULT_MS;
        self.past_faults
            .retain(|i| i.end.is_none_or(|end| end >= recent));
    }

    /// Finds out whether this PC itself is what makes the line slow.
    fn look_for_own_traffic(&mut self, now: Now) {
        let slow = self.path_faults.current();
        let since = slow
            .filter(|i| i.hint == Some(Hint::Congestion))
            .map(|i| now.mono - (now.wall - i.start));
        if let Some(usage) =
            since.and_then(|since| self.loads.usage(since, now.mono, &self.troubles(now)))
        {
            self.path_faults.note_usage(usage);
        }
    }

    /// Looks at the interruptions that only the game has noticed.
    fn explain_waits(&mut self, now: Now, last_chance: bool, out: &mut Vec<Effect>) {
        let troubles = self.troubles(now);
        for wait in self.waits.due(now, last_chance, &troubles) {
            let (from, to) = (wait.from - EDGE_MS, wait.to + EDGE_MS);
            let hit = |s: &StationState| s.window.counts(Kind::Trouble, from, to).bad > 0;
            if self.stations.iter().any(hit) {
                let at = Now {
                    mono: wait.to,
                    wall: now.wall_at(wait.to),
                };
                let explanation = self.explain(at, self.horizon(now));
                let change = self.waits.explained(now, wait, explanation);
                out.extend(change.map(incident));
            }
        }
    }

    /// Looks at the moments that the user marked, first after a few seconds, and for good when what
    /// followed is known too, or when there is nothing more to come.
    fn explain_moments(&mut self, now: Now, last_chance: bool, out: &mut Vec<Effect>) {
        let horizon = self.horizon(now);
        let mut waiting = std::mem::take(&mut self.felt);
        waiting.retain_mut(|felt| {
            let passed = now.mono - felt.at.mono;
            let done = last_chance || horizon >= felt.at.mono + moment::AROUND_MS;
            if done || (!felt.looked && passed >= FIRST_LOOK_MS) {
                felt.looked = true;
                let moment = Moment {
                    at: felt.at.wall,
                    verdict: Some(self.explain(felt.at, horizon)),
                };
                if self.moment.as_ref().is_some_and(|m| m.at == moment.at) {
                    self.moment = Some(moment.clone());
                }
                out.push(Effect::Store(Record::Moment(Box::new(moment))));
            }
            !done
        });
        self.felt = waiting;
    }

    fn explain(&self, at: Now, horizon: i64) -> moment::Explanation {
        // Lost pings mean nothing where pings are blocked.
        let witnesses = match self.state {
            State::PingBlocked | State::SignIn => diagnosis::Witnesses::default(),
            _ => self.witnesses(),
        };
        let evidence = moment::Evidence {
            witnesses: &witnesses,
            stream: &self.stream,
            loads: &self.loads,
            incidents: &self.past_faults,
        };
        moment::explain(&evidence, at, horizon)
    }

    /// The fault as the user is told about it. Judging anew every second keeps changing its mind
    /// about a weak fault. The running incident goes by the verdict that rests on the most data,
    /// so the place comes from there, and the window agrees with the log.
    fn settled(&self, now: Now, fault: &Finding) -> FindingView {
        let (since, incident) = self.path_faults.background(now, fault);
        let dead = fault.kind == FaultKind::Outage && now.mono - fault.first_bad >= HICCUP_MS;
        let restless = self.path_faults.restless(now).filter(|_| !dead);
        if let Some((incident, comes_and_goes)) = restless {
            return looking_back(incident, comes_and_goes);
        }
        let mut settled = FindingView {
            since,
            ..view(now, fault)
        };
        if let Some(incident) = incident {
            settled.segments.clone_from(&incident.segments);
            settled.level = incident.level;
            settled.confidence = incident.confidence;
            settled.direction = incident.direction;
            settled.stall_ms = incident.stall_ms;
            settled.usage.clone_from(&incident.usage);
        }
        settled
    }

    /// A device that never answers while later ones do is ignoring pings, and so is a game server
    /// that goes on sending.
    fn notice_silent(&mut self, now: Now) {
        let session = self.stream.session();
        let sends = session.is_some_and(|(_, heard)| now.mono - heard < HEARD_MS);
        for s in &mut self.stations {
            let stopped = sends && s.target.role == Role::Game && s.lost_in_row >= SILENT_AFTER;
            s.silent |= stopped || (s.target.role.is_chain() && s.ignored >= SILENT_AFTER);
        }
    }

    fn forget_lost(&mut self, from: i64, to: i64) {
        for s in &mut self.stations {
            s.window.forget_lost(from, to);
        }
    }

    /// Whether a public server has answered at all since the start.
    pub fn was_online(&self) -> bool {
        let mut stations = self.stations.iter();
        stations.any(|s| s.target.role == Role::Internet && s.replied)
    }

    /// Whether a public server answered a ping during this run or on the day before.
    fn heard_from_outside(&self) -> bool {
        self.stations
            .iter()
            .filter(|s| s.target.role == Role::Internet)
            .any(|s| s.replied || !s.baseline.is_new())
    }

    fn has_enough_data(&self, horizon: i64) -> bool {
        self.stations
            .iter()
            .filter(|s| s.target.role == Role::Internet)
            .any(|s| s.window.between(self.live_since - 1, horizon).count() >= 3)
    }
}

fn incident(change: Change) -> Effect {
    Effect::Store(Record::Incident(change))
}

/// Adds what the game's own packets tell about a fault, as far as it is known until then.
fn ask_stream(stream: &Stream, finding: &mut Finding, until: i64, troubles: &[(i64, i64)]) {
    let lost = matches!(
        finding.kind,
        FaultKind::Loss | FaultKind::Stall | FaultKind::Outage
    );
    let from = finding.first_bad;
    let waited = stream.window().counts(Kind::Loss, from - 1, until).bad > 0;
    if lost && waited {
        // It ends with the first packet that arrives again.
        let gaps = stream.longest_gaps(from, until + 1_000);
        let longest = gaps.map(|(receive, _)| receive);
        finding.stall_ms = longest.filter(|ms| *ms >= STALL_WORTH_MS);
    }
    if finding.kind == FaultKind::Loss {
        finding.compared = stream.compare(finding.pings, from, until, troubles);
    }
}

fn view(now: Now, f: &Finding) -> FindingView {
    FindingView {
        kind: f.kind,
        segments: f.segments.clone(),
        level: f.level,
        confidence: f.confidence,
        share_pct: f.rate * 100.0,
        added_ms: f.added_us.map(|us| f64::from(us) / 1000.0),
        hint: f.hint,
        direction: f.compared.and_then(|c| c.direction),
        stall_ms: f.stall_ms,
        usage: None,
        since: now.wall_at(f.first_bad),
        until: None,
        restless: false,
    }
}

/// How likely it is that no more than these are bad when each of them is with this probability.
fn chance_of(counts: Counts, share: f64) -> f64 {
    let (n, p) = (f64::from(counts.total), share.min(0.999));
    let mut exactly = (1.0 - p).powf(n);
    let mut sum = exactly;
    for k in 1..=counts.bad {
        let k = f64::from(k);
        exactly *= (n - k + 1.0) / k * p / (1.0 - p);
        sum += exactly;
    }
    sum
}

fn slow_names(slow: &[(i64, u32)]) -> Option<Finding> {
    let count = slow.len() as u32;
    let (&(first, _), &(last, _)) = (slow.first()?, slow.last()?);
    let level = match count {
        ..DNS_SLOW_TIMES => return None,
        DNS_SLOW_TIMES => Level::Medium,
        _ => Level::High,
    };
    let lately = slow.iter().rev().take(DNS_SLOW_TIMES as usize);
    let mut took: Vec<u32> = lately.map(|(_, us)| *us).collect();
    took.sort_unstable();
    Some(Finding {
        evidence: f64::from(count),
        rate: 0.0,
        added_us: Some(took[took.len() / 2]),
        ..Finding::stated(FaultKind::Dns, Segment::Dns, level, first, last)
    })
}

/// A fault that has stopped, or that keeps stopping, as its incident knows it.
fn looking_back(incident: Incident, restless: bool) -> FindingView {
    FindingView {
        kind: incident.kind,
        segments: incident.segments,
        level: incident.level,
        confidence: incident.confidence,
        share_pct: incident.loss_pct,
        added_ms: (incident.added_ms > 0.0).then_some(incident.added_ms),
        hint: incident.hint,
        direction: incident.direction,
        stall_ms: incident.stall_ms,
        usage: incident.usage,
        since: incident.start,
        until: incident.end,
        restless,
    }
}
