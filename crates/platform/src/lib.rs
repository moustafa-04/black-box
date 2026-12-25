//! What the core needs from Windows. Every call here works for an ordinary user: no raw sockets,
//! no packet capture, no administrator rights.
#![cfg(windows)]

pub mod autostart;
mod counters;
pub mod desktop;
mod dns;
mod icmp;
mod link;
mod power;

use blackbox_core::model::{LinkInfo, ProbeRequest};
use blackbox_core::pc::Counters;
use blackbox_core::route::Echo;
use blackbox_core::runner::{Events, Platform};
use std::net::Ipv4Addr;

#[derive(Debug)]
pub struct Windows {
    prober: icmp::Prober,
    reader: counters::Reader,
}

impl Windows {
    pub fn new(events: Events) -> Self {
        power::watch(events.clone());
        Windows {
            prober: icmp::Prober::new(events),
            reader: counters::Reader::default(),
        }
    }
}

impl Platform for Windows {
    fn send(&self, request: ProbeRequest) {
        self.prober.send(request);
    }

    fn resolve(&self) -> Option<u32> {
        dns::resolve()
    }

    fn link(&self) -> LinkInfo {
        link::current()
    }

    fn echo(&self, address: Ipv4Addr, ttl: Option<u8>, timeout_ms: u32) -> Echo {
        icmp::echo(address, ttl, timeout_ms)
    }

    fn counters(&self) -> Option<Counters> {
        self.reader.read()
    }
}
