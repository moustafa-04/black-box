//! What the timing of the game's own packets tells. The optional service reports when the game sent
//! or received something, how large it was and where it went or came from, and nothing else.
//!
//! These packets show two things that pings cannot. The server keeps sending by itself, so a gap in
//! what arrives means trouble on the way here, even if the server never answers a ping. And while a
//! ping goes there and back, they go one way, which tells the upload from the download.

use crate::stats;
use crate::window::{Counts, Entry, Shows, Window};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::net::SocketAddrV4;

/// Times in here are microseconds, except where they leave.
const MS: i64 = 1_000;
const SECOND: i64 = 1_000 * MS;

/// The game and its server never stop talking to each other. Voice chat reaches the same pace, but
/// only while somebody speaks.
const LEAST_PER_SECOND: u32 = 10;
/// It takes so many seconds to know, and at most one in five may be quieter.
const ENOUGH_SECONDS: usize = 5;
const RECENT_SECONDS: usize = 10;
const RECENT: i64 = RECENT_SECONDS as i64 * SECOND;
/// Whoever sends so many times as much is the server, and what was taken for it is not.
const CLEARLY_MORE: u64 = 2;
/// If neither side says anything for so long, the match is over, and also if the server alone does
/// not for a while longer.
const OVER: i64 = 5 * SECOND;
const GIVEN_UP: i64 = 10 * SECOND;

/// A wait for the next packet that a player feels: about as long as the game can bridge.
const STALL: i64 = 100 * MS;
/// The same for a server that sends less often.
const STALL_IN_SPACINGS: i64 = 6;
/// Shorter waits for the server are bridged by the game. Longer ones are felt.
pub const FELT_MS: u32 = 200;
/// A stretch without a stall counts as one good result.
const SLICE: i64 = 250 * MS;
/// The usual spacing is the median of so many.
const SPACINGS: usize = 100;

/// As long as the longest diagnosis window.
const KEEP_MS: i64 = 905_000;
/// A fault is compared with so many seconds before it, but not with those right before it. Often it
/// has begun a little earlier than it seems.
const CALM: usize = 60;
const ENOUGH_CALM: usize = 10;
const EDGE_MS: i64 = 5_000;
/// No server sends more evenly than this, as a share.
const LEAST_DOUBT: f64 = 0.004;

/// One packet of the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet {
    /// Monotonic microseconds.
    pub at: i64,
    pub incoming: bool,
    pub size: u16,
    pub remote: SocketAddrV4,
}

/// What the game and its server did in one second.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Second {
    /// When it began, in milliseconds.
    pub at: i64,
    pub received: u32,
    pub sent: u32,
    /// The longest waits for a packet that ended in it.
    pub receive_gap_ms: u32,
    pub send_gap_ms: u32,
}

/// The game went on sending, and nothing came back for so long that it was felt. In monotonic
/// milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Upload,
    Download,
}

/// What comes out if the game's packets are compared with the pings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compared {
    /// The number of lost pings that it rests on.
    pub lost: u32,
    /// `None` where it is not clear, or where it is both.
    pub direction: Option<Direction>,
}

/// Everything the game exchanges with one address.
#[derive(Debug)]
struct Flow {
    remote: SocketAddrV4,
    since: i64,
    /// When its latest packets arrived and left, and their sizes, oldest first.
    received: VecDeque<(i64, u16)>,
    sent: VecDeque<(i64, u16)>,
}

impl Flow {
    fn new(remote: SocketAddrV4, since: i64) -> Flow {
        Flow {
            remote,
            since,
            received: VecDeque::new(),
            sent: VecDeque::new(),
        }
    }

    fn forget_before(&mut self, time: i64) {
        for packets in [&mut self.received, &mut self.sent] {
            while packets.front().is_some_and(|(at, _)| *at < time) {
                packets.pop_front();
            }
        }
    }

    fn bytes_received(&self) -> u64 {
        self.received.iter().map(|(_, size)| u64::from(*size)).sum()
    }

    /// Whether both sides have been talking all the time.
    fn is_steady(&self, until: i64) -> bool {
        let known = ((until - self.since) / SECOND).clamp(0, RECENT_SECONDS as i64) as usize;
        let per_second = |packets: &VecDeque<(i64, u16)>| {
            let mut counts = [0u32; RECENT_SECONDS];
            for (at, _) in packets {
                if let Some(count) = counts.get_mut(((until - at) / SECOND) as usize) {
                    *count += 1;
                }
            }
            counts
        };
        let (received, sent) = (per_second(&self.received), per_second(&self.sent));
        let both = received.iter().zip(&sent).take(known);
        let busy = both.filter(|(r, s)| r.min(s) >= &&LEAST_PER_SECOND).count();
        busy >= ENOUGH_SECONDS && busy * 5 >= known * 4
    }

    /// For whoever has to find out what went wrong.
    fn describe(&self, until: i64) -> String {
        let seconds = (until - self.since).clamp(SECOND, RECENT) as f64 / SECOND as f64;
        let rate = |packets: &VecDeque<(i64, u16)>| {
            let bytes: u64 = packets.iter().map(|(_, size)| u64::from(*size)).sum();
            let each = bytes / packets.len().max(1) as u64;
            format!("{:.0}/s of {each} B", packets.len() as f64 / seconds)
        };
        format!(
            "{} in {} out {}",
            self.remote,
            rate(&self.received),
            rate(&self.sent)
        )
    }
}

/// The usual time between two packets.
#[derive(Debug, Default)]
struct Spacing(VecDeque<u32>);

impl Spacing {
    fn of(packets: &VecDeque<(i64, u16)>) -> Spacing {
        let mut spacing = Spacing::default();
        for (one, next) in packets.iter().zip(packets.iter().skip(1)) {
            spacing.push(next.0 - one.0);
        }
        spacing
    }

    fn push(&mut self, gap: i64) {
        self.0.push_back(gap.clamp(0, SECOND) as u32);
        if self.0.len() > SPACINGS {
            self.0.pop_front();
        }
    }

    fn usual(&self) -> i64 {
        let median = stats::median(&mut self.0.iter().copied().collect::<Vec<_>>());
        i64::from(median.unwrap_or(0)).max(MS)
    }
}

/// The game server of the match that is on.
#[derive(Debug)]
struct Server {
    remote: SocketAddrV4,
    since: i64,
    received_at: i64,
    sent_at: i64,
    /// How many packets the game has sent since the last one that arrived.
    sent_meanwhile: i64,
    receive_spacing: Spacing,
    send_spacing: Spacing,
    /// The results reach up to here.
    judged: i64,
    /// The one that is not over yet.
    second: Second,
    /// Something is missing before the next packet, so there is no telling how long the wait was.
    blind: bool,
}

/// The server as the window shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ServerView {
    pub address: SocketAddrV4,
    /// Packets in the last whole second.
    pub received: u32,
    pub sent: u32,
    /// The longest wait for a packet from it in the last minute.
    pub longest_gap_ms: u32,
}

#[derive(Debug)]
pub struct Stream {
    /// Not looked at yet, because earlier ones may still come.
    waiting: Vec<Packet>,
    /// Everything up to here has been looked at.
    until: i64,
    flows: Vec<Flow>,
    server: Option<Server>,
    /// Those that are over, oldest first.
    seconds: VecDeque<Second>,
    /// The first second that has not been handed out yet.
    next: i64,
    /// Those that have not been handed out yet.
    waits: Vec<Wait>,
    window: Window,
}

impl Default for Stream {
    fn default() -> Stream {
        /// Before anything that can happen, and far enough from the end of the numbers.
        const NEVER: i64 = i64::MIN / 4;
        Stream {
            waiting: Vec::new(),
            until: NEVER,
            flows: Vec::new(),
            server: None,
            seconds: VecDeque::new(),
            next: NEVER,
            waits: Vec::new(),
            window: Window::default(),
        }
    }
}

impl Stream {
    /// `until` is the time up to which no packet is missing, in monotonic microseconds. Returns the
    /// seconds of the match that are over since the last call. Those at its end, when the server
    /// had stopped sending, are never returned.
    pub fn advance(
        &mut self,
        packets: impl IntoIterator<Item = Packet>,
        until: i64,
    ) -> Vec<Second> {
        self.waiting.extend(packets);
        self.waiting.sort_by_key(|p| p.at);
        let ready = self.waiting.partition_point(|p| p.at <= until);
        let ready: Vec<Packet> = self.waiting.drain(..ready).collect();
        let last_choice = self.until.div_euclid(SECOND);
        for packet in ready {
            // One that comes too late is taken as if it had just been sent.
            let at = packet.at.max(self.until);
            self.file(Packet { at, ..packet });
        }
        self.until = self.until.max(until);
        self.end_seconds(self.until);
        let new = self.confirmed();
        if self.until.div_euclid(SECOND) != last_choice {
            self.choose_server();
        }
        new
    }

    /// The waits that ended since the last call.
    pub fn take_waits(&mut self) -> Vec<Wait> {
        std::mem::take(&mut self.waits)
    }

    /// Packets are missing from the report, so what looks like a gap may be none.
    pub fn skip(&mut self) {
        if let Some(server) = &mut self.server {
            server.blind = true;
        }
    }

    /// What was good or bad until now does not count any more.
    pub fn forget_results(&mut self) {
        self.window.clear();
    }

    /// The game is over, or nobody reports its packets any more.
    pub fn end(&mut self) {
        *self = Stream::default();
    }

    pub fn server(&self) -> Option<SocketAddrV4> {
        self.server.as_ref().map(|s| s.remote)
    }

    /// Since when the game has been talking to its server, and when it last heard from it, in
    /// monotonic milliseconds.
    pub fn session(&self) -> Option<(i64, i64)> {
        let server = self.server.as_ref()?;
        Some((server.since / MS, server.received_at / MS))
    }

    /// Good and bad results like those of pings. They only show what happens on the way here.
    pub fn window(&self) -> &Window {
        &self.window
    }

    /// `None` until something can be said about the server.
    pub fn view(&self) -> Option<ServerView> {
        let address = self.server()?;
        let last = self.seconds.back().copied()?;
        let longest = self.longest_gaps(last.at - 60_000, last.at + 1_000);
        Some(ServerView {
            address,
            received: last.received,
            sent: last.sent,
            longest_gap_ms: longest.map_or(0, |gaps| gaps.0),
        })
    }

    /// The longest waits for a packet from the server, and for one to it, that ended after `from`
    /// and up to `to`. A game that hangs neither sends nor receives.
    pub fn longest_gaps(&self, from: i64, to: i64) -> Option<(u32, u32)> {
        let current = self.server.as_ref().map(|s| s.second);
        let seconds = self.seconds.iter().chain(current.as_ref());
        let seconds = seconds.filter(|s| s.at + 1_000 > from && s.at < to && s.received > 0);
        let longest = |of: fn(&Second) -> u32| seconds.clone().map(of).max();
        Some((longest(|s| s.receive_gap_ms)?, longest(|s| s.send_gap_ms)?))
    }

    /// Which way the packets got lost of which `pings` tells, between `from` and `to`. `None` where
    /// there is nothing to compare with: what is usual can only be seen outside of the `troubles`,
    /// the times of all faults that are known of.
    pub fn compare(
        &self,
        pings: Counts,
        from: i64,
        to: i64,
        troubles: &[(i64, i64)],
    ) -> Option<Compared> {
        let calm = |s: &&Second| {
            let apart =
                |(begun, over): &(i64, i64)| s.at + 1_000 <= begun - EDGE_MS || s.at >= *over;
            i64::from(s.receive_gap_ms) < STALL / MS && troubles.iter().all(apart)
        };
        let earlier = self.seconds.iter().rev();
        let earlier = earlier.filter(|s| s.at + 1_000 <= from - EDGE_MS);
        let received = |s: &Second| f64::from(s.received);
        let before: Vec<f64> = earlier.filter(calm).take(CALM).map(received).collect();
        let (usual, spread) = mean_and_spread(&before)?;
        let whole = self.seconds.iter();
        let whole = whole.filter(|s| s.at >= from && s.at + 1_000 <= to);
        let during: Vec<f64> = whole.map(received).collect();
        if before.len() < ENOUGH_CALM || during.is_empty() || usual < 1.0 {
            return None;
        }
        let seconds = during.len() as f64;
        let expected = usual * seconds;
        let missing = 1.0 - during.iter().sum::<f64>() / expected;
        let doubt = LEAST_DOUBT + spread / usual / seconds.sqrt();
        Some(Compared {
            lost: pings.bad,
            direction: which_way(pings, missing, doubt, expected),
        })
    }

    /// All connections of the game with their pace.
    pub fn describe(&self) -> String {
        let flows = self.flows.iter().map(|f| f.describe(self.until));
        flows.collect::<Vec<_>>().join(", ")
    }

    // ---- packet by packet, in the order of their times --------------------------------------

    fn file(&mut self, packet: Packet) {
        self.end_seconds(packet.at);
        self.until = packet.at;
        let known = self.flows.iter().position(|f| f.remote == packet.remote);
        let index = known.unwrap_or_else(|| {
            self.flows.push(Flow::new(packet.remote, packet.at));
            self.flows.len() - 1
        });
        let flow = &mut self.flows[index];
        let same_way = match packet.incoming {
            true => &mut flow.received,
            false => &mut flow.sent,
        };
        same_way.push_back((packet.at, packet.size));
        if let Some(server) = &mut self.server {
            if server.remote == packet.remote {
                self.waits.extend(server.note(packet, &mut self.window));
            }
        }
    }

    /// Closes the seconds that are over at this time.
    fn end_seconds(&mut self, time: i64) {
        let Some(server) = &mut self.server else {
            return;
        };
        while time >= (server.second.at + 1_000) * MS {
            self.seconds.push_back(server.second);
            server.second = Second {
                at: server.second.at + 1_000,
                ..Second::default()
            };
        }
        let keep = time / MS - KEEP_MS;
        while self.seconds.front().is_some_and(|s| s.at < keep) {
            self.seconds.pop_front();
        }
    }

    /// The seconds not handed out yet after which the server went on sending.
    fn confirmed(&mut self) -> Vec<Second> {
        let Some((_, heard)) = self.session() else {
            return Vec::new();
        };
        let new = self.seconds.iter();
        let new = new.filter(|s| s.at >= self.next && s.at + 1_000 <= heard);
        let new: Vec<Second> = new.copied().collect();
        self.next = new.last().map_or(self.next, |s| s.at + 1_000);
        new
    }

    fn choose_server(&mut self) {
        for flow in &mut self.flows {
            flow.forget_before(self.until - RECENT);
        }
        self.flows
            .retain(|f| !f.received.is_empty() || !f.sent.is_empty());

        let over = |s: &Server| {
            let silent = self.until - s.received_at;
            silent >= GIVEN_UP || silent.min(self.until - s.sent_at) >= OVER
        };
        if self.server.as_ref().is_some_and(over) {
            let heard = self.session().map_or(0, |s| s.1);
            self.seconds.retain(|s| s.at + 1_000 <= heard);
            self.server = None;
        }
        let (current, others): (Vec<&Flow>, Vec<&Flow>) = self
            .flows
            .iter()
            .partition(|f| Some(f.remote) == self.server());
        let steady = others.into_iter().filter(|f| f.is_steady(self.until));
        let Some(flow) = steady.max_by_key(|f| f.bytes_received()) else {
            return;
        };
        let usual = current.first().map_or(0, |f| f.bytes_received());
        if self.server.is_some() && flow.bytes_received() < CLEARLY_MORE * usual {
            return;
        }
        let last = |packets: &VecDeque<(i64, u16)>| packets.back().map_or(self.until, |p| p.0);
        self.server = Some(Server {
            remote: flow.remote,
            since: flow.since,
            received_at: last(&flow.received),
            sent_at: last(&flow.sent),
            sent_meanwhile: 0,
            receive_spacing: Spacing::of(&flow.received),
            send_spacing: Spacing::of(&flow.sent),
            judged: self.until,
            // Only whole seconds can be compared with each other.
            second: Second {
                at: (self.until.div_euclid(SECOND) + 1) * 1_000,
                ..Second::default()
            },
            blind: false,
        });
        // What went wrong with another server says nothing about this one.
        self.window.clear();
        self.seconds.clear();
    }
}

impl Server {
    fn note(&mut self, packet: Packet, window: &mut Window) -> Option<Wait> {
        let at = packet.at;
        // If nobody has said anything for so long, the PC may have slept.
        let paused = at - self.received_at.max(self.sent_at) >= OVER;
        if self.blind || paused {
            self.blind = false;
            (self.received_at, self.sent_at, self.judged) = (at, at, at);
            self.sent_meanwhile = 0;
        }
        let counted = at >= self.second.at * MS;
        let second = &mut self.second;
        if !packet.incoming {
            let gap = at - self.sent_at;
            self.send_spacing.push(gap);
            self.sent_at = at;
            self.sent_meanwhile += 1;
            if counted {
                second.sent += 1;
                second.send_gap_ms = second.send_gap_ms.max((gap / MS) as u32);
            }
            return None;
        }

        let gap = at - self.received_at;
        if counted {
            second.received += 1;
            second.receive_gap_ms = second.receive_gap_ms.max((gap / MS) as u32);
        }
        let mut felt = None;
        if gap >= STALL && gap >= STALL_IN_SPACINGS * self.receive_spacing.usual() {
            self.good_until(self.received_at, window);
            // A game that hangs says nothing about the server.
            let went_on = 2 * self.sent_meanwhile * self.send_spacing.usual() >= gap;
            if went_on {
                let count = ((gap + SLICE / 2) / SLICE).max(1);
                for i in 0..count {
                    let middle = self.received_at + gap * (2 * i + 1) / (2 * count);
                    window.push(result(middle, false));
                }
                felt = (gap >= i64::from(FELT_MS) * MS).then_some(Wait {
                    from: self.received_at / MS,
                    to: at / MS,
                });
            }
            self.judged = at;
        } else {
            self.good_until(at, window);
        }
        self.receive_spacing.push(gap);
        self.received_at = at;
        self.sent_meanwhile = 0;
        felt
    }

    fn good_until(&mut self, time: i64, window: &mut Window) {
        while time - self.judged >= SLICE {
            self.judged += SLICE;
            window.push(result(self.judged, true));
        }
    }
}

fn result(at: i64, good: bool) -> Entry {
    Entry {
        at: at / MS,
        rtt_us: good.then_some(0),
        late: false,
        large: false,
        shows: Shows::Arrival,
    }
}

fn mean_and_spread(values: &[f64]) -> Option<(f64, f64)> {
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count;
    let square = values.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / count;
    (!values.is_empty()).then_some((mean, square.sqrt()))
}

/// How sure it has to be.
const CLEAR: f64 = 0.9;
/// The shares that may get lost in one direction are tried from a few in a thousand to nearly all,
/// in even steps of their log-odds.
const FIRST_ODDS: f64 = -5.25;
const ODDS_STEP: f64 = 0.15;
const ODDS: usize = 81;
/// Losses in both directions are about as bad if they are no more steps apart than this, which is
/// about two to one. If they are further apart, only the worse one matters.
const ALIKE: usize = 5;
/// Pings and packets do not meet exactly the same loss, because it comes and goes.
const UNEVEN: f64 = 0.1;

/// Compares three explanations: what goes up gets lost, what comes down, or both about as much. A
/// ping has to get through both ways, and the server's packets only one. `missing` is the share of
/// those that did not arrive out of about `expected`, and `doubt` how much it varies when all is
/// well.
fn which_way(pings: Counts, missing: f64, doubt: f64, expected: f64) -> Option<Direction> {
    let share = |step: usize| 1.0 / (1.0 + (-FIRST_ODDS - ODDS_STEP * step as f64).exp());
    let (bad, good) = (f64::from(pings.bad), f64::from(pings.total - pings.bad));
    let there_and_back = |up: f64, down: f64| {
        let lost = (1.0 - (1.0 - up) * (1.0 - down)).clamp(0.000_5, 0.999_5);
        bad * lost.ln() + good * (1.0 - lost).ln()
    };
    let one_way = |down: f64| {
        let uneven = UNEVEN * down;
        let spread = (doubt * doubt + uneven * uneven + down * (1.0 - down) / expected).sqrt();
        let off = (missing - down) / spread;
        -0.5 * off * off - spread.ln()
    };
    let (mut up, mut down, mut both) = (f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let (mut singles, mut pairs) = (0.0f64, 0.0f64);
    let nothing_down = one_way(0.0);
    for step in 0..ODDS {
        let this = share(step);
        let arrives = one_way(this);
        singles += 1.0;
        up = stats::ln_add(up, there_and_back(this, 0.0) + nothing_down);
        down = stats::ln_add(down, there_and_back(0.0, this) + arrives);
        for other in step.saturating_sub(ALIKE)..(step + ALIKE + 1).min(ODDS) {
            pairs += 1.0;
            both = stats::ln_add(both, there_and_back(share(other), this) + arrives);
        }
    }
    let (up, down, both) = (up - singles.ln(), down - singles.ln(), both - pairs.ln());
    let sum = stats::ln_add(up, stats::ln_add(down, both));
    if up - sum >= CLEAR.ln() {
        Some(Direction::Upload)
    } else if down - sum >= CLEAR.ln() {
        Some(Direction::Download)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::Rng;
    use crate::window::Kind;

    const MATCH: &str = "37.244.0.10:26503";
    const NEXT: &str = "37.244.0.99:26511";
    const VOICE: &str = "74.201.0.5:5060";

    fn from(at: i64, incoming: bool, size: u16, remote: &str) -> Packet {
        Packet {
            at: at * MS,
            incoming,
            size,
            remote: remote.parse().unwrap(),
        }
    }

    /// A conversation with a packet each way every so many milliseconds.
    fn talk(remote: &str, times: std::ops::Range<i64>, every: usize, size: u16) -> Vec<Packet> {
        let ticks = times.step_by(every);
        let both = |at| {
            [
                from(at, true, size, remote),
                from(at + 3, false, 90, remote),
            ]
        };
        ticks.flat_map(both).collect()
    }

    /// The match that everything else here is about.
    fn game(times: std::ops::Range<i64>) -> Vec<Packet> {
        talk(MATCH, times, 16, 380)
    }

    /// Without what the server sent between these two times.
    fn without(mut packets: Vec<Packet>, times: std::ops::Range<i64>) -> Vec<Packet> {
        packets.retain(|p| !p.incoming || !times.contains(&(p.at / MS)));
        packets
    }

    #[derive(Default)]
    struct Play {
        stream: Stream,
        now: i64,
        seconds: Vec<Second>,
        servers: Vec<Option<String>>,
    }

    impl Play {
        /// Reports everything up to this time in the way the service does, ten times a second.
        fn hear(&mut self, packets: &[Packet], until: i64) {
            while self.now < until {
                let next = (self.now + 100).min(until);
                let new = packets.iter().copied();
                let new = new.filter(|p| (self.now * MS..next * MS).contains(&p.at));
                self.seconds.extend(self.stream.advance(new, next * MS - 1));
                self.now = next;
                let server = self.stream.server().map(|s| s.to_string());
                if self.servers.last() != Some(&server) {
                    self.servers.push(server);
                }
            }
        }

        fn of(packets: &[Packet], until: i64) -> Play {
            let mut play = Play::default();
            play.hear(packets, until);
            play
        }

        fn counts(&self, from: i64, to: i64) -> (u32, u32) {
            let counts = self.stream.window().counts(Kind::Loss, from, to);
            (counts.bad, counts.total)
        }
    }

    #[test]
    fn the_server_is_found_within_seconds() {
        let play = Play::of(&game(0..20_000), 20_000);
        assert_eq!(play.servers, [None, Some(MATCH.to_owned())]);
        let mut play = Play::default();
        play.hear(&game(0..20_000), 6_100);
        assert_eq!(play.stream.server(), Some(MATCH.parse().unwrap()));
        assert_eq!(play.stream.session().unwrap().0, 0, "from its first packet");
    }

    #[test]
    fn people_talking_are_not_a_match() {
        // Both sides speak, but nobody speaks all the time.
        let mut voice = Vec::new();
        for start in [0, 9_000, 16_000, 31_000] {
            voice.extend(talk(VOICE, start..start + 4_000, 20, 110));
        }
        let play = Play::of(&voice, 40_000);
        assert_eq!(play.servers, [None]);

        voice.extend(game(12_000..40_000));
        let play = Play::of(&voice, 40_000);
        assert_eq!(play.servers, [None, Some(MATCH.to_owned())]);
    }

    #[test]
    fn an_open_microphone_gives_way_to_the_match() {
        // The slow server of somebody who limits what the game may use.
        let mut packets = talk(VOICE, 0..60_000, 20, 110);
        packets.extend(talk(MATCH, 20_000..60_000, 48, 700));
        let play = Play::of(&packets, 60_000);
        let expected = [None, Some(VOICE.to_owned()), Some(MATCH.to_owned())];
        assert_eq!(play.servers, expected);
    }

    #[test]
    fn one_match_follows_the_other() {
        let mut packets = game(0..20_000);
        packets.extend(talk(NEXT, 21_000..50_000, 16, 380));
        let play = Play::of(&packets, 60_000);
        let expected = [
            None,
            Some(MATCH.to_owned()),
            None,
            Some(NEXT.to_owned()),
            None,
        ];
        assert_eq!(play.servers, expected);
        // Neither the end of the first one nor that of the second is trouble.
        assert_eq!(play.counts(0, 60_000).0, 0);
        assert!(
            play.seconds.iter().all(|s| s.received >= 62),
            "{:?}",
            play.seconds
        );
    }

    #[test]
    fn an_even_stream_is_a_good_witness() {
        let play = Play::of(&game(0..30_000), 30_000);
        assert_eq!(play.counts(10_000, 20_000), (0, 40));
        let view = play.stream.view().unwrap();
        assert!((62..=63).contains(&view.received) && view.sent.abs_diff(view.received) <= 1);
        assert_eq!(view.longest_gap_ms, 16);
        let gaps = play.stream.longest_gaps(10_000, 20_000);
        assert_eq!(gaps, Some((16, 16)));
    }

    #[test]
    fn a_longer_silence_weighs_more() {
        for (length, bad) in [(80, 0), (150, 1), (500, 2), (2_000, 8)] {
            let packets = without(game(0..30_000), 15_000..15_000 + length);
            let play = Play::of(&packets, 30_000);
            assert_eq!(play.counts(0, 30_000).0, bad, "{length} ms");
            let gap = play.stream.longest_gaps(10_000, 20_000).unwrap().0;
            assert!((length..=length + 32).contains(&i64::from(gap)), "{gap}");
            // It is put where it was.
            assert_eq!(play.counts(14_900, 15_000 + length + 32).0, bad);
        }
    }

    #[test]
    fn a_slow_server_may_take_its_time() {
        let limited = talk(MATCH, 0..30_000, 48, 700);
        let play = Play::of(&without(limited.clone(), 15_000..15_200), 30_000);
        assert_eq!(play.counts(0, 30_000).0, 0);
        let play = Play::of(&without(limited, 15_000..15_400), 30_000);
        assert_eq!(play.counts(0, 30_000).0, 2);
    }

    #[test]
    fn a_game_that_hangs_says_nothing_about_the_server() {
        let mut packets = game(0..30_000);
        packets.retain(|p| !(15_000..16_500).contains(&(p.at / MS)));
        let play = Play::of(&packets, 30_000);
        assert_eq!(play.counts(0, 30_000).0, 0);
        let (received, sent) = play.stream.longest_gaps(14_000, 18_000).unwrap();
        assert!(received >= 1_500 && sent >= 1_500);
        // Nor does one that goes on receiving while it does not send.
        let mut packets = game(0..30_000);
        packets.retain(|p| p.incoming || !(15_000..16_500).contains(&(p.at / MS)));
        let play = Play::of(&packets, 30_000);
        assert_eq!(play.counts(0, 30_000).0, 0);
        let (received, sent) = play.stream.longest_gaps(14_000, 18_000).unwrap();
        assert!(received < 20 && sent >= 1_500);
    }

    #[test]
    fn what_was_not_reported_is_no_silence() {
        let packets = game(0..30_000);
        let mut play = Play::default();
        play.hear(&packets, 15_000);
        play.now = 17_000;
        play.stream.skip();
        play.hear(&packets, 30_000);
        assert_eq!(play.counts(0, 30_000).0, 0);
        assert_eq!(play.stream.longest_gaps(10_000, 30_000).unwrap().0, 16);
    }

    #[test]
    fn packets_may_be_reported_in_any_order() {
        let mut stream = Stream::default();
        let mut packets = game(0..20_000);
        packets.reverse();
        stream.advance(packets, 10_000 * MS);
        let gaps = stream.longest_gaps(0, 20_000);
        assert_eq!(gaps, None, "the server was only found just now");
        stream.advance([], 20_000 * MS);
        assert_eq!(stream.longest_gaps(0, 20_000), Some((16, 16)));
    }

    /// Loses packets in one direction or both, one by one or in bursts, and asks which way it was.
    fn lose(rng: &mut Rng, up: f64, down: f64, burst: i64) -> Option<Direction> {
        const PING_MS: usize = 100;
        let mut lost = |share: f64| -> Vec<bool> {
            let blocks = (0..60_000 / burst).map(|_| rng.unit() < share);
            blocks.collect()
        };
        let (up, down) = (lost(up), lost(down));
        let is_lost = |blocks: &[bool], at: i64| {
            let block = (at - 40_000) / burst;
            at >= 40_000 && blocks.get(block as usize) == Some(&true)
        };
        let mut packets = game(0..100_000);
        packets.retain(|p| !p.incoming || !is_lost(&down, p.at / MS));
        let play = Play::of(&packets, 100_000);
        let mut pings = Counts::default();
        for at in (40_000..100_000).step_by(PING_MS) {
            pings.total += 1;
            pings.bad += u32::from(is_lost(&up, at) || is_lost(&down, at));
        }
        let compared = play.stream.compare(pings, 40_000, 100_000, &[]);
        compared.unwrap().direction
    }

    #[test]
    fn the_direction_is_told_where_it_can_be() {
        let mut rng = Rng::new(5);
        let mut said = [[0; 3]; 3];
        for burst in [16, 200, 1_000] {
            for share in [0.05f64, 0.15, 0.4] {
                for _ in 0..8 {
                    let both = 1.0 - (1.0 - share).sqrt();
                    let cases = [(share, 0.0), (0.0, share), (both, both)];
                    for (case, (up, down)) in cases.into_iter().enumerate() {
                        let answer = match lose(&mut rng, up, down, burst) {
                            Some(Direction::Upload) => 0,
                            Some(Direction::Download) => 1,
                            None => 2,
                        };
                        said[case][answer] += 1;
                    }
                }
            }
        }
        let [up, down, both] = said;
        assert!(up[0] >= 64 && up[1] == 0, "{said:?}");
        assert!(down[1] >= 50 && down[0] == 0, "{said:?}");
        // Of two rare kinds of bursts sometimes only one happens.
        assert!(both[0] + both[1] <= 4, "{said:?}");
    }

    #[test]
    fn no_direction_without_a_healthy_time_to_compare_with() {
        let play = Play::of(&game(0..60_000), 60_000);
        let pings = Counts { bad: 20, total: 60 };
        let compare = |from, troubles: &[(i64, i64)]| {
            let compared = play.stream.compare(pings, from, 60_000, troubles);
            compared.map(|c| (c.lost, c.direction))
        };
        let upload = Some((20, Some(Direction::Upload)));
        assert_eq!(compare(8_000, &[]), None);
        assert_eq!(compare(50_000, &[]), upload);
        // Until shortly before something else was wrong, and nobody knows what is usual.
        assert_eq!(compare(50_000, &[(9_000, 40_000)]), None);
        // It is seen in the time before that.
        assert_eq!(compare(50_000, &[(30_000, 40_000)]), upload);
        // This fault itself does not get in the way.
        assert_eq!(compare(50_000, &[(50_000, i64::MAX)]), upload);
    }
}
