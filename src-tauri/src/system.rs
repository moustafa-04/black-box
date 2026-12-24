//! What the shell needs from Windows. Elsewhere, where the app is only ever tried out, simple
//! stand-ins do.

use blackbox_core::log;

/// The uninstaller removes the entry with this name.
pub const NAME: &str = "الصندوق الأسود";
/// Tells the app to start without a window.
pub const BACKGROUND: &str = "--background";

#[cfg(windows)]
mod imp {
    pub use blackbox_platform::autostart::{is_on, set};
    pub use blackbox_platform::desktop::{
        choose, color_title_bar, offer_icon_again, small_icon_size, Entry,
    };
}

#[cfg(not(windows))]
mod imp {
    use std::sync::atomic::{AtomicBool, Ordering};

    static STARTS: AtomicBool = AtomicBool::new(false);

    pub fn is_on(_: &str) -> bool {
        STARTS.load(Ordering::Relaxed)
    }

    pub fn set(_: &str, command: Option<&str>) -> std::io::Result<()> {
        STARTS.store(command.is_some(), Ordering::Relaxed);
        Ok(())
    }
}

pub use imp::*;

pub fn starts_with_windows() -> bool {
    is_on(NAME)
}

/// Returns whether the app starts with Windows from now on.
pub fn start_with_windows(on: bool) -> bool {
    let changed = std::env::current_exe().and_then(|exe| {
        let command = format!("\"{}\" {BACKGROUND}", exe.display());
        set(NAME, on.then_some(command.as_str()))
    });
    if let Err(error) = changed {
        log!("starting with Windows could not be changed: {error}");
    }
    starts_with_windows()
}
