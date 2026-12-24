//! A small log file for finding out later what went wrong. Nothing in it leaves the PC.

use std::cell::Cell;
use std::fmt::Arguments;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 512 * 1024;

static LOG: Mutex<Option<File>> = Mutex::new(None);

thread_local! {
    static MARK: Cell<&'static str> = const { Cell::new("") };
}

/// Starts logging to `blackbox.log` in this folder, crashes included.
pub fn open(folder: &Path) {
    let path = folder.join("blackbox.log");
    if path.metadata().is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = std::fs::rename(&path, folder.join("blackbox.old.log"));
    }
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(&path) {
        *lock() = Some(file);
    }
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write(format_args!("panic: {info}"));
        default(info);
    }));
}

pub fn write(message: Arguments) {
    if let Some(file) = lock().as_mut() {
        let (now, mark) = (timestamp(SystemTime::now()), MARK.get());
        let _ = writeln!(file, "{now} {mark}{message}");
    }
}

/// Puts this in front of everything that the current thread writes from now on.
pub fn mark(text: &'static str) {
    MARK.set(text);
}

fn lock() -> std::sync::MutexGuard<'static, Option<File>> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::logfile::write(format_args!($($arg)*)) };
}

/// UTC in ISO 8601.
fn timestamp(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Days since the epoch to a calendar date, counting years from March.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (rest / 3_600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn timestamps_are_calendar_dates() {
        let at = |s| timestamp(UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(at(1_798_761_599), "2026-12-31T23:59:59Z");
    }
}
