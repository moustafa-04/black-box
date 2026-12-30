//! The few things about windows, menus and icons that Tauri does not offer.

use lagsight_core::language::{self, Language};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::w;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DestroyMenu, DestroyWindow, GetCursorPos,
    GetSystemMetrics, PostMessageW, RegisterWindowMessageW, SendMessageW, SetForegroundWindow,
    SetMenuDefaultItem, TrackPopupMenu, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    SM_CXSMICON, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LAYOUTRTL, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTALIGN, WM_NULL, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// Whether Windows itself speaks Arabic to this user.
pub fn speaks_arabic() -> bool {
    const ARABIC: u16 = 1;
    // The lower ten bits are the language, and the others the country.
    // SAFETY: no pointers are involved.
    unsafe { GetUserDefaultUILanguage() & 0x3ff == ARABIC }
}

/// The size of an icon beside the clock, in pixels.
pub fn small_icon_size() -> u32 {
    // SAFETY: no pointers are involved.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    u32::try_from(size).ok().filter(|s| *s > 0).unwrap_or(16)
}

/// Offers an icon to the taskbar once more. `window` is the hidden one behind the icon, which does
/// this when it hears that the taskbar has started anew.
pub fn offer_icon_again(window: *mut c_void) {
    // SAFETY: the message carries no pointers. A window that is gone by now only gives an error.
    unsafe {
        let started_anew = RegisterWindowMessageW(w!("TaskbarCreated"));
        SendMessageW(window as HWND, started_anew, 0, 0);
    }
}

/// Gives the title bar this color, so that it belongs to the page. Windows 10 ignores it.
pub fn color_title_bar(window: *mut c_void, [red, green, blue]: [u8; 3]) {
    let color = u32::from_le_bytes([red, green, blue, 0]);
    // SAFETY: the size is that of the color. A window that is gone by now only gives an error.
    unsafe {
        DwmSetWindowAttribute(
            window as HWND,
            DWMWA_CAPTION_COLOR as u32,
            std::ptr::from_ref(&color).cast(),
            size_of_val(&color) as u32,
        );
    }
}

#[derive(Debug, Clone, Default)]
pub struct Entry {
    /// `None` for a line between two groups.
    pub text: Option<String>,
    pub checked: bool,
    pub disabled: bool,
    /// The one that a plain click on the icon stands for.
    pub default: bool,
}

/// Shows a menu at the mouse pointer, laid out from right to left, and waits for the choice. It
/// needs a thread of its own, because it blocks until the menu is closed.
pub fn choose(entries: &[Entry]) -> Option<usize> {
    // SAFETY: the window and the menu are created, used and destroyed here, on one thread, and the
    // texts live until the menu has copied them.
    unsafe {
        let owner = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        let menu = CreatePopupMenu();
        for (i, entry) in entries.iter().enumerate() {
            let Some(text) = &entry.text else {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                continue;
            };
            let mut flags = MF_STRING;
            if entry.checked {
                flags |= MF_CHECKED;
            }
            if entry.disabled {
                flags |= MF_GRAYED;
            }
            // A single "&" would underline the next letter instead.
            let text = text.replace('&', "&&");
            let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
            AppendMenuW(menu, flags, i + 1, text.as_ptr());
            if entry.default {
                SetMenuDefaultItem(menu, i as u32 + 1, 0);
            }
        }
        let mut at = POINT::default();
        GetCursorPos(&mut at);
        let side = match language::current() {
            Language::Arabic => TPM_LAYOUTRTL | TPM_RIGHTALIGN,
            Language::English => TPM_LEFTALIGN,
        };
        // Without both of these the menu would stay open when the user clicks elsewhere.
        SetForegroundWindow(owner);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | side | TPM_BOTTOMALIGN,
            at.x,
            at.y,
            0,
            owner,
            null(),
        );
        PostMessageW(owner, WM_NULL, 0, 0);
        DestroyMenu(menu);
        DestroyWindow(owner);
        usize::try_from(chosen).ok()?.checked_sub(1)
    }
}

/// Opens a program or a page of the settings, as if the user had clicked it.
pub fn show(what: &str) -> std::io::Result<()> {
    let what: Vec<u16> = what.encode_utf16().chain([0]).collect();
    // SAFETY: both texts end with a zero and live until the call returns.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            w!("open"),
            what.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    // By an old custom, everything above 32 means that it went well.
    match result as usize {
        33.. => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}
