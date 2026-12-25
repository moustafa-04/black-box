//! Opening and closing the window. It is destroyed when it is closed, and the browser engine
//! behind it with it, so that nothing but the measurements stays in memory.

use crate::system::name;
use crate::App;
use blackbox_core::log;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalSize, Webview, WebviewWindow, WebviewWindowBuilder,
};

const MAIN: &str = "main";

/// Where the window was and how large, in units that do not depend on the screen's scale.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    maximized: bool,
}

/// Opens the window or brings it to the front. Must not run inside an event of the main thread,
/// because WebView2 needs that thread while it starts.
pub fn show(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        // One that is being closed right now still has to go first.
        for _ in 0..20 {
            if let Some(window) = handle.get_webview_window(MAIN) {
                let _ = window.unminimize();
                let _ = window.set_focus();
                return;
            }
            match open(&handle) {
                Ok(()) => return,
                Err(error) => log!("the window does not open: {error}"),
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

/// Opened by hand and not by Tauri, because the page asks for the monitor right away. The window
/// appears at once, in the color of the page, and the page follows when the browser has started.
pub fn open(handle: &AppHandle) -> tauri::Result<()> {
    let app = handle.state::<App>();
    *app.opened.lock().unwrap() = Instant::now();
    app.page_ready.store(false, Ordering::Relaxed);
    app.minimized.store(false, Ordering::Relaxed);
    let bounds = (*app.bounds.lock().unwrap()).filter(|b| is_visible(handle, b));
    let mut config = handle.config().app.windows[0].clone();
    // It would win over the position.
    config.center = bounds.is_none();
    let mut builder = WebviewWindowBuilder::from_config(handle, &config)?;
    if let Some(bounds) = bounds {
        builder = builder
            .position(bounds.x, bounds.y)
            .inner_size(bounds.width, bounds.height)
            .maximized(bounds.maximized);
    }
    let window = builder.title(name()).build()?;
    #[cfg(windows)]
    {
        // The same as `backgroundColor` in tauri.conf.json.
        crate::system::color_title_bar(window.hwnd()?.0, [0x0d, 0x10, 0x13]);
    }
    let _ = window.set_focus();
    Ok(())
}

/// The screen it was on may have been unplugged since.
fn is_visible(handle: &AppHandle, bounds: &Bounds) -> bool {
    let (x, y) = (bounds.x + bounds.width / 2.0, bounds.y + 10.0);
    handle.available_monitors().is_ok_and(|all| {
        all.iter().any(|screen| {
            let position = screen.position().to_logical::<f64>(screen.scale_factor());
            let size = screen.size().to_logical::<f64>(screen.scale_factor());
            (position.x..position.x + size.width).contains(&x)
                && (position.y..position.y + size.height).contains(&y)
        })
    })
}

/// The user wants to close the window. The first time, the page explains that the measurements go
/// on. Returns whether the window has to stay open for that.
pub fn on_close(handle: &AppHandle) -> bool {
    let Some((app, window)) = handle.try_state::<App>().zip(main(handle)) else {
        return false;
    };
    let ready = app.page_ready.load(Ordering::Relaxed);
    // Whoever insists by closing it once more gets it closed.
    let explain = ready && !app.close_explained.swap(true, Ordering::Relaxed);
    if explain && window.emit("closing", ()).is_ok() {
        return true;
    }
    *app.bounds.lock().unwrap() = bounds_of(&window).ok();
    // Nobody could fix it in its place any more.
    app.play.choices().moving = false;
    false
}

fn bounds_of(window: &WebviewWindow) -> tauri::Result<Bounds> {
    let scale = window.scale_factor()?;
    let position = window.outer_position()?.to_logical(scale);
    let size = window.inner_size()?.to_logical(scale);
    Ok(Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
        maximized: window.is_maximized()?,
    })
}

pub fn close(handle: &AppHandle) {
    if let Some(window) = main(handle) {
        let _ = window.close();
    }
}

fn main(handle: &AppHandle) -> Option<WebviewWindow> {
    handle.get_webview_window(MAIN)
}

/// Windows keeps a minimized page running as if somebody looked at it. Hidden, it stops asking for
/// numbers and drawing them, and starts again by itself when the window returns.
pub fn on_resize(handle: &AppHandle, size: PhysicalSize<u32>) {
    let minimized = size.width == 0 && size.height == 0;
    let Some((app, window)) = handle.try_state::<App>().zip(main(handle)) else {
        return;
    };
    if app.minimized.swap(minimized, Ordering::Relaxed) == minimized {
        return;
    }
    let page: &Webview = window.as_ref();
    let _ = if minimized {
        page.hide()
    } else {
        // Hiding took the keyboard away from the page.
        page.show().and_then(|()| page.set_focus())
    };
}
