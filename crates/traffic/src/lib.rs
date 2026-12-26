//! What the optional service hears from Windows, what it tells the app about it, and how the app
//! deals with the service.
//!
//! Windows notes for every packet which program sent or received it, how large it was, the two
//! addresses and the time. What is inside a packet is not in those notes, so nothing here could
//! ever read it.

#[cfg(windows)]
pub mod client;
pub mod message;
pub mod note;
#[cfg(windows)]
pub mod win;

/// The name under which Windows knows the service.
pub const SERVICE: &str = "LagsightTraffic";
/// The program, which comes along with the app.
pub const PROGRAM: &str = "lagsight-traffic.exe";
/// Where the app listens to it.
pub const PIPE: &str = r"\\.\pipe\LagsightTraffic";
/// Raised with every change to the messages. An older service has to be installed anew.
pub const VERSION: u8 = 1;
/// The program whose packets are reported one by one.
pub const GAME: &str = "Overwatch.exe";

/// The place of the service on the list of programs in the settings of Windows, and the name of the
/// value that tells which messages it sends.
pub const LISTED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\LagsightTraffic";
pub const LISTED_VERSION: &str = "MessageVersion";
