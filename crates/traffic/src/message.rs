//! What the service says to the app, and how that is written down.
//!
//! It is a one-way street. The app cannot tell the service anything, so there is nothing in the
//! service that another program could abuse.
#![forbid(unsafe_code)]

use std::net::{Ipv4Addr, SocketAddrV4};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    /// Always the first one.
    Hello {
        version: u8,
    },
    /// Windows does not let the service listen, for this reason.
    Refused {
        error: u32,
    },
    Packet(Packet),
    Usage(Usage),
    /// Everything up to this time has been reported, apart from what Windows itself dropped since
    /// the beginning because there was too much of it.
    Until {
        ticks: u64,
        dropped: u32,
    },
}

/// One datagram that the game sent or received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet {
    /// The performance counter of Windows, which is the same one for every program.
    pub ticks: u64,
    pub incoming: bool,
    pub size: u16,
    pub remote: SocketAddrV4,
}

/// How many bytes a program has received and sent since it was last mentioned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub program: u32,
    pub received: u64,
    pub sent: u64,
}

/// What came in cannot be from this service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nonsense;

const HELLO: u8 = b'H';
const REFUSED: u8 = b'R';
const RECEIVED: u8 = b'I';
const SENT: u8 = b'O';
const USAGE: u8 = b'B';
const UNTIL: u8 = b'T';

impl Message {
    /// The first byte tells what it is, and with that how long it is.
    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Message::Hello { version } => out.extend([HELLO, *version]),
            Message::Refused { error } => {
                out.push(REFUSED);
                out.extend(error.to_le_bytes());
            }
            Message::Packet(packet) => {
                out.push(if packet.incoming { RECEIVED } else { SENT });
                out.extend(packet.ticks.to_le_bytes());
                out.extend(packet.size.to_le_bytes());
                out.extend(packet.remote.ip().octets());
                out.extend(packet.remote.port().to_le_bytes());
            }
            Message::Usage(usage) => {
                out.push(USAGE);
                out.extend(usage.program.to_le_bytes());
                out.extend(usage.received.to_le_bytes());
                out.extend(usage.sent.to_le_bytes());
            }
            Message::Until { ticks, dropped } => {
                out.push(UNTIL);
                out.extend(ticks.to_le_bytes());
                out.extend(dropped.to_le_bytes());
            }
        }
    }

    /// Takes the first message out of `bytes`, or nothing if the rest of it is still on its way.
    pub fn take(bytes: &mut &[u8]) -> Result<Option<Message>, Nonsense> {
        let Some((kind, rest)) = bytes.split_first() else {
            return Ok(None);
        };
        let mut rest = Fields(rest);
        let message = match *kind {
            HELLO => rest.take().map(|[version]| Message::Hello { version }),
            REFUSED => rest.take().map(|error| Message::Refused {
                error: u32::from_le_bytes(error),
            }),
            RECEIVED | SENT => rest.packet(*kind == RECEIVED).map(Message::Packet),
            USAGE => rest.usage().map(Message::Usage),
            UNTIL => rest.until(),
            _ => return Err(Nonsense),
        };
        if message.is_some() {
            *bytes = rest.0;
        }
        Ok(message)
    }
}

struct Fields<'a>(&'a [u8]);

impl Fields<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (field, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*field)
    }

    fn packet(&mut self, incoming: bool) -> Option<Packet> {
        Some(Packet {
            ticks: u64::from_le_bytes(self.take()?),
            incoming,
            size: u16::from_le_bytes(self.take()?),
            remote: SocketAddrV4::new(
                Ipv4Addr::from(self.take::<4>()?),
                u16::from_le_bytes(self.take()?),
            ),
        })
    }

    fn usage(&mut self) -> Option<Usage> {
        Some(Usage {
            program: u32::from_le_bytes(self.take()?),
            received: u64::from_le_bytes(self.take()?),
            sent: u64::from_le_bytes(self.take()?),
        })
    }

    fn until(&mut self) -> Option<Message> {
        Some(Message::Until {
            ticks: u64::from_le_bytes(self.take()?),
            dropped: u32::from_le_bytes(self.take()?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_kinds() -> Vec<Message> {
        let remote = SocketAddrV4::new(Ipv4Addr::new(37, 244, 28, 9), 26_503);
        let packet = Packet {
            ticks: u64::MAX - 5,
            incoming: true,
            size: 612,
            remote,
        };
        vec![
            Message::Hello { version: 7 },
            Message::Refused { error: 5 },
            Message::Packet(packet),
            Message::Packet(Packet {
                incoming: false,
                ..packet
            }),
            Message::Usage(Usage {
                program: 4_321,
                received: 1 << 40,
                sent: 3,
            }),
            Message::Until {
                ticks: 12_345_678_901,
                dropped: 2,
            },
        ]
    }

    #[test]
    fn whatever_is_written_can_be_read_again() {
        let mut bytes = Vec::new();
        for message in all_kinds() {
            message.write(&mut bytes);
        }
        let mut rest = &bytes[..];
        for message in all_kinds() {
            assert_eq!(Message::take(&mut rest), Ok(Some(message)));
        }
        assert_eq!(Message::take(&mut rest), Ok(None));
    }

    #[test]
    fn a_message_that_is_cut_short_waits_for_the_rest() {
        for message in all_kinds() {
            let mut bytes = Vec::new();
            message.write(&mut bytes);
            for length in 0..bytes.len() {
                let mut part = &bytes[..length];
                assert_eq!(Message::take(&mut part), Ok(None), "{message:?} {length}");
                assert_eq!(part.len(), length, "it took something away");
            }
        }
    }

    #[test]
    fn something_else_is_not_mistaken_for_a_message() {
        assert_eq!(Message::take(&mut &b"GET / HTTP/1.1"[..]), Err(Nonsense));
    }
}
