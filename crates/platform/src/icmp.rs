//! Pings through the Windows ICMP helper, the same one `ping.exe` uses.
//!
//! One thread sends every probe and receives every answer. It does nothing else and runs at the
//! highest ordinary priority, so a game that keeps all cores busy does not distort the times.

use lagsight_core::model::{LossCause, Outcome, ProbeRequest};
use lagsight_core::route::Echo;
use lagsight_core::runner::Events;
use std::ffi::c_void;
use std::net::Ipv4Addr;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    IcmpCloseHandle, IcmpCreateFile, IcmpParseReplies, IcmpSendEcho2, ICMP_ECHO_REPLY,
    IP_DEST_HOST_UNREACHABLE, IP_DEST_NET_UNREACHABLE, IP_DEST_PORT_UNREACHABLE,
    IP_DEST_PROT_UNREACHABLE, IP_DEST_UNREACHABLE, IP_OPTION_INFORMATION, IP_REQ_TIMED_OUT,
    IP_SUCCESS, IP_TTL_EXPIRED_TRANSIT,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetEvent, SetThreadInformation, SetThreadPriority,
    ThreadPowerThrottling, WaitForSingleObjectEx, INFINITE,
    THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
    THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

const DEFAULT_TTL: u8 = 128;
const PLAIN_PAYLOAD: u16 = 32;

/// Varied bytes, so nothing on the way can shrink the long packets.
static PAYLOAD: [u8; 1_472] = {
    let mut bytes = [0; 1_472];
    let mut i = 0;
    while i < bytes.len() {
        bytes[i] = (i * 167 % 251) as u8;
        i += 1;
    }
    bytes
};

/// Room for one answer with the longest payload, the error message and the status block that
/// Windows appends.
#[repr(C, align(16))]
struct Buffer([u8; 2_048]);

impl Buffer {
    fn new() -> Box<Buffer> {
        Box::new(Buffer([0; 2_048]))
    }

    fn pointer(&mut self) -> *mut c_void {
        self.0.as_mut_ptr().cast()
    }

    /// The first answer, once Windows has written `count` of them.
    fn answer(&self, count: u32) -> Option<Answer> {
        if count == 0 {
            return None;
        }
        // SAFETY: Windows wrote at least one reply to the start of the buffer, which is large
        // enough for it and aligned.
        let reply = unsafe { &*self.0.as_ptr().cast::<ICMP_ECHO_REPLY>() };
        Some(Answer {
            from: Ipv4Addr::from(reply.Address.to_ne_bytes()),
            status: reply.Status,
            reported_ms: reply.RoundTripTime,
        })
    }
}

struct Answer {
    from: Ipv4Addr,
    status: u32,
    reported_ms: u32,
}

impl Answer {
    /// Our own clock is much finer than the whole milliseconds Windows reports, but it also
    /// counts the time this thread waited for a processor. A large difference is only that.
    fn rtt_us(&self, measured: Duration) -> u32 {
        let measured = u32::try_from(measured.as_micros()).unwrap_or(u32::MAX);
        let reported = self.reported_ms.saturating_mul(1_000);
        if measured > reported.saturating_add(20_000) {
            reported + 500
        } else {
            measured
        }
    }
}

/// An ICMP handle that closes itself.
#[derive(Debug)]
struct Icmp(HANDLE);

impl Icmp {
    fn open() -> Option<Icmp> {
        // SAFETY: no arguments.
        let handle = unsafe { IcmpCreateFile() };
        (handle != INVALID_HANDLE_VALUE && !handle.is_null()).then_some(Icmp(handle))
    }
}

impl Drop for Icmp {
    fn drop(&mut self) {
        // SAFETY: the handle is open and nobody else closes it.
        unsafe { IcmpCloseHandle(self.0) };
    }
}

fn options(ttl: u8) -> IP_OPTION_INFORMATION {
    IP_OPTION_INFORMATION {
        Ttl: ttl,
        ..Default::default()
    }
}

fn raw(address: Ipv4Addr) -> u32 {
    u32::from_ne_bytes(address.octets())
}

// ---- one ping that waits ------------------------------------------------------------------

pub fn echo(address: Ipv4Addr, ttl: Option<u8>, timeout_ms: u32) -> Echo {
    let Some(icmp) = Icmp::open() else {
        return Echo::Nothing;
    };
    let mut buffer = Buffer::new();
    let options = options(ttl.unwrap_or(DEFAULT_TTL));
    let sent = Instant::now();
    // SAFETY: all pointers are valid for the sizes given, for the whole call. Without an event or
    // a callback the call returns only when it is finished.
    let count = unsafe {
        IcmpSendEcho2(
            icmp.0,
            null_mut(),
            None,
            null(),
            raw(address),
            PAYLOAD.as_ptr().cast(),
            PLAIN_PAYLOAD,
            &options,
            buffer.pointer(),
            size_of::<Buffer>() as u32,
            timeout_ms,
        )
    };
    let took = sent.elapsed();
    match buffer.answer(count) {
        Some(a) if a.status == IP_SUCCESS => Echo::Reply {
            rtt_us: a.rtt_us(took),
        },
        Some(a) if a.status == IP_TTL_EXPIRED_TRANSIT => Echo::Expired {
            from: a.from,
            rtt_us: a.rtt_us(took),
        },
        _ => Echo::Nothing,
    }
}

// ---- the probing thread -------------------------------------------------------------------

/// Wakes the probing thread.
#[derive(Debug)]
struct Signal(HANDLE);

// SAFETY: event handles may be used from any thread.
unsafe impl Send for Signal {}
unsafe impl Sync for Signal {}

impl Signal {
    fn new() -> Signal {
        // SAFETY: a nameless event that resets itself, with default security.
        Signal(unsafe { CreateEventW(null(), 0, 0, null()) })
    }

    fn set(&self) {
        // SAFETY: the handle stays open as long as `self`.
        unsafe { SetEvent(self.0) };
    }

    /// Waits for `set`. Answers that arrive meanwhile are delivered from inside this call.
    fn wait(&self) {
        // SAFETY: as above.
        unsafe { WaitForSingleObjectEx(self.0, INFINITE, 1) };
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        // SAFETY: the handle is open and nobody else closes it.
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Debug)]
pub struct Prober {
    /// `None` ends the thread.
    queue: Sender<Option<ProbeRequest>>,
    signal: Arc<Signal>,
}

impl Prober {
    pub fn new(events: Events) -> Prober {
        let (queue, inbox) = channel();
        let signal = Arc::new(Signal::new());
        let wake = signal.clone();
        std::thread::Builder::new()
            .name("prober".into())
            .spawn(move || run(&inbox, &wake, &events))
            .expect("the system can start a thread");
        Prober { queue, signal }
    }

    pub fn send(&self, request: ProbeRequest) {
        let _ = self.queue.send(Some(request));
        self.signal.set();
    }
}

impl Drop for Prober {
    fn drop(&mut self) {
        let _ = self.queue.send(None);
        self.signal.set();
    }
}

fn run(inbox: &Receiver<Option<ProbeRequest>>, signal: &Signal, events: &Events) {
    prefer_this_thread();
    let mut icmp = None;
    loop {
        match inbox.try_recv() {
            Ok(Some(request)) => {
                if icmp.is_none() {
                    icmp = Icmp::open();
                }
                match &icmp {
                    Some(icmp) => start(icmp, &request, events),
                    None => events.probe(request.token, Outcome::Lost(LossCause::LocalError)),
                }
            }
            Ok(None) | Err(TryRecvError::Disconnected) => return,
            Err(TryRecvError::Empty) => signal.wait(),
        }
    }
}

/// The thread only ever runs for microseconds, so taking precedence costs other programs nothing.
/// Windows would otherwise slow down a program without a visible window.
fn prefer_this_thread() {
    let state = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    // SAFETY: the structure matches the information class, and its size is given.
    unsafe {
        let thread = GetCurrentThread();
        SetThreadPriority(thread, THREAD_PRIORITY_TIME_CRITICAL);
        SetThreadInformation(
            thread,
            ThreadPowerThrottling,
            (&raw const state).cast(),
            size_of_val(&state) as u32,
        );
    }
}

/// A probe on its way. Windows holds pointers into it until it calls `finished`.
struct Pending {
    buffer: Box<Buffer>,
    token: u64,
    sent: Instant,
    /// Who must answer, and how. The packet runs out of time on whatever device is at that distance,
    /// and many providers have several there that take turns.
    from: Option<Ipv4Addr>,
    status: u32,
    events: Events,
}

fn start(icmp: &Icmp, request: &ProbeRequest, events: &Events) {
    // A device that refuses pings still reports a packet that runs out of time on it.
    let (address, ttl, status) = match request.via_ttl {
        Some(ttl) => (request.toward, ttl, IP_TTL_EXPIRED_TRANSIT),
        None => (request.address, DEFAULT_TTL, IP_SUCCESS),
    };
    let options = options(ttl);
    let mut pending = Box::new(Pending {
        buffer: Buffer::new(),
        token: request.token,
        sent: Instant::now(),
        from: request.via_ttl.is_none().then_some(request.address),
        status,
        events: events.clone(),
    });
    let buffer = pending.buffer.pointer();
    let context = Box::into_raw(pending);
    // SAFETY: the payload is static, the options are copied by the call, and the buffer and the
    // context stay alive until `finished` takes them back.
    let started = unsafe {
        (*context).sent = Instant::now();
        let count = IcmpSendEcho2(
            icmp.0,
            null_mut(),
            Some(finished),
            context.cast(),
            raw(address),
            PAYLOAD.as_ptr().cast(),
            request.payload.min(PAYLOAD.len() as u16),
            &options,
            buffer,
            size_of::<Buffer>() as u32,
            request.timeout_ms,
        );
        count != 0 || GetLastError() == ERROR_IO_PENDING
    };
    if !started {
        // SAFETY: the call failed, so Windows will never use the context.
        let pending = unsafe { Box::from_raw(context) };
        events.probe(pending.token, Outcome::Lost(LossCause::LocalError));
    }
}

/// Called by Windows on the probing thread, exactly once per started probe.
unsafe extern "system" fn finished(context: *mut c_void, _: *mut IO_STATUS_BLOCK, _: u32) {
    let now = Instant::now();
    // SAFETY: `start` handed over this box.
    let mut pending = unsafe { Box::from_raw(context.cast::<Pending>()) };
    // SAFETY: the buffer has the given size, and Windows has finished writing to it.
    let (count, error) = unsafe {
        let count = IcmpParseReplies(pending.buffer.pointer(), size_of::<Buffer>() as u32);
        (count, GetLastError())
    };
    let answer = pending.buffer.answer(count);
    // Without an answer the error says why. No error either means that time simply ran out.
    let status = match &answer {
        Some(answer) => answer.status,
        None if error == IP_SUCCESS => IP_REQ_TIMED_OUT,
        None => error,
    };
    let outcome = match answer {
        Some(a) if is_meant(&a, pending.status, pending.from) => Outcome::Reply {
            rtt_us: a.rtt_us(now - pending.sent),
        },
        _ => Outcome::Lost(match status {
            IP_REQ_TIMED_OUT => LossCause::Timeout,
            IP_DEST_NET_UNREACHABLE
            | IP_DEST_HOST_UNREACHABLE
            | IP_DEST_PROT_UNREACHABLE
            | IP_DEST_PORT_UNREACHABLE
            | IP_DEST_UNREACHABLE
            | IP_TTL_EXPIRED_TRANSIT
            | IP_SUCCESS => LossCause::Unreachable,
            _ => LossCause::LocalError,
        }),
    };
    pending.events.probe(pending.token, outcome);
}

fn is_meant(answer: &Answer, status: u32, from: Option<Ipv4Addr>) -> bool {
    answer.status == status && from.is_none_or(|from| from == answer.from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_that_take_turns_count_as_one() {
        let on_the_way = |last| Answer {
            from: Ipv4Addr::new(10, 0, 0, last),
            status: IP_TTL_EXPIRED_TRANSIT,
            reported_ms: 9,
        };
        assert!(is_meant(&on_the_way(1), IP_TTL_EXPIRED_TRANSIT, None));
        assert!(is_meant(&on_the_way(2), IP_TTL_EXPIRED_TRANSIT, None));
        // A device that is asked itself has to answer itself.
        let asked = Some(Ipv4Addr::new(10, 0, 0, 1));
        assert!(!is_meant(&on_the_way(1), IP_SUCCESS, asked));
        let reply = |last| Answer {
            status: IP_SUCCESS,
            ..on_the_way(last)
        };
        assert!(is_meant(&reply(1), IP_SUCCESS, asked));
        assert!(!is_meant(&reply(2), IP_SUCCESS, asked));
    }
}
