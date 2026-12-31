//! What the core needs from Windows. Every call here works for an ordinary user: no raw sockets,
//! no packet capture, no administrator rights.
#![cfg(windows)]

pub mod autostart;
mod counters;
pub mod desktop;
mod dns;
pub mod https;
mod icmp;
mod link;
mod power;
mod traffic;

/// Whether the optional service is there, and how to install and remove it.
pub use lagsight_traffic::client as service;

use lagsight_core::model::{LinkInfo, ProbeRequest};
use lagsight_core::pc::Counters;
use lagsight_core::route::Echo;
use lagsight_core::runner::{Events, Platform};
use std::net::Ipv4Addr;

#[derive(Debug)]
pub struct Windows {
    events: Events,
    prober: icmp::Prober,
    reader: counters::Reader,
    listener: traffic::Listener,
}

impl Windows {
    pub fn new(events: Events) -> Self {
        power::watch(events.clone());
        Windows {
            prober: icmp::Prober::new(events.clone()),
            reader: counters::Reader::default(),
            listener: traffic::Listener::default(),
            events,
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

    fn listen(&self, on: bool) {
        self.listener.listen(&self.events, on);
    }
}
