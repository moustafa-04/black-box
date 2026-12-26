//! What the service does while it runs: it waits for the app, and as long as the app listens it
//! reports what it hears. When nobody has listened for a while, it ends.

use crate::pipe::Pipe;
use crate::trace::Session;
use lagsight_traffic::message::{Message, Packet, Usage};
use lagsight_traffic::note::Note;
use lagsight_traffic::win::{check, ticks, ticks_per_second, wide, Event, Handle, Result};
use lagsight_traffic::{GAME, SERVICE, VERSION};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, MutexGuard};
use windows_sys::core::PWSTR;
use windows_sys::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, INVALID_HANDLE_VALUE, NO_ERROR};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Services::{
    RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
    SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
    SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_STATUS,
    SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW,
    SERVICE_WIN32_OWN_PROCESS,
};

/// With nobody listening, it ends after this time. The app starts it again when it needs it.
const IDLE_MS: u32 = 15_000;
/// How often it reports.
const ROUND_MS: u32 = 100;
/// How often it looks which program is the game, and says what the programs moved.
const ROUNDS_PER_LOOK: u32 = 10;
/// How often it tries again when Windows does not let it listen.
const ROUNDS_PER_TRY: u32 = 50;

/// Hands the program over to Windows, which calls `begin` on a thread of its own.
pub fn run() -> Result<()> {
    let mut name = wide(SERVICE);
    let services = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(begin),
        },
        SERVICE_TABLE_ENTRYW::default(),
    ];
    // SAFETY: the table ends with an empty entry. This returns when the service has ended.
    check(unsafe { StartServiceCtrlDispatcherW(services.as_ptr()) })
}

unsafe extern "system" fn begin(_: u32, _: *mut PWSTR) {
    let Ok(stop) = Event::new() else {
        return;
    };
    // Windows keeps the pointer until the program ends.
    let stop: &'static Event = Box::leak(Box::new(stop));
    // SAFETY: the name ends with a zero, and `told` knows what the pointer is.
    let status = unsafe {
        let context = std::ptr::from_ref(stop).cast();
        RegisterServiceCtrlHandlerExW(wide(SERVICE).as_ptr(), Some(told), context)
    };
    if status.is_null() {
        return;
    }
    say(status, SERVICE_RUNNING, 0);
    let end = serve(stop);
    say(status, SERVICE_STOPPED, end.err().unwrap_or(0));
}

fn say(status: SERVICE_STATUS_HANDLE, state: SERVICE_STATUS_CURRENT_STATE, error: u32) {
    let status_now = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN,
        dwWin32ExitCode: error,
        ..Default::default()
    };
    // SAFETY: the handle comes from Windows, and the status is complete.
    unsafe { SetServiceStatus(status, &status_now) };
}

/// Windows tells the service something.
unsafe extern "system" fn told(what: u32, _: u32, _: *mut c_void, context: *mut c_void) -> u32 {
    match what {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
            // SAFETY: `begin` passed this pointer, and it stays valid.
            unsafe { &*context.cast::<Event>() }.set();
            NO_ERROR
        }
        SERVICE_CONTROL_INTERROGATE => NO_ERROR,
        _ => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

fn serve(stop: &Event) -> Result<()> {
    let mut pipe = Pipe::new()?;
    while pipe.wait_for_app(stop, IDLE_MS)? {
        // It fails when the app stops listening, which is how it always ends.
        let _ = report(&mut pipe, stop);
        pipe.part_with_app();
        if stop.wait(0) {
            break;
        }
    }
    Ok(())
}

/// What was heard since the last report.
#[derive(Default)]
struct Heard {
    /// The program ids of the game. One that hangs may still be there when the next one begins.
    game: Vec<u32>,
    /// The date of the latest note.
    latest: u64,
    packets: Vec<Packet>,
    /// Bytes received and sent, by program id.
    usage: HashMap<u32, (u64, u64)>,
}

impl Heard {
    fn note(&mut self, ticks: u64, note: Note) {
        self.latest = self.latest.max(ticks);
        // What programs on this PC tell each other never uses the line.
        if note.inside {
            return;
        }
        let (received, sent) = self.usage.entry(note.program).or_default();
        *if note.incoming { received } else { sent } += u64::from(note.size);
        if self.game.contains(&note.program) {
            self.packets.extend(note.ends.map(|ends| Packet {
                ticks,
                incoming: note.incoming,
                size: note.size.try_into().unwrap_or(u16::MAX),
                remote: match note.incoming {
                    true => ends.source,
                    false => ends.destination,
                },
            }));
        }
    }
}

/// Reports until the app stops listening or `stop` happens.
fn report(pipe: &mut Pipe, stop: &Event) -> Result<()> {
    let heard = Arc::new(Mutex::new(Heard::default()));
    let mut session = None;
    let mut out = Vec::new();
    Message::Hello { version: VERSION }.write(&mut out);
    let mut until = 0;
    for round in 0u32.. {
        if session.is_none() && round % ROUNDS_PER_TRY == 0 {
            let heard = heard.clone();
            let listener = move |ticks, note| locked(&heard).note(ticks, note);
            match Session::start(Box::new(listener)) {
                Ok(started) => session = Some(started),
                Err(error) => Message::Refused { error }.write(&mut out),
            }
        }
        if round % ROUNDS_PER_LOOK == 0 {
            let game = find(GAME);
            locked(&heard).game = game;
        }
        pipe.write(&out, stop)?;
        out.clear();
        if stop.wait(ROUND_MS) {
            return Ok(());
        }
        let settled = ticks().saturating_sub(ticks_per_second());
        let Some(dropped) = session.as_ref().and_then(|s| s.hurry().ok()) else {
            // Another program may have ended it.
            session = None;
            continue;
        };
        let mut heard = locked(&heard);
        for packet in heard.packets.drain(..) {
            Message::Packet(packet).write(&mut out);
        }
        if (round + 1) % ROUNDS_PER_LOOK == 0 {
            for (program, (received, sent)) in heard.usage.drain() {
                let usage = Usage {
                    program,
                    received,
                    sent,
                };
                Message::Usage(usage).write(&mut out);
            }
        }
        // Windows hands its notes over in the order in which it took them, so everything older than
        // the latest one is here. If nobody sends or receives, there is none, and after a second
        // that is certain too.
        until = heard.latest.max(settled).max(until);
        Message::Until {
            ticks: until,
            dropped,
        }
        .write(&mut out);
    }
    Ok(())
}

fn locked(heard: &Mutex<Heard>) -> MutexGuard<'_, Heard> {
    heard.lock().unwrap_or_else(|e| e.into_inner())
}

/// The ids of the programs with this name. They are looked up in the list of all programs. The
/// programs themselves are not touched.
fn find(name: &str) -> Vec<u32> {
    let mut found = Vec::new();
    // SAFETY: no pointers.
    let list = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if list == INVALID_HANDLE_VALUE {
        return found;
    }
    let list = Handle(list);
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: the entry tells how large it is.
    let mut more = unsafe { Process32FirstW(list.0, &mut entry) };
    while more != 0 {
        let length = entry.szExeFile.iter().position(|c| *c == 0);
        let length = length.unwrap_or(entry.szExeFile.len());
        let this = String::from_utf16_lossy(&entry.szExeFile[..length]);
        if this.eq_ignore_ascii_case(name) {
            found.push(entry.th32ProcessID);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(list.0, &mut entry) };
    }
    found
}
