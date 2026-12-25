//! The optional service. While a match is on, it passes on what Windows notes about the packets of
//! the game: when, how large, from where and to where. The rest of the time it does not even run.
//!
//! ```text
//! blackbox-traffic install      once, by an administrator
//! blackbox-traffic uninstall    likewise
//! blackbox-traffic ask          asks for an administrator and then uninstalls
//! blackbox-traffic run          this is how Windows starts it
//! ```
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod service;
#[cfg(windows)]
mod setup;
#[cfg(windows)]
mod trace;
#[cfg(windows)]
mod win;

/// The exit code is the error that Windows gave, or zero.
#[cfg(windows)]
fn main() {
    let done = match std::env::args().nth(1).as_deref() {
        Some("run") => service::run(),
        Some("install") => setup::install(),
        Some("uninstall") => setup::uninstall(),
        Some("ask") => setup::ask_and_uninstall(),
        _ => Err(windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER),
    };
    std::process::exit(done.err().unwrap_or(0) as i32);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This is a Windows service.");
}
