//! Finds the devices between the PC and the internet, and guesses what each one is.

use crate::model::{Role, Target};
use crate::text;
use crate::window::Shows;
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

pub const CLOUDFLARE: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
pub const GOOGLE: Ipv4Addr = Ipv4Addr::new(8, 8, 8, 8);

const MAX_HOPS: u8 = 12;
/// A game server may be on the other side of the world.
const MAX_HOPS_TO_SERVER: u8 = 24;
const TRIES: u32 = 3;
const TIMEOUT_MS: u32 = 1_000;

/// Answer to a single ping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Echo {
    /// The destination itself answered.
    Reply {
        rtt_us: u32,
    },
    /// The packet's TTL ran out at this device.
    Expired {
        from: Ipv4Addr,
        rtt_us: u32,
    },
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hop {
    pub ttl: u8,
    /// `None` when the device did not reveal itself.
    pub address: Option<Ipv4Addr>,
    pub rtt_us: Option<u32>,
    /// Whether it also answers when pinged directly.
    pub answers_ping: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Route {
    pub hops: Vec<Hop>,
    /// Whether the far end answered.
    pub complete: bool,
    /// The PC has no router: it dials in itself, or has a SIM card or a VPN.
    #[serde(default)]
    pub direct: bool,
}

type Ping<'a> = &'a (dyn Fn(Ipv4Addr, Option<u8>, u32) -> Echo + Sync);

fn ask(echo: Ping, address: Ipv4Addr, ttl: Option<u8>) -> Echo {
    (0..TRIES)
        .map(|_| echo(address, ttl, TIMEOUT_MS))
        .find(|answer| *answer != Echo::Nothing)
        .unwrap_or(Echo::Nothing)
}

/// Who answers at every distance on the way to `address`. All of them are tried at the same time,
/// so this takes a second or two, not a minute.
fn probe(echo: Ping, address: Ipv4Addr, hops: u8) -> Vec<(u8, Echo)> {
    std::thread::scope(|scope| {
        let asks: Vec<_> = (1..=hops)
            .map(|ttl| (ttl, scope.spawn(move || ask(echo, address, Some(ttl)))))
            .collect();
        asks.into_iter()
            .map(|(ttl, thread)| (ttl, thread.join().unwrap_or(Echo::Nothing)))
            .collect()
    })
}

/// How a game server can be measured: by itself if it answers pings, and otherwise by the last
/// device before it that does. `known` are the devices that are measured anyway.
pub fn approach(echo: Ping, server: Ipv4Addr, known: &[Ipv4Addr]) -> Option<(Target, Shows)> {
    let game = |address, via_ttl| Target {
        id: 0,
        role: Role::Game,
        name: text::role(Role::Game).to_owned(),
        address,
        via_ttl,
        answers_ping: true,
    };
    if let Echo::Reply { .. } = ask(echo, server, None) {
        return Some((game(server, None), Shows::Everything));
    }
    let (ttl, address) = probe(echo, server, MAX_HOPS_TO_SERVER)
        .into_iter()
        .filter_map(|(ttl, answer)| match answer {
            Echo::Expired { from, .. } => Some((ttl, from)),
            _ => None,
        })
        .next_back()?;
    // Whatever is still at home or at the provider's door says nothing new.
    if known.contains(&address) || is_private(address) {
        return None;
    }
    let direct = matches!(ask(echo, address, None), Echo::Reply { .. });
    Some((game(address, (!direct).then_some(ttl)), Shows::Delay))
}

/// Follows the path to a public server.
pub fn trace(echo: Ping, gateway: Option<Ipv4Addr>) -> Route {
    let answers = probe(echo, CLOUDFLARE, MAX_HOPS);
    let end = answers
        .iter()
        .find(|(_, a)| matches!(a, Echo::Reply { .. }))
        .map(|(ttl, _)| *ttl);
    let mut hops: Vec<Hop> = answers
        .iter()
        .filter(|(ttl, _)| end.is_none_or(|end| *ttl < end))
        .map(|(ttl, answer)| {
            let (address, rtt_us) = match *answer {
                Echo::Expired { from, rtt_us } => (Some(from), Some(rtt_us)),
                _ => (None, None),
            };
            Hop {
                ttl: *ttl,
                address,
                rtt_us,
                answers_ping: false,
            }
        })
        .collect();
    // The first hop is the gateway even when it keeps quiet.
    if let (Some(first), Some(gateway)) = (hops.first_mut(), gateway) {
        first.address.get_or_insert(gateway);
    }
    // Some routers let a packet pass whose TTL has run out, and then show up twice.
    let mut seen = Vec::new();
    hops.retain(|hop| {
        let new = !seen.contains(&hop.address);
        seen.extend(hop.address.map(Some));
        new
    });
    // Without an answer from the far end, the tail is just silence.
    while hops.len() > 1 && hops.last().is_some_and(|h| h.address.is_none()) {
        hops.pop();
    }

    std::thread::scope(|scope| {
        for hop in &mut hops {
            if let Some(address) = hop.address {
                scope.spawn(move || {
                    if let Echo::Reply { rtt_us } = ask(echo, address, None) {
                        hop.answers_ping = true;
                        hop.rtt_us = Some(rtt_us);
                    }
                });
            }
        }
    });
    Route {
        hops,
        complete: end.is_some(),
        direct: gateway.is_none(),
    }
}

/// Addresses used inside homes and provider networks, never on the open internet.
pub fn is_private(address: Ipv4Addr) -> bool {
    let [a, b, ..] = address.octets();
    address.is_private() || address.is_link_local() || (a == 100 && (64..128).contains(&b))
}

/// Hardly any provider uses these addresses for its own devices, but nearly every router for homes
/// does.
fn is_home(address: Ipv4Addr) -> bool {
    matches!(address.octets(), [192, 168, ..])
}

/// A second router at home is not far away.
const NEARBY_US: u32 = 10_000;

/// What the app measures until the user has confirmed the route: the first hop is the router and
/// the next one belongs to the provider. If that looks like a second router at home, such as the
/// one of the provider behind the user's own, the provider comes after it.
pub fn suggest(route: &Route) -> Vec<Target> {
    let mut targets = Vec::new();
    let mut hops = route.hops.iter().peekable();
    if !route.direct {
        if let Some(router) = hops.next() {
            targets.extend(target(router, Role::Router));
        }
        let second = |hop: &&Hop| {
            hop.address.is_some_and(is_home) && hop.rtt_us.is_none_or(|rtt| rtt < NEARBY_US)
        };
        if let Some(middle) = hops.next_if(|hop| second(hop)) {
            targets.extend(target(middle, Role::Middle));
        }
    }
    if let Some(provider) = hops.find(|h| h.address.is_some()) {
        targets.extend(target(provider, Role::Provider));
    }
    targets.extend(comparison_servers());
    targets
}

pub fn target(hop: &Hop, role: Role) -> Option<Target> {
    Some(Target {
        id: 0,
        role,
        name: text::role(role).to_owned(),
        address: hop.address?,
        // It showed itself on the way, so it can still be measured from there.
        via_ttl: (!hop.answers_ping && hop.rtt_us.is_some()).then_some(hop.ttl),
        answers_ping: hop.answers_ping || hop.rtt_us.is_some(),
    })
}

/// The gateway alone, for the seconds before the route is known.
pub fn router_only(gateway: Option<Ipv4Addr>) -> Vec<Target> {
    let router = gateway.map(|address| Target {
        id: 0,
        role: Role::Router,
        name: text::role(Role::Router).to_owned(),
        address,
        via_ttl: None,
        answers_ping: true,
    });
    router.into_iter().chain(comparison_servers()).collect()
}

pub fn comparison_servers() -> [Target; 2] {
    [(CLOUDFLARE, "Cloudflare"), (GOOGLE, "Google")].map(|(address, name)| Target {
        id: 0,
        role: Role::Internet,
        name: name.to_owned(),
        address,
        via_ttl: None,
        answers_ping: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 0, 1);
    const MIKROTIK: Ipv4Addr = Ipv4Addr::new(10, 5, 0, 1);
    const UPSTREAM: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 1);

    /// A path of devices that show themselves; `quiet` ones do not answer direct pings, and
    /// `hidden` ones do not show themselves either.
    fn path(
        devices: &'static [Ipv4Addr],
        quiet: &'static [Ipv4Addr],
        hidden: &'static [Ipv4Addr],
    ) -> impl Fn(Ipv4Addr, Option<u8>, u32) -> Echo + Sync {
        move |address, ttl, _| match ttl {
            Some(ttl) => match devices.get(ttl as usize - 1) {
                Some(d) if hidden.contains(d) => Echo::Nothing,
                Some(d) => Echo::Expired {
                    from: *d,
                    rtt_us: 900,
                },
                None => Echo::Reply { rtt_us: 40_000 },
            },
            None if quiet.contains(&address) || hidden.contains(&address) => Echo::Nothing,
            None => Echo::Reply { rtt_us: 700 },
        }
    }

    #[test]
    fn the_usual_path_is_recognized() {
        let route = trace(&path(&[ROUTER, MIKROTIK, UPSTREAM], &[], &[]), Some(ROUTER));
        assert!(route.complete);
        assert_eq!(route.hops.len(), 3);
        let targets = suggest(&route);
        let roles: Vec<Role> = targets.iter().map(|t| t.role).collect();
        assert_eq!(
            roles,
            [Role::Router, Role::Provider, Role::Internet, Role::Internet]
        );
        assert_eq!(targets[0].address, ROUTER);
        assert_eq!(targets[1].address, MIKROTIK);
        assert!(targets.iter().all(|t| t.via_ttl.is_none()));
    }

    #[test]
    fn a_device_that_refuses_direct_pings_is_measured_in_passing() {
        let route = trace(
            &path(&[ROUTER, MIKROTIK, UPSTREAM], &[MIKROTIK], &[]),
            Some(ROUTER),
        );
        let provider = &suggest(&route)[1];
        assert_eq!(provider.address, MIKROTIK);
        assert_eq!(provider.via_ttl, Some(2));
        assert!(provider.answers_ping);
    }

    #[test]
    fn a_hidden_router_is_still_the_gateway() {
        let route = trace(&path(&[ROUTER, MIKROTIK], &[], &[ROUTER]), Some(ROUTER));
        let router = &suggest(&route)[0];
        assert_eq!(router.address, ROUTER);
        assert!(!router.answers_ping);
    }

    #[test]
    fn a_hidden_second_hop_is_skipped() {
        let route = trace(
            &path(&[ROUTER, MIKROTIK, UPSTREAM], &[], &[MIKROTIK]),
            Some(ROUTER),
        );
        assert_eq!(route.hops[1].address, None);
        assert_eq!(suggest(&route)[1].address, UPSTREAM);
    }

    #[test]
    fn a_second_router_at_home_is_not_the_provider() {
        const SECOND: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);
        let roles = |devices: &'static [Ipv4Addr], gateway| {
            let route = trace(&path(devices, &[], &[]), gateway);
            let targets = suggest(&route).into_iter().filter(|t| t.role.is_chain());
            targets.map(|t| (t.role, t.address)).collect::<Vec<_>>()
        };
        assert_eq!(
            roles(&[ROUTER, SECOND, UPSTREAM], Some(ROUTER)),
            [
                (Role::Router, ROUTER),
                (Role::Middle, SECOND),
                (Role::Provider, UPSTREAM)
            ]
        );
        // The provider may well hide.
        assert_eq!(
            roles(&[ROUTER, SECOND], Some(ROUTER)),
            [(Role::Router, ROUTER), (Role::Middle, SECOND)]
        );
        assert_eq!(roles(&[ROUTER], Some(ROUTER)), [(Role::Router, ROUTER)]);
        // A PC that dials in itself, or has a SIM card.
        assert_eq!(
            roles(&[MIKROTIK, UPSTREAM], None),
            [(Role::Provider, MIKROTIK)]
        );
    }

    #[test]
    fn a_device_that_shows_up_twice_is_listed_once() {
        let route = trace(
            &path(&[ROUTER, ROUTER, MIKROTIK, UPSTREAM, UPSTREAM], &[], &[]),
            Some(ROUTER),
        );
        let hops: Vec<_> = route.hops.iter().map(|h| (h.ttl, h.address)).collect();
        assert_eq!(
            hops,
            [(1, Some(ROUTER)), (3, Some(MIKROTIK)), (4, Some(UPSTREAM))]
        );
        assert_eq!(suggest(&route)[1].address, MIKROTIK);
    }

    #[test]
    fn without_internet_the_router_is_still_found() {
        let dead = |address: Ipv4Addr, ttl: Option<u8>, _| match (address, ttl) {
            (ROUTER, None) => Echo::Reply { rtt_us: 500 },
            (_, Some(1)) => Echo::Expired {
                from: ROUTER,
                rtt_us: 500,
            },
            _ => Echo::Nothing,
        };
        let route = trace(&dead, Some(ROUTER));
        assert!(!route.complete);
        assert_eq!(route.hops.len(), 1);
        assert!(route.hops[0].answers_ping);
        assert_eq!(suggest(&route).len(), 3);
    }

    const SERVER: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 44);
    const NEAR_SERVER: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 1);
    const KNOWN: [Ipv4Addr; 2] = [ROUTER, MIKROTIK];

    /// The same path to a game server that never answers.
    fn to_silent_server(
        devices: &'static [Ipv4Addr],
        quiet: &'static [Ipv4Addr],
        hidden: &'static [Ipv4Addr],
    ) -> impl Fn(Ipv4Addr, Option<u8>, u32) -> Echo + Sync {
        let path = path(devices, quiet, hidden);
        move |address, ttl, ms| match path(address, ttl, ms) {
            Echo::Reply { .. } if address == SERVER => Echo::Nothing,
            answer => answer,
        }
    }

    #[test]
    fn a_game_server_that_answers_is_measured_itself() {
        let echo = path(&[ROUTER, MIKROTIK, UPSTREAM], &[], &[]);
        let (target, shows) = approach(&echo, SERVER, &KNOWN).unwrap();
        assert_eq!((target.role, target.address), (Role::Game, SERVER));
        assert_eq!((target.via_ttl, shows), (None, Shows::Everything));
    }

    #[test]
    fn the_last_device_that_answers_stands_in_for_a_silent_server() {
        let devices = &[ROUTER, MIKROTIK, UPSTREAM, NEAR_SERVER, SERVER];
        let echo = to_silent_server(devices, &[], &[SERVER]);
        let (target, shows) = approach(&echo, SERVER, &KNOWN).unwrap();
        assert_eq!((target.role, target.address), (Role::Game, NEAR_SERVER));
        assert_eq!((target.via_ttl, shows), (None, Shows::Delay));

        // If it refuses direct pings, it still shows itself in passing.
        let echo = to_silent_server(devices, &[NEAR_SERVER], &[SERVER]);
        let (target, _) = approach(&echo, SERVER, &KNOWN).unwrap();
        assert_eq!((target.address, target.via_ttl), (NEAR_SERVER, Some(4)));
    }

    #[test]
    fn a_device_at_home_does_not_stand_in_for_the_server() {
        let echo = to_silent_server(&[ROUTER, MIKROTIK, UPSTREAM], &[], &[UPSTREAM]);
        assert_eq!(approach(&echo, SERVER, &KNOWN), None);
        // Neither does one inside the provider's network.
        assert_eq!(approach(&echo, SERVER, &[ROUTER]), None);
    }

    #[test]
    fn provider_networks_count_as_private() {
        assert!(is_private(Ipv4Addr::new(100, 72, 1, 1)));
        assert!(is_private(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(!is_private(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_private(UPSTREAM));
    }
}
