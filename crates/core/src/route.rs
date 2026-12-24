//! Finds the devices between the PC and the internet, and guesses what each one is.

use crate::model::{Role, Target};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

pub const CLOUDFLARE: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
pub const GOOGLE: Ipv4Addr = Ipv4Addr::new(8, 8, 8, 8);

const MAX_HOPS: u8 = 12;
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
}

/// Follows the path to a public server. All distances are tried at the same time, so this takes a
/// second or two, not a minute.
pub fn trace(
    echo: &(impl Fn(Ipv4Addr, Option<u8>, u32) -> Echo + Sync),
    gateway: Option<Ipv4Addr>,
) -> Route {
    let ask = |address, ttl| {
        (0..TRIES)
            .map(|_| echo(address, ttl, TIMEOUT_MS))
            .find(|answer| *answer != Echo::Nothing)
            .unwrap_or(Echo::Nothing)
    };
    let answers: Vec<(u8, Echo)> = std::thread::scope(|scope| {
        let asks: Vec<_> = (1..=MAX_HOPS)
            .map(|ttl| (ttl, scope.spawn(move || ask(CLOUDFLARE, Some(ttl)))))
            .collect();
        asks.into_iter()
            .map(|(ttl, thread)| (ttl, thread.join().unwrap_or(Echo::Nothing)))
            .collect()
    });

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
                    if let Echo::Reply { rtt_us } = ask(address, None) {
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
    }
}

/// Addresses used inside homes and provider networks, never on the open internet.
pub fn is_private(address: Ipv4Addr) -> bool {
    let [a, b, ..] = address.octets();
    address.is_private() || address.is_link_local() || (a == 100 && (64..128).contains(&b))
}

/// What the app measures until the user has confirmed the route: the first hop is the router and
/// the next one belongs to the provider. A router in between cannot be told apart from here.
pub fn suggest(route: &Route) -> Vec<Target> {
    let mut targets = Vec::new();
    let mut hops = route.hops.iter();
    if let Some(router) = hops.next() {
        targets.extend(target(router, Role::Router));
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
        name: default_name(role).to_owned(),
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
        name: default_name(Role::Router).to_owned(),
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

pub fn default_name(role: Role) -> &'static str {
    match role {
        Role::Router => "الراوتر",
        Role::Middle => "الراوتر الوسيط",
        Role::Provider => "MikroTik",
        Role::Internet => "الإنترنت",
        Role::Game => "سيرفر اللعبة",
        Role::Dns => "DNS",
    }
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

    #[test]
    fn provider_networks_count_as_private() {
        assert!(is_private(Ipv4Addr::new(100, 72, 1, 1)));
        assert!(is_private(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(!is_private(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_private(UPSTREAM));
    }
}
