//! The notes that Windows takes about network traffic, as its own provider for that writes them.
#![forbid(unsafe_code)]

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4};

/// The notes about data that was sent or received, over TCP and UDP, with short and long addresses.
/// All others, such as those about connections, are not even asked for.
pub const KINDS: [u16; 8] = [10, 11, 26, 27, 42, 43, 58, 59];

/// What Windows noted about one packet, or about several at once if they belong together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Note {
    pub program: u32,
    pub incoming: bool,
    pub size: u32,
    /// It never left this PC.
    pub inside: bool,
    /// Only for UDP with short addresses, which is what the game uses.
    pub ends: Option<Ends>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ends {
    pub destination: SocketAddrV4,
    pub source: SocketAddrV4,
}

/// Reads the note of this kind, if it is one of those that matter and complete.
pub fn read(kind: u16, data: &[u8]) -> Option<Note> {
    let (incoming, long, udp) = match kind {
        10 => (false, false, false),
        11 => (true, false, false),
        26 => (false, true, false),
        27 => (true, true, false),
        42 => (false, false, true),
        43 => (true, false, true),
        58 => (false, true, true),
        59 => (true, true, true),
        _ => return None,
    };
    let (program, data) = data.split_first_chunk()?;
    let (size, data) = data.split_first_chunk()?;
    let (inside, ends) = if long {
        let (to, data) = data.split_first_chunk::<16>()?;
        let (from, _) = data.split_first_chunk::<16>()?;
        let inside = [to, from].map(|a| Ipv6Addr::from(*a).is_loopback());
        (inside.contains(&true), None)
    } else {
        // The ports follow the addresses, all of them in the order in which they are sent.
        let (to, data) = data.split_first_chunk::<4>()?;
        let (from, data) = data.split_first_chunk::<4>()?;
        let (to_port, data) = data.split_first_chunk()?;
        let (from_port, _) = data.split_first_chunk()?;
        let end = |address: &[u8; 4], port: &[u8; 2]| {
            SocketAddrV4::new(Ipv4Addr::from(*address), u16::from_be_bytes(*port))
        };
        let ends = Ends {
            destination: end(to, to_port),
            source: end(from, from_port),
        };
        let inside = [ends.destination, ends.source].map(|end| end.ip().is_loopback());
        (inside.contains(&true), udp.then_some(ends))
    };
    Some(Note {
        program: u32::from_le_bytes(*program),
        incoming,
        size: u32::from_le_bytes(*size),
        inside,
        ends,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(to: [u8; 4], from: [u8; 4]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(4_321u32.to_le_bytes());
        data.extend(90u32.to_le_bytes());
        data.extend(to);
        data.extend(from);
        data.extend(26_503u16.to_be_bytes());
        data.extend(51_234u16.to_be_bytes());
        // Windows adds a number and an identification that nobody needs.
        data.extend([0; 12]);
        data
    }

    #[test]
    fn a_datagram_tells_its_program_its_size_and_its_ends() {
        let note = read(42, &short([37, 244, 28, 9], [192, 168, 0, 20])).unwrap();
        assert_eq!((note.program, note.size), (4_321, 90));
        assert!(!note.incoming && !note.inside);
        let ends = note.ends.unwrap();
        assert_eq!(ends.destination.to_string(), "37.244.28.9:26503");
        assert_eq!(ends.source.to_string(), "192.168.0.20:51234");
        assert!(read(43, &short([1; 4], [2; 4])).unwrap().incoming);
    }

    #[test]
    fn the_ends_of_a_connection_are_nobodys_business() {
        let note = read(11, &short([9; 4], [192, 168, 0, 20])).unwrap();
        assert!(note.incoming);
        assert_eq!(note.ends, None);
    }

    #[test]
    fn what_stays_inside_this_pc_is_told_apart() {
        assert!(
            read(10, &short([127, 0, 0, 1], [127, 0, 0, 1]))
                .unwrap()
                .inside
        );
        let mut data = vec![0; 60];
        data[4] = 7;
        assert!(!read(59, &data).unwrap().inside);
        data[8 + 15] = 1;
        let note = read(59, &data).unwrap();
        assert!(note.inside && note.incoming && note.ends.is_none());
        assert_eq!(note.size, 7);
    }

    #[test]
    fn unknown_and_broken_notes_are_left_alone() {
        assert_eq!(read(12, &short([1; 4], [2; 4])), None);
        for kind in KINDS {
            for length in 0..20 {
                assert_eq!(read(kind, &vec![0; length]), None, "{kind} {length}");
            }
            assert!(read(kind, &[0; 60]).is_some());
        }
    }
}
