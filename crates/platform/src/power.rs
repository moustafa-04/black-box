//! Sleep and wake-up.

use blackbox_core::log;
use blackbox_core::runner::Events;
use std::ffi::c_void;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::NO_ERROR;
use windows_sys::Win32::System::Power::{
    PowerRegisterSuspendResumeNotification, DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND,
};

/// Reports sleep and wake-up for as long as the program runs.
pub fn watch(events: Events) {
    // Windows keeps both pointers, so they are never freed.
    let context: &'static Events = Box::leak(Box::new(events));
    let parameters = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(changed),
        Context: std::ptr::from_ref(context).cast_mut().cast(),
    }));
    let mut registration = null_mut();
    // SAFETY: with DEVICE_NOTIFY_CALLBACK the "handle" is a pointer to these parameters.
    let status = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            std::ptr::from_mut(parameters).cast(),
            &mut registration,
        )
    };
    if status != NO_ERROR {
        // Not fatal: the engine also notices sleep by the jump in time.
        log!("no sleep notifications: error {status}");
    }
}

unsafe extern "system" fn changed(context: *const c_void, what: u32, _: *const c_void) -> u32 {
    // SAFETY: `watch` passed this pointer and never frees it.
    let events = unsafe { &*context.cast::<Events>() };
    match what {
        PBT_APMSUSPEND => events.suspend(),
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => events.resume(),
        _ => {}
    }
    NO_ERROR
}
