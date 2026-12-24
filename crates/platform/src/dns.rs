//! Name lookups that really go out to the DNS server.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use windows_sys::Win32::Foundation::{DNS_ERROR_RCODE_NAME_ERROR, DNS_INFO_NO_RECORDS, NO_ERROR};
use windows_sys::Win32::NetworkManagement::Dns::{
    DnsFree, DnsFreeRecordList, DnsQuery_W, DNS_QUERY_BYPASS_CACHE, DNS_QUERY_NO_HOSTS_FILE,
    DNS_TYPE_A,
};

/// Taking turns means that two failures in a row cannot be the fault of a single name.
const NAMES: [&str; 4] = [
    "www.google.com",
    "www.cloudflare.com",
    "www.microsoft.com",
    "www.wikipedia.org",
];

/// How long the lookup took in microseconds, or `None` when no server answered.
pub fn resolve() -> Option<u32> {
    static TURN: AtomicUsize = AtomicUsize::new(0);
    let name = NAMES[TURN.fetch_add(1, Ordering::Relaxed) % NAMES.len()];
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut records = null_mut();
    let started = Instant::now();
    // SAFETY: the name ends with a zero, and the result pointer is valid.
    let status = unsafe {
        DnsQuery_W(
            name.as_ptr(),
            DNS_TYPE_A,
            DNS_QUERY_BYPASS_CACHE | DNS_QUERY_NO_HOSTS_FILE,
            null_mut(),
            &mut records,
            null_mut(),
        )
    };
    let took = started.elapsed();
    if !records.is_null() {
        // SAFETY: the list came from DnsQuery_W and is freed once.
        unsafe { DnsFree(records.cast(), DnsFreeRecordList) };
    }
    // "No such name" is an answer too: the server works.
    let answered = status == NO_ERROR
        || status == DNS_ERROR_RCODE_NAME_ERROR
        || status == DNS_INFO_NO_RECORDS as u32;
    answered.then(|| u32::try_from(took.as_micros()).unwrap_or(u32::MAX))
}
