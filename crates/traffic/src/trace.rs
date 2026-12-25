//! Has Windows report its notes about network traffic as soon as it takes them.
//!
//! This is Event Tracing for Windows, on which its own Resource Monitor is built too. It touches
//! neither the game nor its packets: they are on their way before anybody hears of them.

use blackbox_traffic::note::{self, Note, KINDS};
use blackbox_traffic::win::{check_code, last_error, wide, Result};
use std::ptr::{null, null_mut};
use std::thread::JoinHandle;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Diagnostics::Etw::{
    CloseTrace, ControlTraceW, EnableTraceEx2, OpenTraceW, ProcessTrace, StartTraceW,
    CONTROLTRACE_HANDLE, ENABLE_TRACE_PARAMETERS, ENABLE_TRACE_PARAMETERS_VERSION_2,
    EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_FILTER_DESCRIPTOR, EVENT_FILTER_TYPE_EVENT_ID,
    EVENT_RECORD, EVENT_TRACE_CONTROL, EVENT_TRACE_CONTROL_FLUSH, EVENT_TRACE_CONTROL_STOP,
    EVENT_TRACE_LOGFILEW, EVENT_TRACE_LOGFILEW_0, EVENT_TRACE_LOGFILEW_1, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, PROCESSTRACE_HANDLE, PROCESS_TRACE_MODE_EVENT_RECORD,
    PROCESS_TRACE_MODE_RAW_TIMESTAMP, PROCESS_TRACE_MODE_REAL_TIME, TRACE_LEVEL_INFORMATION,
    WNODE_FLAG_TRACED_GUID,
};

/// There can only be one session with this name.
const SESSION: &str = blackbox_traffic::SERVICE;
/// Microsoft-Windows-Kernel-Network, the part of Windows that takes these notes.
const NETWORK: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
/// Dates by the performance counter.
const BY_COUNTER: u32 = 1;
const NO_TRACE: u64 = u64::MAX;

/// Called with the date of each note, on a thread of its own and in the order of the dates.
pub type Listener = Box<dyn FnMut(u64, Note) + Send>;

/// Windows reports for as long as this exists.
pub struct Session {
    handle: CONTROLTRACE_HANDLE,
    reader: Option<Reader>,
}

struct Reader {
    trace: PROCESSTRACE_HANDLE,
    /// Only the end takes it out.
    thread: Option<JoinHandle<()>>,
    listener: *mut Listener,
}

/// The settings of a session, and room for its name behind them.
#[repr(C)]
struct Properties {
    settings: EVENT_TRACE_PROPERTIES,
    name: [u16; 64],
}

impl Properties {
    fn new() -> Properties {
        let processors = std::thread::available_parallelism().map_or(8, |n| n.get() as u32);
        let mut settings = EVENT_TRACE_PROPERTIES {
            // In kilobytes. Every processor fills buffers of its own.
            BufferSize: 16,
            MinimumBuffers: 2 * processors,
            MaximumBuffers: 2 * processors + 64,
            LogFileMode: EVENT_TRACE_REAL_TIME_MODE,
            LoggerNameOffset: std::mem::offset_of!(Properties, name) as u32,
            ..Default::default()
        };
        settings.Wnode.BufferSize = size_of::<Properties>() as u32;
        settings.Wnode.ClientContext = BY_COUNTER;
        settings.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        Properties {
            settings,
            name: [0; 64],
        }
    }
}

/// Does something with a session, which is given by its handle or by its name, and returns how it
/// stands.
fn control(
    session: std::result::Result<CONTROLTRACE_HANDLE, &str>,
    what: EVENT_TRACE_CONTROL,
) -> Result<EVENT_TRACE_PROPERTIES> {
    let mut properties = Properties::new();
    let (handle, name) = match session {
        Ok(handle) => (handle, None),
        Err(name) => (CONTROLTRACE_HANDLE::default(), Some(wide(name))),
    };
    let name = name.as_ref().map_or(null(), |name| name.as_ptr());
    // SAFETY: the name ends with a zero, and the properties tell how large they are.
    check_code(unsafe { ControlTraceW(handle, name, &mut properties.settings, what) })?;
    Ok(properties.settings)
}

impl Session {
    pub fn start(listener: Listener) -> Result<Session> {
        // A crash may have left one behind.
        let _ = control(Err(SESSION), EVENT_TRACE_CONTROL_STOP);
        let mut properties = Properties::new();
        let mut handle = CONTROLTRACE_HANDLE::default();
        let name = wide(SESSION);
        // SAFETY: as in `control`.
        check_code(unsafe { StartTraceW(&mut handle, name.as_ptr(), &mut properties.settings) })?;
        // From here on, dropping it ends it.
        let mut session = Session {
            handle,
            reader: None,
        };
        session.ask()?;
        session.reader = Some(Reader::start(listener)?);
        Ok(session)
    }

    /// Asks for the notes that matter and for no others.
    fn ask(&self) -> Result<()> {
        #[repr(C)]
        struct Wanted {
            only_these: u8,
            reserved: u8,
            count: u16,
            kinds: [u16; KINDS.len()],
        }
        let wanted = Wanted {
            only_these: 1,
            reserved: 0,
            count: KINDS.len() as u16,
            kinds: KINDS,
        };
        let mut filter = EVENT_FILTER_DESCRIPTOR {
            Ptr: (&raw const wanted) as u64,
            Size: size_of::<Wanted>() as u32,
            Type: EVENT_FILTER_TYPE_EVENT_ID,
        };
        let parameters = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableFilterDesc: &mut filter,
            FilterDescCount: 1,
            ..Default::default()
        };
        // SAFETY: the parameters and everything they point to live until the call returns.
        check_code(unsafe {
            EnableTraceEx2(
                self.handle,
                &NETWORK,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                TRACE_LEVEL_INFORMATION as u8,
                0,
                0,
                0,
                &parameters,
            )
        })
    }

    /// Windows collects its notes and hands them over once a second. This has it begin with that
    /// now, and returns how many it had to drop so far.
    pub fn hurry(&self) -> Result<u32> {
        control(Ok(self.handle), EVENT_TRACE_CONTROL_FLUSH)
            .map(|now| now.EventsLost + now.RealTimeBuffersLost)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = control(Ok(self.handle), EVENT_TRACE_CONTROL_STOP);
        // The reader comes to its end by itself now.
        self.reader = None;
    }
}

impl Reader {
    fn start(listener: Listener) -> Result<Reader> {
        let mut name = wide(SESSION);
        let listener = Box::into_raw(Box::new(listener));
        let mut source = EVENT_TRACE_LOGFILEW {
            LoggerName: name.as_mut_ptr(),
            Anonymous1: EVENT_TRACE_LOGFILEW_0 {
                ProcessTraceMode: PROCESS_TRACE_MODE_REAL_TIME
                    | PROCESS_TRACE_MODE_EVENT_RECORD
                    | PROCESS_TRACE_MODE_RAW_TIMESTAMP,
            },
            Anonymous2: EVENT_TRACE_LOGFILEW_1 {
                EventRecordCallback: Some(heard),
            },
            Context: listener.cast(),
            ..Default::default()
        };
        // SAFETY: the source is complete, and the name ends with a zero.
        let trace = unsafe { OpenTraceW(&mut source) };
        if trace.Value == NO_TRACE {
            let error = last_error();
            // SAFETY: nobody else knows this pointer, because opening failed.
            drop(unsafe { Box::from_raw(listener) });
            return Err(error);
        }
        let thread = std::thread::spawn(move || {
            // SAFETY: the trace is open. This returns when the session has ended.
            unsafe { ProcessTrace(&trace, 1, null_mut(), null_mut()) };
        });
        Ok(Reader {
            trace,
            thread: Some(thread),
            listener,
        })
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: the trace is open, and only this closes it.
        unsafe { CloseTrace(self.trace) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // SAFETY: the pointer comes from `start`, and the thread that used it has ended.
        drop(unsafe { Box::from_raw(self.listener) });
    }
}

unsafe extern "system" fn heard(record: *mut EVENT_RECORD) {
    // SAFETY: Windows passes a valid record, and `Reader::start` the listener. Only this thread
    // uses the listener, until it ends.
    let (record, listener) = unsafe {
        let record = &*record;
        (record, &mut *record.UserContext.cast::<Listener>())
    };
    if record.UserData.is_null() {
        return;
    }
    // SAFETY: the record tells how long its data is.
    let data = unsafe {
        std::slice::from_raw_parts(record.UserData.cast::<u8>(), record.UserDataLength.into())
    };
    if let Some(note) = note::read(record.EventHeader.EventDescriptor.Id, data) {
        listener(record.EventHeader.TimeStamp as u64, note);
    }
}
