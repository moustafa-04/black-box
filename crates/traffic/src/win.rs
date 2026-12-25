//! Small things that both the service and the app need from Windows.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_INVALID_FUNCTION, ERROR_IO_PENDING, ERROR_OPERATION_ABORTED,
    ERROR_TIMEOUT, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, OpenSCManagerW, OpenServiceW, SC_HANDLE,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetExitCodeProcess, ResetEvent, SetEvent, WaitForMultipleObjects,
    WaitForSingleObject, INFINITE,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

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

/// One end of a pipe. Whatever is asked of it can be given up.
#[derive(Debug)]
pub struct End {
    handle: Handle,
    /// Set by Windows when what was last asked is done.
    done: Event,
}

impl End {
    /// The pipe must have been opened for overlapped use.
    pub fn new(handle: Handle) -> Result<End> {
        Ok(End {
            handle,
            done: Event::new()?,
        })
    }

    pub fn raw(&self) -> HANDLE {
        self.handle.0
    }

    /// `begin` asks Windows for something that may take a while, and returns whether it is done
    /// already. Returns how many bytes that moved. If it takes longer than `ms`, or if `stop`
    /// happens first, it is given up.
    pub fn ask(
        &mut self,
        begin: impl FnOnce(HANDLE, *mut OVERLAPPED) -> BOOL,
        stop: &Event,
        ms: u32,
    ) -> Result<usize> {
        // SAFETY: the handle is open.
        unsafe { ResetEvent(self.done.raw()) };
        let mut later = OVERLAPPED {
            hEvent: self.done.raw(),
            ..Default::default()
        };
        match check(begin(self.handle.0, &mut later)) {
            Ok(()) | Err(ERROR_IO_PENDING) => {}
            Err(error) => return Err(error),
        }
        let either = [self.done.raw(), stop.raw()];
        // SAFETY: both handles are open.
        let first = unsafe { WaitForMultipleObjects(2, either.as_ptr(), 0, ms) };
        let mut moved = 0;
        // SAFETY: Windows has begun with `later`. Waiting for the result makes sure that it does
        // not write there any more when this returns.
        let ended = unsafe {
            if first != WAIT_OBJECT_0 {
                CancelIoEx(self.handle.0, &later);
            }
            GetOverlappedResult(self.handle.0, &later, &mut moved, 1)
        };
        match check(ended) {
            Ok(()) => Ok(moved as usize),
            Err(ERROR_OPERATION_ABORTED) if first == WAIT_TIMEOUT => Err(ERROR_TIMEOUT),
            Err(error) => Err(error),
        }
    }
}

/// A handle of the service manager that closes itself. As long as one is open, a service that was
/// removed does not go away.
#[derive(Debug)]
pub struct Service(SC_HANDLE);

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: the handle is open, and nobody else closes it.
        unsafe { CloseServiceHandle(self.0) };
    }
}

impl Service {
    /// Takes over a handle that a call has just returned.
    pub fn new(handle: SC_HANDLE) -> Result<Service> {
        match handle.is_null() {
            true => Err(last_error()),
            false => Ok(Service(handle)),
        }
    }

    /// The list of all services on this PC.
    pub fn manager(access: u32) -> Result<Service> {
        // SAFETY: no names means this PC and its only list.
        Service::new(unsafe { OpenSCManagerW(null(), null(), access) })
    }

    pub fn open(&self, name: &str, access: u32) -> Result<Service> {
        // SAFETY: the handle is open, and the name ends with a zero.
        Service::new(unsafe { OpenServiceW(self.0, wide(name).as_ptr(), access) })
    }

    pub fn raw(&self) -> SC_HANDLE {
        self.0
    }
}

/// Runs a program as an administrator, after Windows has asked the user for that, and waits for its
/// end. The question belongs to the window `parent`, if there is one. If the user declines, the
/// error is `ERROR_CANCELLED`. The program reports its own error as its exit code.
pub fn as_administrator(program: &Path, what: &str, parent: *mut c_void) -> Result<()> {
    let (verb, file, what) = (wide("runas"), wide(program), wide(what));
    let mut order = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // Whoever calls this says what went wrong. Windows would do so in a window of its own, which
        // nobody sees behind the game.
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        hwnd: parent,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: what.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    // SAFETY: the texts end with a zero and live until the call returns. Parts of Windows that it
    // may use want COM to be ready. That is undone only if it was done here.
    let begun = unsafe {
        let com = CoInitializeEx(
            null_mut(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let begun = check(ShellExecuteExW(&mut order));
        if com >= 0 {
            CoUninitialize();
        }
        begun
    };
    begun?;
    if order.hProcess.is_null() {
        return Err(ERROR_INVALID_FUNCTION);
    }
    let other = Handle(order.hProcess);
    let mut result = 0;
    // SAFETY: the handle is open.
    unsafe {
        WaitForSingleObject(other.0, INFINITE);
        check(GetExitCodeProcess(other.0, &mut result))?;
    }
    check_code(result)
}
