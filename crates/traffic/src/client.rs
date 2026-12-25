//! What the app needs to deal with the service: whether it is there, installing and removing it,
//! starting it, and listening to it.

use crate::win::{as_administrator, check, last_error, wide, End, Event, Handle, Result, Service};
use crate::{LISTED, LISTED_VERSION, PIPE, PROGRAM, SERVICE, VERSION};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_SERVICE_ALREADY_RUNNING, GENERIC_READ, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING,
    SECURITY_ANONYMOUS, SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
use windows_sys::Win32::System::Services::{
    StartServiceW, SC_MANAGER_CONNECT, SERVICE_QUERY_STATUS, SERVICE_START,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    No,
    /// It speaks another language than this version of the app.
    Outdated,
    Yes,
}

pub fn installed() -> Installed {
    let manager = Service::manager(SC_MANAGER_CONNECT);
    match manager.and_then(|m| m.open(SERVICE, SERVICE_QUERY_STATUS)) {
        Err(_) => Installed::No,
        Ok(_) if listed_version() == Some(VERSION.into()) => Installed::Yes,
        Ok(_) => Installed::Outdated,
    }
}

fn listed_version() -> Option<u32> {
    let mut version = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the names end with a zero, and `size` is the size of what is asked for.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(LISTED).as_ptr(),
            wide(LISTED_VERSION).as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut version).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(version)
}

/// Installs the service that came along with the app. Windows asks for an administrator first, on
/// behalf of the window `parent`. Returns when it is done.
pub fn install(parent: *mut c_void) -> Result<()> {
    as_administrator(&program()?, "install", parent)
}

/// Removes it again, in the same way.
pub fn uninstall(parent: *mut c_void) -> Result<()> {
    as_administrator(&program()?, "uninstall", parent)
}

/// It lies next to the program of the app.
fn program() -> Result<PathBuf> {
    let this = std::env::current_exe().map_err(|_| ERROR_FILE_NOT_FOUND)?;
    let program = this.with_file_name(PROGRAM);
    program
        .exists()
        .then_some(program)
        .ok_or(ERROR_FILE_NOT_FOUND)
}

/// Starts it if it does not run. It ends by itself when nobody listens.
pub fn start() -> Result<()> {
    let manager = Service::manager(SC_MANAGER_CONNECT)?;
    let service = manager.open(SERVICE, SERVICE_START)?;
    // SAFETY: the handle is open, and there is nothing to tell the service.
    match check(unsafe { StartServiceW(service.raw(), 0, null()) }) {
        Err(ERROR_SERVICE_ALREADY_RUNNING) => Ok(()),
        done => done,
    }
}

/// The app's end of the pipe.
#[derive(Debug)]
pub struct Line(End);

impl Line {
    /// Only one program at a time can listen.
    pub fn open() -> Result<Line> {
        // Whoever is on the other side does not learn who this is, and cannot act in their name.
        let nameless = SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS;
        // SAFETY: the name ends with a zero.
        let handle = unsafe {
            CreateFileW(
                wide(PIPE).as_ptr(),
                GENERIC_READ,
                FILE_SHARE_NONE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | nameless,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        Ok(Line(End::new(Handle(handle))?))
    }

    /// Waits for what the service says next, and returns how long that is. Fails if the service is
    /// gone, if it says nothing for so long, or if `stop` happens first.
    pub fn read(&mut self, buffer: &mut [u8], stop: &Event, ms: u32) -> Result<usize> {
        let (start, length) = (buffer.as_mut_ptr(), buffer.len() as u32);
        // SAFETY: the buffer stays until `ask` returns, and by then Windows is done with it.
        let read = |pipe, later| unsafe { ReadFile(pipe, start, length, null_mut(), later) };
        self.0.ask(read, stop, ms)
    }
}
