//! The window around the monitor. Everything it knows, it asks the monitor.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use blackbox_core::model::{Role, Target};
use blackbox_core::route::{self, Hop};
use blackbox_core::runner::{Monitor, Status};
use blackbox_core::schedule::Mode;
use blackbox_core::text_ar::{self, EventRow};
use blackbox_core::{log, logfile, report};
use serde::Deserialize;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager, RunEvent, State, WebviewWindowBuilder};

const EVENTS: u32 = 100;
/// Show the window even if the page never says that it is ready.
const SHOW_ANYWAY: Duration = Duration::from_secs(4);

struct App {
    monitor: Monitor,
    folder: PathBuf,
    started: Instant,
}

/// What the user says about one hop of the route.
#[derive(Deserialize)]
struct Choice {
    ttl: Option<u8>,
    address: Ipv4Addr,
    role: Role,
    name: String,
}

#[tauri::command(async)]
fn status(app: State<App>) -> Option<Status> {
    app.monitor.status()
}

#[tauri::command(async)]
fn events(app: State<App>) -> Vec<EventRow> {
    match app.monitor.query(|store| text_ar::events(store, EVENTS)) {
        Some(Ok(rows)) => rows,
        Some(Err(error)) => {
            log!("the events cannot be read: {error}");
            Vec::new()
        }
        None => Vec::new(),
    }
}

#[tauri::command(async)]
fn save_route(app: State<App>, choices: Vec<Choice>) {
    let hops = app
        .monitor
        .status()
        .and_then(|s| s.route)
        .map_or_else(Vec::new, |r| r.hops);
    let mut targets: Vec<Target> = choices
        .into_iter()
        .filter(|c| c.role.is_chain())
        .filter_map(|choice| {
            let seen = hops.iter().find(|h| Some(h.ttl) == choice.ttl).cloned();
            let hop = seen.unwrap_or(Hop {
                ttl: 0,
                address: Some(choice.address),
                rtt_us: None,
                answers_ping: true,
            });
            let mut target = route::target(&hop, choice.role)?;
            if !choice.name.trim().is_empty() {
                target.name = choice.name.trim().to_owned();
            }
            Some(target)
        })
        .collect();
    targets.extend(route::comparison_servers());
    app.monitor.save_route(targets);
}

#[tauri::command(async)]
fn trace(app: State<App>) {
    app.monitor.trace();
}

/// Whether a device answers, for one that does not show up on the route by itself.
#[tauri::command(async)]
fn answers(app: State<App>, address: Ipv4Addr) -> bool {
    app.monitor.answers(address)
}

#[tauri::command(async)]
fn set_match_mode(app: State<App>, on: bool) {
    app.monitor
        .set_mode(if on { Mode::Match } else { Mode::Normal });
}

#[tauri::command(async)]
fn debug_report(app: State<App>) -> String {
    let about = format!(
        "blackbox {} on {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    report::write(&app.monitor, &app.folder, &about)
}

/// The page has drawn its first picture.
#[tauri::command]
fn ready(handle: AppHandle, app: State<App>) {
    log!("window ready after {:?}", app.started.elapsed());
    show(&handle);
}

/// Opened by hand and not by Tauri, because the page asks for the monitor right away.
fn open_window(handle: &AppHandle) -> tauri::Result<()> {
    let config = &handle.config().app.windows[0];
    WebviewWindowBuilder::from_config(handle, config)?.build()?;
    let handle = handle.clone();
    std::thread::spawn(move || {
        std::thread::sleep(SHOW_ANYWAY);
        let hidden = handle
            .get_webview_window("main")
            .is_some_and(|w| w.is_visible().is_ok_and(|visible| !visible));
        if hidden {
            log!("the page is late, showing the window anyway");
            show(&handle);
        }
    });
    Ok(())
}

fn show(handle: &AppHandle) {
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg(windows)]
fn monitor(folder: &std::path::Path) -> Monitor {
    Monitor::start(folder, blackbox_platform::Windows::new)
}

/// Elsewhere there is nothing to measure with, so the pretend network stands in.
#[cfg(not(windows))]
fn monitor(folder: &std::path::Path) -> Monitor {
    Monitor::start(folder, |events| blackbox_core::sim::Pretend::new(1, events))
}

fn main() {
    let started = Instant::now();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|handle, _, _| {
            show(handle);
        }))
        .setup(move |app| {
            let folder = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&folder)?;
            logfile::open(&folder);
            app.manage(App {
                monitor: monitor(&folder),
                folder,
                started,
            });
            open_window(app.handle())?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            status,
            events,
            save_route,
            trace,
            answers,
            set_match_mode,
            debug_report,
            ready
        ])
        .build(tauri::generate_context!())
        .expect("the window can be created")
        .run(|handle, event| {
            if let RunEvent::Exit = event {
                if let Some(app) = handle.try_state::<App>() {
                    app.monitor.stop();
                }
            }
        });
}
