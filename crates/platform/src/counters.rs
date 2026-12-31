//! What the programs on this PC have used so far, all from one question to Windows.
//!
//! It is the list that Task Manager shows. No program is opened or asked for it, and that goes for
//! the game too: the app knows it by its name in this list and in no other way.

use crate::link;
use lagsight_core::pc::{Counters, Program};
use std::ffi::c_void;
use std::sync::Mutex;
use windows_sys::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessInformation,
};
use windows_sys::Win32::Foundation::{
    FILETIME, STATUS_INFO_LENGTH_MISMATCH, STATUS_SUCCESS, UNICODE_STRING,
};
use windows_sys::Win32::System::Threading::GetSystemTimes;

/// The start of each entry in the list. The threads of the program follow it.
#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    next: u32,
    threads: u32,
    private_working_set: i64,
    hard_faults: u32,
    most_threads: u32,
    cycles: u64,
    created: i64,
    user_time: i64,
    kernel_time: i64,
    name: UNICODE_STRING,
    priority: i32,
    id: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    peak_virtual: usize,
    virtual_size: usize,
    page_faults: u32,
    memory: [usize; 9],
    reads: i64,
    writes: i64,
    others: i64,
    read_bytes: i64,
    written_bytes: i64,
    /// Bytes that moved in any other way. That is how sockets are served.
    other_bytes: i64,
}

/// The list is long, so its memory is used again.
#[derive(Debug, Default)]
pub struct Reader(Mutex<Vec<u64>>);

impl Reader {
    pub fn read(&self) -> Option<Counters> {
        let (time, idle) = processors()?;
        let traffic = link::traffic().unwrap_or_default();
        let mut buffer = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Some(Counters {
            time,
            idle,
            adapter: traffic.adapter,
            received: traffic.received,
            sent: traffic.sent,
            programs: programs(&mut buffer)?,
        })
    }
}

/// How long all processors together have run, and how much of that they had nothing to do.
fn processors() -> Option<(u64, u64)> {
    let mut times = [FILETIME::default(); 3];
    let [idle, kernel, user] = &mut times;
    // SAFETY: all three pointers are valid.
    if unsafe { GetSystemTimes(idle, kernel, user) } == 0 {
        return None;
    }
    let [idle, kernel, user] =
        times.map(|t| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime));
    // The time in the kernel includes the idle time.
    Some((kernel + user, idle))
}

fn programs(buffer: &mut Vec<u64>) -> Option<Vec<Program>> {
    loop {
        let size = buffer.len() * size_of::<u64>();
        let mut needed = 0;
        // SAFETY: the buffer is as long as stated, and aligned for the entries.
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessInformation,
                buffer.as_mut_ptr().cast::<c_void>(),
                size as u32,
                &mut needed,
            )
        };
        match status {
            STATUS_SUCCESS => break,
            // New programs may start before the next try.
            STATUS_INFO_LENGTH_MISMATCH if size < 64 << 20 => {
                buffer.resize((needed as usize + (64 << 10)) / size_of::<u64>(), 0);
            }
            _ => return None,
        }
    }

    // SAFETY: the list lies in the buffer, all of which has a value.
    let list = unsafe {
        std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), size_of_val(&buffer[..]))
    };
    listed(list)
}

/// Reads the chain of entries. Nothing outside of the list is looked at, whatever stands in it.
fn listed(list: &[u8]) -> Option<Vec<Program>> {
    let mut programs = Vec::new();
    let mut at = 0;
    loop {
        let entry = list.get(at..)?.get(..size_of::<Entry>())?;
        // SAFETY: there are enough bytes, and an entry consists of plain numbers and an address.
        let entry = unsafe { entry.as_ptr().cast::<Entry>().read_unaligned() };
        // The first entry is not a program but the time without work.
        if entry.id != 0 {
            programs.push(Program {
                id: entry.id as u32,
                name: name(list, &entry.name).unwrap_or_default(),
                time: (entry.user_time + entry.kernel_time) as u64,
                moved: entry.other_bytes as u64,
            });
        }
        if entry.next == 0 {
            return Some(programs);
        }
        at += entry.next as usize;
    }
}

/// The names lie in the same list, behind the entries.
fn name(list: &[u8], name: &UNICODE_STRING) -> Option<String> {
    let start = (name.Buffer as usize).checked_sub(list.as_ptr() as usize)?;
    let letters = list.get(start..)?.get(..usize::from(name.Length))?;
    let (letters, _) = letters.as_chunks::<2>();
    let letters = letters.iter().map(|two| u16::from_le_bytes(*two));
    Some(
        char::decode_utf16(letters)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_laid_out_as_windows_does() {
        assert_eq!(std::mem::offset_of!(Entry, name), 56);
        assert_eq!(std::mem::offset_of!(Entry, id), 80);
        assert_eq!(std::mem::offset_of!(Entry, reads), 208);
        assert_eq!(size_of::<Entry>(), 256);
    }

    #[test]
    fn this_program_is_in_the_list() {
        let mut buffer = Vec::new();
        let programs = programs(&mut buffer).unwrap();
        let own = programs.iter().find(|p| p.id == std::process::id());
        let path = std::env::current_exe().unwrap();
        assert_eq!(
            own.unwrap().name,
            path.file_name().unwrap().to_str().unwrap()
        );
    }

    #[test]
    fn a_damaged_list_is_not_followed_out_of_its_bounds() {
        const SIZE: usize = size_of::<Entry>();
        let mut list = vec![0_u8; 2 * SIZE];
        let put = |list: &mut Vec<u8>, at: usize, bytes: &[u8]| {
            list[at..at + bytes.len()].copy_from_slice(bytes);
        };
        put(&mut list, 80, &7_usize.to_ne_bytes());
        put(&mut list, 56, &8_u16.to_ne_bytes());
        // The name would begin before the list, or end behind it.
        let start = list.as_ptr() as usize;
        for name in [0, 1, start - 2, start + 2 * SIZE - 6, usize::MAX] {
            put(&mut list, 64, &name.to_ne_bytes());
            assert_eq!(listed(&list).unwrap()[0].name, "");
        }
        // So would the next entry.
        for next in [SIZE as u32 + 1, u32::MAX] {
            put(&mut list, 0, &next.to_ne_bytes());
            assert!(listed(&list).is_none());
        }
        assert!(listed(&[]).is_none());
    }
}
