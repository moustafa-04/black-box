//! Small things that every call to Windows needs.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null;
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};

/// An error as Windows numbers it.
pub type Result<T> = std::result::Result<T, u32>;

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

pub fn last_error() -> u32 {
    // SAFETY: no arguments.
    unsafe { GetLastError() }
}

/// For calls that return whether they worked.
pub fn check(worked: BOOL) -> Result<()> {
    match worked {
        0 => Err(last_error()),
        _ => Ok(()),
    }
}

/// For calls that return the error itself.
pub fn check_code(code: u32) -> Result<()> {
    match code {
        0 => Ok(()),
        error => Err(error),
    }
}

/// The performance counter, by which Windows also dates its notes.
pub fn ticks() -> u64 {
    let mut ticks = 0;
    // SAFETY: the pointer is valid. The call cannot fail on any Windows that runs this.
    unsafe { QueryPerformanceCounter(&mut ticks) };
    ticks as u64
}

pub fn ticks_per_second() -> u64 {
    let mut ticks = 0;
    // SAFETY: as above.
    unsafe { QueryPerformanceFrequency(&mut ticks) };
    ticks as u64
}

/// A handle that closes itself.
#[derive(Debug)]
pub struct Handle(pub HANDLE);

// SAFETY: handles of Windows may be used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and nobody else closes it.
        unsafe { CloseHandle(self.0) };
    }
}

/// Something to wait for. Once it has happened, it stays that way.
#[derive(Debug)]
pub struct Event(Handle);

impl Event {
    pub fn new() -> Result<Event> {
        // SAFETY: a nameless event with default security.
        let handle = unsafe { CreateEventW(null(), 1, 0, null()) };
        match handle.is_null() {
            true => Err(last_error()),
            false => Ok(Event(Handle(handle))),
        }
    }

    pub fn set(&self) {
        // SAFETY: the handle is open.
        unsafe { SetEvent(self.0 .0) };
    }

    /// Returns whether it has happened within this time.
    pub fn wait(&self, ms: u32) -> bool {
        // SAFETY: the handle is open.
        unsafe { WaitForSingleObject(self.0 .0, ms) == WAIT_OBJECT_0 }
    }

    pub fn raw(&self) -> HANDLE {
        self.0 .0
    }
}
