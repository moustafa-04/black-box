//! What the optional service hears from Windows, and what it tells the app about it.
//!
//! Windows notes for every packet which program sent or received it, how large it was, the two
//! addresses and the time. What is inside a packet is not in those notes, so nothing here could
//! ever read it.
#![forbid(unsafe_code)]

pub mod message;
pub mod note;

/// The name under which Windows knows the service.
pub const SERVICE: &str = "BlackBoxTraffic";
/// Where the app listens to it.
pub const PIPE: &str = r"\\.\pipe\BlackBoxTraffic";
/// Raised with every change to the messages. An older service has to be installed anew.
pub const VERSION: u8 = 1;
/// The program whose packets are reported one by one.
pub const GAME: &str = "Overwatch.exe";
