//! The network connection that carries the internet traffic.

use lagsight_core::model::{LinkInfo, LinkState, Medium, NetworkMark};
use lagsight_core::route::CLOUDFLARE;
use std::net::Ipv4Addr;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::NO_ERROR;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetBestRoute2, GetIfEntry2, GetIfTable2, GetIpNetEntry2, IF_TYPE_ETHERNET_CSMACD,
    IF_TYPE_IEEE80211, IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL, IF_TYPE_TUNNEL, IF_TYPE_WWANPP,
    IF_TYPE_WWANPP2, MIB_IF_ROW2, MIB_IPFORWARD_ROW2, MIB_IPNET_ROW2,
};
use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, MediaConnectStateConnected};
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_INET};

/// First bit of `InterfaceAndOperStatusFlags`: a real device, not a virtual one.
const HARDWARE: u8 = 1;

/// The way out to the internet, if there is one.
fn best_route() -> Option<MIB_IPFORWARD_ROW2> {
    let mut destination = SOCKADDR_INET::default();
    destination.Ipv4.sin_family = AF_INET;
    destination.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(CLOUDFLARE.octets());
    let mut route = MIB_IPFORWARD_ROW2::default();
    let mut source = SOCKADDR_INET::default();
    // SAFETY: all pointers are valid, and null means "any interface" and "any source".
    let status =
        unsafe { GetBestRoute2(null(), 0, null(), &destination, 0, &mut route, &mut source) };
    (status == NO_ERROR).then_some(route)
}

/// The network adapter that this route uses.
fn adapter_of(route: &MIB_IPFORWARD_ROW2) -> Option<MIB_IF_ROW2> {
    let mut adapter = MIB_IF_ROW2 {
        InterfaceLuid: route.InterfaceLuid,
        ..MIB_IF_ROW2::default()
    };
    // SAFETY: the row names its interface.
    (unsafe { GetIfEntry2(&mut adapter) } == NO_ERROR).then_some(adapter)
}

/// The hardware address of the gateway, which no other router has. Windows remembers it from the last
/// packet, so nothing is sent for this.
fn router_of(route: &MIB_IPFORWARD_ROW2) -> Option<Vec<u8>> {
    let mut neighbour = MIB_IPNET_ROW2 {
        Address: route.NextHop,
        InterfaceLuid: route.InterfaceLuid,
        ..MIB_IPNET_ROW2::default()
    };
    // SAFETY: the row names its interface and its address.
    if unsafe { GetIpNetEntry2(&mut neighbour) } != NO_ERROR {
        return None;
    }
    let length = neighbour.PhysicalAddressLength as usize;
    let address = neighbour.PhysicalAddress.get(..length)?;
    // While the router does not answer, there are only zeros, or nothing.
    address.iter().any(|b| *b != 0).then(|| address.to_vec())
}

/// Behind a VPN or a dialed connection there is no router to be seen, but each has a name.
fn tunnel(adapter: &MIB_IF_ROW2) -> NetworkMark {
    let name = [&adapter.Alias[..], &adapter.Description[..]].concat();
    let bytes: Vec<u8> = name.iter().flat_map(|c| c.to_le_bytes()).collect();
    NetworkMark::of(&bytes)
}

/// What has gone through the adapter that leads to the internet since Windows started it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Traffic {
    /// Tells one adapter from another.
    pub adapter: u64,
    pub received: u64,
    pub sent: u64,
}

pub fn traffic() -> Option<Traffic> {
    let adapter = adapter_of(&best_route()?)?;
    Some(Traffic {
        // SAFETY: the parts of this union are only two ways to read the same number.
        adapter: unsafe { adapter.InterfaceLuid.Value },
        received: adapter.InOctets,
        sent: adapter.OutOctets,
    })
}

pub fn current() -> LinkInfo {
    let Some(route) = best_route() else {
        return LinkInfo {
            state: if any_adapter_connected() {
                LinkState::NoGateway
            } else {
                LinkState::Down
            },
            ..LinkInfo::default()
        };
    };

    // SAFETY: the route is an IPv4 route, because the destination is.
    let gateway = unsafe { route.NextHop.Ipv4.sin_addr.S_un.S_addr };
    let gateway = Ipv4Addr::from(gateway.to_ne_bytes());
    let adapter = adapter_of(&route);
    let medium = match adapter.as_ref().map(|a| a.Type) {
        Some(IF_TYPE_ETHERNET_CSMACD) => Medium::Ethernet,
        Some(IF_TYPE_IEEE80211) => Medium::Wifi,
        Some(IF_TYPE_WWANPP | IF_TYPE_WWANPP2) => Medium::Mobile,
        Some(IF_TYPE_PPP) => Medium::Dialed,
        Some(IF_TYPE_PROP_VIRTUAL | IF_TYPE_TUNNEL) => Medium::Tunnel,
        _ => Medium::Unknown,
    };
    let has_gateway = !gateway.is_unspecified();
    let network = match has_gateway {
        true => router_of(&route).map(|address| NetworkMark::of(&address)),
        false => adapter.as_ref().map(tunnel),
    };
    let speed_mbps = adapter.and_then(|a| u32::try_from(a.TransmitLinkSpeed / 1_000_000).ok());
    LinkInfo {
        state: LinkState::Up,
        medium,
        // A dial-up or VPN connection leads straight out, without a gateway.
        gateway: has_gateway.then_some(gateway),
        speed_mbps: speed_mbps.filter(|speed| *speed > 0),
        network,
    }
}

fn any_adapter_connected() -> bool {
    let mut table = null_mut();
    // SAFETY: on success the table is valid until it is freed, and has `NumEntries` rows.
    unsafe {
        if GetIfTable2(&mut table) != NO_ERROR {
            return false;
        }
        let first = (&raw const (*table).Table).cast::<MIB_IF_ROW2>();
        let rows = std::slice::from_raw_parts(first, (*table).NumEntries as usize);
        let connected = rows.iter().any(|row| {
            row.InterfaceAndOperStatusFlags._bitfield & HARDWARE != 0
                && row.MediaConnectState == MediaConnectStateConnected
                && row.OperStatus == IfOperStatusUp
                && matches!(
                    row.Type,
                    IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211 | IF_TYPE_WWANPP | IF_TYPE_WWANPP2
                )
        });
        FreeMibTable(table.cast());
        connected
    }
}
