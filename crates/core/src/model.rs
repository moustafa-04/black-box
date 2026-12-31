//! Data types shared by every part of the app.

use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddrV4};

pub type TargetId = i64;

/// One moment seen through two clocks.
///
/// `mono` only moves forward and drives scheduling and windows. `wall` is Unix time in
/// milliseconds (UTC) and is what gets stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Now {
    pub mono: i64,
    pub wall: i64,
}

impl Now {
    /// Wall-clock time of an earlier monotonic instant.
    pub fn wall_at(&self, mono: i64) -> i64 {
        self.wall - (self.mono - mono)
    }

    /// The monotonic time that belongs to a time of the clock.
    pub fn mono_at(&self, wall: i64) -> i64 {
        self.mono - (self.wall - wall)
    }
}

/// Where a target sits on the way from the PC to the internet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The home router (default gateway).
    Router,
    /// An optional router between the home router and the provider.
    Middle,
    /// The provider's first device (the MikroTik).
    Provider,
    /// A public server used for comparison.
    Internet,
    /// The game server, or the last hop before it that answers.
    Game,
    /// Name resolution. Stored like a target, but never pinged.
    Dns,
}

impl Role {
    /// Devices every packet passes through, in order.
    pub fn is_chain(self) -> bool {
        matches!(self, Role::Router | Role::Middle | Role::Provider)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Router => "router",
            Role::Middle => "middle",
            Role::Provider => "provider",
            Role::Internet => "internet",
            Role::Game => "game",
            Role::Dns => "dns",
        }
    }

    pub fn parse(text: &str) -> Option<Role> {
        [
            Role::Router,
            Role::Middle,
            Role::Provider,
            Role::Internet,
            Role::Game,
            Role::Dns,
        ]
        .into_iter()
        .find(|r| r.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub id: TargetId,
    pub role: Role,
    pub name: String,
    pub address: Ipv4Addr,
    /// Some devices refuse direct pings but still report packets that expire on them. For those,
    /// a packet with this TTL is sent past them instead.
    pub via_ttl: Option<u8>,
    /// False when the device never answered during setup.
    pub answers_ping: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LossCause {
    /// Nothing came back in time.
    Timeout,
    /// A device on the way said the destination cannot be reached.
    Unreachable,
    /// Windows could not send the packet at all (no route, no network).
    LocalError,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Reply { rtt_us: u32 },
    Lost(LossCause),
}

impl Outcome {
    pub fn rtt_us(self) -> Option<u32> {
        match self {
            Outcome::Reply { rtt_us } => Some(rtt_us),
            Outcome::Lost(_) => None,
        }
    }
}

/// What the platform layer is asked to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeRequest {
    pub token: u64,
    pub address: Ipv4Addr,
    pub via_ttl: Option<u8>,
    /// Where a packet is sent that is to expire on its way.
    pub toward: Ipv4Addr,
    pub payload: u16,
    pub timeout_ms: u32,
}

/// One finished measurement, ready to be stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    pub ts: i64,
    pub target: TargetId,
    pub outcome: Outcome,
    pub large: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    #[default]
    Unknown,
    Up,
    /// No cable, or Wi-Fi off.
    Down,
    /// Connected, but the PC got no gateway from the router.
    NoGateway,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Medium {
    #[default]
    Unknown,
    Ethernet,
    Wifi,
    /// A SIM card in the PC.
    Mobile,
    /// The PC dials in by itself, or a VPN that works the same way.
    Dialed,
    /// A VPN or another virtual adapter carries the traffic.
    Tunnel,
}

/// The PC's own network connection, as Windows reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LinkInfo {
    pub state: LinkState,
    pub medium: Medium,
    pub gateway: Option<Ipv4Addr>,
    pub speed_mbps: Option<u32>,
    /// `None` while Windows does not know it yet.
    #[serde(skip)]
    pub network: Option<NetworkMark>,
}

/// Tells one network from another. Addresses cannot: half of all homes have a router at
/// 192.168.1.1. It is made from what is unique about the router, but does not give that away.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetworkMark(u64);

impl NetworkMark {
    /// FNV-1a, which stays the same in every version of the app.
    pub fn of(what: &[u8]) -> NetworkMark {
        let mix = |hash: u64, byte: &u8| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
        NetworkMark(what.iter().fold(0xcbf2_9ce4_8422_2325, mix))
    }

    pub fn in_words(self) -> String {
        format!("{:016x}", self.0)
    }
}

impl std::fmt::Debug for NetworkMark {
    /// Enough to follow in the log when it changes.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.in_words()[..4])
    }
}

/// Why there are no measurements for a period. Never counted as an outage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapReason {
    AppClosed,
    Sleep,
    /// The PC froze or paused the app without announcing sleep.
    Paused,
    ClockChange,
}

impl GapReason {
    pub fn as_str(self) -> &'static str {
        match self {
            GapReason::AppClosed => "app_closed",
            GapReason::Sleep => "sleep",
            GapReason::Paused => "paused",
            GapReason::ClockChange => "clock_change",
        }
    }

    pub fn parse(text: &str) -> Option<GapReason> {
        [
            GapReason::AppClosed,
            GapReason::Sleep,
            GapReason::Paused,
            GapReason::ClockChange,
        ]
        .into_iter()
        .find(|r| r.as_str() == text)
    }
}

/// A period without measurements, in wall-clock milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub start: i64,
    pub end: i64,
    pub reason: GapReason,
}

/// One stay on a game server, in wall-clock milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Match {
    pub start: i64,
    /// When the server was last heard.
    pub end: i64,
    pub server: SocketAddrV4,
}
