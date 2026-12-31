//! What the shell needs from Windows. Elsewhere, where the app is only ever tried out, simple
//! stand-ins do.

use lagsight_core::advice::Page;
use lagsight_core::language::Language;
use lagsight_core::log;
use serde::Serialize;

/// What the app calls itself, in every language. The uninstaller removes the entry with this name.
pub const NAME: &str = "Lagsight";

/// The language to begin with, until the user chooses one.
pub fn language() -> Language {
    #[cfg(windows)]
    let arabic = lagsight_platform::desktop::speaks_arabic();
    #[cfg(not(windows))]
    let arabic = true;
    if arabic {
        Language::Arabic
    } else {
        Language::English
    }
}

/// Tells the app to start without a window.
pub const BACKGROUND: &str = "--background";

/// The optional service that times the game's packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Missing,
    /// It does not fit to this version of the app.
    Outdated,
    Installed,
}

#[cfg(windows)]
mod imp {
    use super::Service;
    pub use lagsight_platform::autostart::{is_on, set};
    pub use lagsight_platform::desktop::{
        choose, color_title_bar, offer_icon_again, show, small_icon_size, Entry,
    };
    pub use lagsight_platform::https::{install, Https};
    use lagsight_platform::service::{self, Installed};

    pub fn service() -> Service {
        match service::installed() {
            Installed::No => Service::Missing,
            Installed::Outdated => Service::Outdated,
            Installed::Yes => Service::Installed,
        }
    }

    /// Installs it or removes it, after Windows has asked the user for an administrator. Fails with
    /// the number that Windows gives the reason.
    pub fn set_service(on: bool, window: &tauri::WebviewWindow) -> Result<(), u32> {
        let parent = window
            .hwnd()
            .map_or(std::ptr::null_mut(), |handle| handle.0);
        match on {
            true => service::install(parent),
            false => service::uninstall(parent),
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Service;
    use lagsight_core::update;
    use std::sync::atomic::{AtomicBool, Ordering};

    static STARTS: AtomicBool = AtomicBool::new(false);
    static LISTENS: AtomicBool = AtomicBool::new(false);

    /// Knows of no newer version.
    pub struct Https;

    impl update::Web for Https {
        fn get(
            &self,
            _: update::Request,
            _: &mut dyn FnMut(usize, Option<usize>),
        ) -> Result<update::Reply, String> {
            Err("only Windows can ask".into())
        }

        fn sha256(&self, _: &[u8]) -> Option<String> {
            None
        }
    }

    pub fn install(_: &std::path::Path) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }

    pub fn is_on(_: &str) -> bool {
        STARTS.load(Ordering::Relaxed)
    }

    pub fn set(_: &str, command: Option<&str>) -> std::io::Result<()> {
        STARTS.store(command.is_some(), Ordering::Relaxed);
        Ok(())
    }

    pub fn show(_: &str) -> std::io::Result<()> {
        Ok(())
    }

    pub fn service() -> Service {
        match LISTENS.load(Ordering::Relaxed) {
            true => Service::Installed,
            false => Service::Missing,
        }
    }

    pub fn set_service(on: bool, _: &tauri::WebviewWindow) -> Result<(), u32> {
        LISTENS.store(on, Ordering::Relaxed);
        Ok(())
    }
}

pub use imp::*;

/// Shows a page of Windows to the user.
pub fn open(page: Page) {
    let shown = show(match page {
        Page::Network => "ms-settings:network-status",
        Page::Wifi => "ms-settings:network-wifi",
        Page::Tasks => "taskmgr.exe",
    });
    if let Err(error) = shown {
        log!("{page:?} could not be opened: {error}");
    }
}

/// Shows a page in the browser of the user.
pub fn browse(address: &str) {
    if let Err(error) = show(address) {
        log!("{address} could not be opened: {error}");
    }
}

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
