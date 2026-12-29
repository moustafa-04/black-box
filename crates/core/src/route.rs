//! Finds the devices between the PC and the internet, and guesses what each one is.

use crate::model::{Role, Target};
use crate::text;
use crate::window::Shows;
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::thread::Builder;
use std::time::Duration;

pub const CLOUDFLARE: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
pub const GOOGLE: Ipv4Addr = Ipv4Addr::new(8, 8, 8, 8);

const MAX_HOPS: u8 = 12;
/// A game server may be on the other side of the world.
const MAX_HOPS_TO_SERVER: u8 = 24;
const TRIES: u32 = 3;
const TIMEOUT_MS: u32 = 1_000;
/// How long a try is alone before the next one joins it. Even over a satellite most answers are
/// back before the third, and a router that answers twice a second at most is not asked in vain.
const GAP: Duration = Duration::from_millis(350);
/// Before looking again at a route without an end. The last try then comes three seconds after the
/// first one, which gives a line that dropped for a moment the time to come back.
const PAUSE: Duration = Duration::from_millis(600);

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

/// Sends one ping and waits for its answer. It may still wait when nobody needs the answer any more.
pub type Ping = Arc<dyn Fn(Ipv4Addr, Option<u8>, u32) -> Echo + Send + Sync>;

/// The first answer to a few tries. They overlap, but each of them gets its full time, so a busy
/// PC or a slow line does not make a device look silent.
fn ask(echo: &Ping, address: Ipv4Addr, ttl: Option<u8>) -> Echo {
    let answered = |answer: &Echo| *answer != Echo::Nothing;
    let (sender, answers) = channel();
    for _ in 0..TRIES {
        let (echo, sender) = (echo.clone(), sender.clone());
        // Without a thread there is one try less.
        let _ = Builder::new().name("ping".into()).spawn(move || {
            let _ = sender.send(echo(address, ttl, TIMEOUT_MS));
        });
        if let Some(answer) = answers.recv_timeout(GAP).ok().filter(answered) {
            return answer;
        }
    }
    drop(sender);
    answers.into_iter().find(answered).unwrap_or(Echo::Nothing)
}

/// Looks at every distance at the same time.
fn at_every_distance<T: Send>(hops: u8, look: impl Fn(u8) -> T + Sync) -> Vec<(u8, T)> {
    let look = &look;
    std::thread::scope(|scope| {
        let looks: Vec<_> = (1..=hops)
            .map(|ttl| (ttl, scope.spawn(move || look(ttl))))
            .collect();
        looks
            .into_iter()
            .filter_map(|(ttl, thread)| Some((ttl, thread.join().ok()?)))
            .collect()
    })
}

/// How a game server can be measured: by itself if it answers pings, and otherwise by the last
/// device before it that does. `known` are the devices that are measured anyway.
pub fn approach(echo: &Ping, server: Ipv4Addr, known: &[Ipv4Addr]) -> Option<(Target, Shows)> {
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
    let look = |ttl| ask(echo, server, Some(ttl));
    let (ttl, address) = at_every_distance(MAX_HOPS_TO_SERVER, look)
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

/// Follows the path to a public server. This takes a second or two, or four if that never answers.
pub fn trace(echo: &Ping, gateway: Option<Ipv4Addr>) -> Route {
    let first = follow(echo, gateway);
    if first.complete {
        return first;
    }
    std::thread::sleep(PAUSE);
    let second = follow(echo, gateway);
    let seen = |route: &Route| route.hops.iter().filter(|h| h.address.is_some()).count();
    if second.complete || seen(&second) >= seen(&first) {
        second
    } else {
        first
    }
}

fn follow(echo: &Ping, gateway: Option<Ipv4Addr>) -> Route {
    // Whoever shows up is pinged directly right away, and the gateway is known beforehand.
    let (looks, router) = std::thread::scope(|scope| {
        let router = gateway.map(|gateway| scope.spawn(move || ask(echo, gateway, None)));
        let looks = at_every_distance(MAX_HOPS, |ttl| {
            let answer = ask(echo, CLOUDFLARE, Some(ttl));
            let direct = match answer {
                Echo::Expired { from, .. } if Some(from) != gateway => ask(echo, from, None),
                _ => Echo::Nothing,
            };
            (answer, direct)
        });
        (looks, router.and_then(|thread| thread.join().ok()))
    });
    let end = looks
        .iter()
        .find(|(_, (answer, _))| matches!(answer, Echo::Reply { .. }))
        .map(|(ttl, _)| *ttl);
    let mut hops: Vec<Hop> = looks
        .iter()
        .filter(|(ttl, _)| end.is_none_or(|end| *ttl < end))
        .map(|(ttl, (answer, _))| {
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
    for hop in &mut hops {
        let direct = match looks.iter().find(|(ttl, _)| *ttl == hop.ttl) {
            Some((_, (_, direct))) if hop.address != gateway => Some(*direct),
            _ => router,
        };
        if let (Some(_), Some(Echo::Reply { rtt_us })) = (hop.address, direct) {
            hop.answers_ping = true;
            hop.rtt_us = Some(rtt_us);
        }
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
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    const ROUTER: Ipv4Addr = Ipv4Addr::new(192, 168, 0, 1);
    const MIKROTIK: Ipv4Addr = Ipv4Addr::new(10, 5, 0, 1);
    const UPSTREAM: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 1);

    /// A path of devices that show themselves; `quiet` ones do not answer direct pings, and
    /// `hidden` ones do not show themselves either.
    fn path(
        devices: &'static [Ipv4Addr],
        quiet: &'static [Ipv4Addr],
        hidden: &'static [Ipv4Addr],
    ) -> Ping {
        Arc::new(move |address, ttl, _| match ttl {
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
        })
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
        let dead: Ping = Arc::new(|address, ttl, _| match (address, ttl) {
            (ROUTER, None) => Echo::Reply { rtt_us: 500 },
            (_, Some(1)) => Echo::Expired {
                from: ROUTER,
                rtt_us: 500,
            },
            _ => Echo::Nothing,
        });
        let route = trace(&dead, Some(ROUTER));
        assert!(!route.complete);
        assert_eq!(route.hops.len(), 1);
        assert!(route.hops[0].answers_ping);
        assert_eq!(suggest(&route).len(), 3);
    }

    /// The usual path with waits as on a real line: an answer takes this long, silence takes all the
    /// time there is, and whatever is sent before `up_ms` gets lost. Counts the pings.
    fn slowly(path: Ping, takes_ms: u64, up_ms: u64) -> (Ping, Arc<AtomicU32>) {
        let sent = Arc::new(AtomicU32::new(0));
        let (count, begun) = (sent.clone(), Instant::now());
        let echo: Ping = Arc::new(move |address, ttl, timeout_ms| {
            count.fetch_add(1, Ordering::Relaxed);
            let lost = begun.elapsed() < Duration::from_millis(up_ms);
            let answer = if lost {
                Echo::Nothing
            } else {
                path(address, ttl, timeout_ms)
            };
            let takes = match answer {
                Echo::Nothing => timeout_ms.into(),
                _ => takes_ms,
            };
            std::thread::sleep(Duration::from_millis(takes));
            answer
        });
        (echo, sent)
    }

    #[test]
    fn devices_that_keep_quiet_do_not_hold_up_the_search_for_long() {
        let path = path(&[ROUTER, MIKROTIK, UPSTREAM], &[MIKROTIK], &[UPSTREAM]);
        let (echo, sent) = slowly(path.clone(), 20, 0);
        let begun = Instant::now();
        let route = trace(&echo, Some(ROUTER));
        // One try after the other took six seconds.
        let took = begun.elapsed();
        assert!(took < Duration::from_secs(4), "{took:?}");
        assert_eq!(route, trace(&path, Some(ROUTER)));
        // Everybody once, and two more tries for each of the quiet ones.
        let sent = sent.load(Ordering::Relaxed);
        assert!((18..=72).contains(&sent), "{sent}");
    }

    #[test]
    fn an_answer_that_takes_almost_too_long_still_counts() {
        let path = path(&[ROUTER, MIKROTIK, UPSTREAM], &[], &[]);
        let (echo, _) = slowly(path.clone(), 950, 0);
        assert_eq!(trace(&echo, Some(ROUTER)), trace(&path, Some(ROUTER)));
    }

    #[test]
    fn a_line_that_drops_for_a_moment_is_asked_again() {
        let path = path(&[ROUTER, MIKROTIK, UPSTREAM], &[], &[]);
        for up_ms in [100, 1_200, 2_600] {
            let (echo, _) = slowly(path.clone(), 20, up_ms);
            assert_eq!(trace(&echo, Some(ROUTER)), trace(&path, Some(ROUTER)));
        }
    }

    const SERVER: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 44);
    const NEAR_SERVER: Ipv4Addr = Ipv4Addr::new(198, 51, 100, 1);
    const KNOWN: [Ipv4Addr; 2] = [ROUTER, MIKROTIK];

    /// The same path to a game server that never answers.
    fn to_silent_server(
        devices: &'static [Ipv4Addr],
        quiet: &'static [Ipv4Addr],
        hidden: &'static [Ipv4Addr],
    ) -> Ping {
        let path = path(devices, quiet, hidden);
        Arc::new(move |address, ttl, ms| match path(address, ttl, ms) {
            Echo::Reply { .. } if address == SERVER => Echo::Nothing,
            answer => answer,
        })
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
