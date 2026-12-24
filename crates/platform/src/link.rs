//! The network connection that carries the internet traffic.

use blackbox_core::model::{LinkInfo, LinkState, Medium};
use blackbox_core::route::CLOUDFLARE;
use std::net::Ipv4Addr;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::NO_ERROR;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetBestRoute2, GetIfEntry2, GetIfTable2, IF_TYPE_ETHERNET_CSMACD,
    IF_TYPE_IEEE80211, IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL, IF_TYPE_TUNNEL, IF_TYPE_WWANPP,
    IF_TYPE_WWANPP2, MIB_IF_ROW2, MIB_IPFORWARD_ROW2,
};
use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, MediaConnectStateConnected};
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_INET};

/// First bit of `InterfaceAndOperStatusFlags`: a real device, not a virtual one.
const HARDWARE: u8 = 1;

pub fn current() -> LinkInfo {
    let mut destination = SOCKADDR_INET::default();
    destination.Ipv4.sin_family = AF_INET;
    destination.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(CLOUDFLARE.octets());
    let mut route = MIB_IPFORWARD_ROW2::default();
    let mut source = SOCKADDR_INET::default();
    // SAFETY: all pointers are valid, and null means "any interface" and "any source".
    let status =
        unsafe { GetBestRoute2(null(), 0, null(), &destination, 0, &mut route, &mut source) };
    if status != NO_ERROR {
        return LinkInfo {
            state: if any_adapter_connected() {
                LinkState::NoGateway
            } else {
                LinkState::Down
            },
            ..LinkInfo::default()
        };
    }

    // SAFETY: the route is an IPv4 route, because the destination is.
    let gateway = unsafe { route.NextHop.Ipv4.sin_addr.S_un.S_addr };
    let gateway = Ipv4Addr::from(gateway.to_ne_bytes());
    let mut adapter = MIB_IF_ROW2 {
        InterfaceLuid: route.InterfaceLuid,
        ..MIB_IF_ROW2::default()
    };
    // SAFETY: the row names its interface.
    let known = unsafe { GetIfEntry2(&mut adapter) } == NO_ERROR;
    let medium = match adapter.Type {
        IF_TYPE_ETHERNET_CSMACD if known => Medium::Ethernet,
        IF_TYPE_IEEE80211 if known => Medium::Wifi,
        IF_TYPE_PPP | IF_TYPE_PROP_VIRTUAL | IF_TYPE_TUNNEL if known => Medium::Tunnel,
        _ => Medium::Unknown,
    };
    let speed_mbps = u32::try_from(adapter.TransmitLinkSpeed / 1_000_000).unwrap_or(0);
    LinkInfo {
        state: LinkState::Up,
        medium,
        // A dial-up or VPN connection leads straight out, without a gateway.
        gateway: (!gateway.is_unspecified()).then_some(gateway),
        speed_mbps: (known && speed_mbps > 0).then_some(speed_mbps),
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
