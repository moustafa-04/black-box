//! Starting together with Windows, for this user only and without administrator rights.

use std::ffi::c_void;
use std::io;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_ANY,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Windows keeps the switches of its own list of startup apps.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// Whether Windows will start the entry with this name.
pub fn is_on(name: &str) -> bool {
    // An odd first byte means that the user switched it off in the Task Manager or the settings.
    let refused = first_byte(APPROVED, name).is_some_and(|b| b & 1 == 1);
    first_byte(RUN, name).is_some() && !refused
}

/// Starts this command from now on, or nothing.
pub fn set(name: &str, command: Option<&str>) -> io::Result<()> {
    let Some(command) = command else {
        return delete(RUN, name);
    };
    let (key, value, data) = (wide(RUN), wide(name), wide(command));
    // SAFETY: the texts end with a zero, and the length covers the data with its zero.
    check(unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            REG_SZ,
            data.as_ptr().cast::<c_void>(),
            size_of_val(&data[..]) as u32,
        )
    })?;
    // Whoever switches it on here means it, whatever was switched off elsewhere before.
    delete(APPROVED, name)
}

fn first_byte(key: &str, name: &str) -> Option<u8> {
    let (key, name) = (wide(key), wide(name));
    let mut data = [0u8; 2048];
    let mut size = data.len() as u32;
    // SAFETY: `size` is the size of the buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_ANY,
            null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS && size > 0).then_some(data[0])
}

fn delete(key: &str, name: &str) -> io::Result<()> {
    let (key, name) = (wide(key), wide(name));
    // SAFETY: both texts end with a zero.
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        status => check(status),
    }
}

fn check(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_can_be_switched_on_and_off() {
        let name = "الصندوق الأسود (تجربة)";
        assert!(!is_on(name));
        set(name, Some(r#""C:\app\blackbox.exe" --background"#)).unwrap();
        assert!(is_on(name));

        // What the Task Manager writes when somebody switches the entry off there.
        let (key, value) = (wide(APPROVED), wide(name));
        let off = [3u8, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
        // SAFETY: the length is that of the data.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                windows_sys::Win32::System::Registry::REG_BINARY,
                off.as_ptr().cast(),
                off.len() as u32,
            )
        };
        check(status).unwrap();
        assert!(!is_on(name));
        set(name, Some("blackbox.exe")).unwrap();
        assert!(is_on(name));

        set(name, None).unwrap();
        set(name, None).unwrap();
        assert!(!is_on(name));
    }
}
