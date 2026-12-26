//! The pipe through which the app listens to the service. Only programs that somebody uses at this
//! PC can open it, and only to read.

use lagsight_traffic::win::{check, last_error, wide, End, Event, Handle, Result};
use lagsight_traffic::PIPE;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_CONNECTED, ERROR_TIMEOUT,
    INVALID_HANDLE_VALUE,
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
pub struct Pipe(End);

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
        Ok(Pipe(End::new(Handle(handle))?))
    }

    /// Waits until the app opens the pipe. Returns false if it does not do so in this time, or if
    /// `stop` happens first.
    pub fn wait_for_app(&mut self, stop: &Event, ms: u32) -> Result<bool> {
        // SAFETY: `ask` does not return before Windows is done.
        let connect = |pipe, later| unsafe { ConnectNamedPipe(pipe, later) };
        match self.0.ask(connect, stop, ms) {
            // It was faster, or it came and went.
            Ok(_) | Err(ERROR_PIPE_CONNECTED | ERROR_NO_DATA) => Ok(true),
            Err(ERROR_OPERATION_ABORTED | ERROR_TIMEOUT) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Fails when the app is gone, or when `stop` happens first.
    pub fn write(&mut self, mut bytes: &[u8], stop: &Event) -> Result<()> {
        while !bytes.is_empty() {
            let (text, length) = (bytes.as_ptr(), bytes.len() as u32);
            // SAFETY: the bytes stay until `ask` returns, and by then Windows is done with them.
            let write = |pipe, later| unsafe { WriteFile(pipe, text, length, null_mut(), later) };
            let written = self.0.ask(write, stop, PATIENCE_MS)?;
            bytes = &bytes[written..];
        }
        Ok(())
    }

    /// Makes room for the next one.
    pub fn part_with_app(&self) {
        // SAFETY: the handle is open.
        unsafe { DisconnectNamedPipe(self.0.raw()) };
    }
}
