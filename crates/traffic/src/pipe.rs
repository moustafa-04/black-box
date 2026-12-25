//! The pipe through which the app listens to the service. Only programs that somebody uses at this
//! PC can open it, and only to read.

use crate::win::{check, last_error, wide, Event, Handle, Result};
use blackbox_traffic::PIPE;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_CONNECTED,
    ERROR_TIMEOUT, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::Storage::FileSystem::{
    WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_OUTBOUND,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{ResetEvent, WaitForMultipleObjects};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// Nobody over the network. Windows itself everything. Whoever sits at this PC may read.
const WHO: &str = "D:P(D;;FA;;;NU)(A;;FA;;;SY)(A;;FR;;;IU)";
/// Room for several seconds, so that a busy app does not hold up the service.
const ROOM: u32 = 64 << 10;
/// An app that has not read anything for so long is not there any more.
const PATIENCE_MS: u32 = 5_000;

/// Who may do what with something, translated from the language that Windows has for that.
#[derive(Debug)]
pub struct Access(PSECURITY_DESCRIPTOR);

impl Access {
    pub fn new(rules: &str) -> Result<Access> {
        let mut access = null_mut();
        // SAFETY: the rules end with a zero, and the result goes into `access`.
        check(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide(rules).as_ptr(),
                SDDL_REVISION_1,
                &mut access,
                null_mut(),
            )
        })?;
        Ok(Access(access))
    }

    pub fn raw(&self) -> PSECURITY_DESCRIPTOR {
        self.0
    }
}

impl Drop for Access {
    fn drop(&mut self) {
        // SAFETY: Windows allocated it for `new`.
        unsafe { LocalFree(self.0) };
    }
}

#[derive(Debug)]
pub struct Pipe {
    handle: Handle,
    /// Set by Windows when what was last asked of the pipe is done.
    done: Event,
}

impl Pipe {
    /// Fails if another program already uses the name.
    pub fn new() -> Result<Pipe> {
        let access = Access::new(WHO)?;
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: access.raw(),
            bInheritHandle: 0,
        };
        // SAFETY: the name ends with a zero, and the rest lives until the call returns.
        let handle = unsafe {
            CreateNamedPipeW(
                wide(PIPE).as_ptr(),
                PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                ROOM,
                0,
                0,
                &security,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(last_error());
        }
        Ok(Pipe {
            handle: Handle(handle),
            done: Event::new()?,
        })
    }

    /// Waits until the app opens the pipe. Returns false if it does not do so in this time, or if
    /// `stop` happens first.
    pub fn wait_for_app(&self, stop: &Event, ms: u32) -> Result<bool> {
        let mut overlapped = self.overlapped();
        // SAFETY: `finish` does not return before Windows is done with `overlapped`.
        let begun = unsafe { ConnectNamedPipe(self.handle.0, &mut overlapped) };
        match check(begun) {
            Ok(()) | Err(ERROR_PIPE_CONNECTED) => Ok(true),
            // It came and went.
            Err(ERROR_NO_DATA) => Ok(true),
            Err(ERROR_IO_PENDING) => match self.finish(&overlapped, stop, ms) {
                Ok(_) => Ok(true),
                Err(ERROR_OPERATION_ABORTED | ERROR_TIMEOUT) => Ok(false),
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        }
    }

    /// Fails when the app is gone, or when `stop` happens first.
    pub fn write(&self, mut bytes: &[u8], stop: &Event) -> Result<()> {
        while !bytes.is_empty() {
            let mut overlapped = self.overlapped();
            // SAFETY: `finish` does not return before Windows is done with both.
            let begun = unsafe {
                WriteFile(
                    self.handle.0,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    null_mut(),
                    &mut overlapped,
                )
            };
            match check(begun) {
                Ok(()) | Err(ERROR_IO_PENDING) => {}
                Err(error) => return Err(error),
            }
            let written = self.finish(&overlapped, stop, PATIENCE_MS)?;
            bytes = &bytes[written..];
        }
        Ok(())
    }

    /// Makes room for the next one.
    pub fn part_with_app(&self) {
        // SAFETY: the handle is open.
        unsafe { DisconnectNamedPipe(self.handle.0) };
    }

    fn overlapped(&self) -> OVERLAPPED {
        // SAFETY: the handle is open.
        unsafe { ResetEvent(self.done.raw()) };
        OVERLAPPED {
            hEvent: self.done.raw(),
            ..Default::default()
        }
    }

    /// Waits for the end of what has begun, and returns how many bytes that moved. If it takes too
    /// long or `stop` happens, it is given up.
    fn finish(&self, overlapped: &OVERLAPPED, stop: &Event, ms: u32) -> Result<usize> {
        let either = [self.done.raw(), stop.raw()];
        // SAFETY: both handles are open.
        let first = unsafe { WaitForMultipleObjects(2, either.as_ptr(), 0, ms) };
        let gave_up = first != WAIT_OBJECT_0;
        let mut moved = 0;
        // SAFETY: Windows has begun with this `overlapped`. Waiting for the result makes sure that
        // it does not write to it any more.
        let ended = unsafe {
            if gave_up {
                CancelIoEx(self.handle.0, overlapped);
            }
            GetOverlappedResult(self.handle.0, overlapped, &mut moved, 1)
        };
        check(ended)?;
        Ok(moved as usize)
    }
}
