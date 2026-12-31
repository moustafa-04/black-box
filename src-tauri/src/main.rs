//! The window and the icon around the monitor. Everything they know, they ask the monitor.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod play;
mod system;
mod tray;
mod update;
mod window;

use lagsight_core::language::{self, Language};
use lagsight_core::line::{self, Line};
use lagsight_core::runner::{Monitor, Storage};
use lagsight_core::simulation::Simulation;
use lagsight_core::{log, logfile, store};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{Manager, RunEvent, WindowEvent};

const CLOSE_EXPLAINED: &str = "close_explained";
const LANGUAGE: &str = "language";

struct App {
    real: Arc<Monitor>,
    /// While there is one, the window and the icon show it instead of the real thing.
    simulation: Mutex<Option<Arc<Simulation>>>,
    folder: PathBuf,
    opened: Mutex<Instant>,
    page_ready: AtomicBool,
    minimized: AtomicBool,
    /// The user knows that closing the window does not end the measurements.
    close_explained: AtomicBool,
    bounds: Mutex<Option<window::Bounds>>,
    play: play::Play,
    updates: update::Updates,
}

impl App {
    fn simulation(&self) -> Option<Arc<Simulation>> {
        self.simulation.lock().unwrap().clone()
    }

    /// The monitor that the window and the icon show.
    fn shown(&self) -> Arc<Monitor> {
        self.simulation()
            .map_or_else(|| self.real.clone(), |s| s.monitor())
    }

    /// The simulation, which starts now if it is not running yet.
    fn simulate(&self) -> Arc<Simulation> {
        let start = || {
            log!("simulation starts");
            let stations = self.real.status().map(|s| s.snapshot.stations);
            let route: Vec<_> = stations
                .into_iter()
                .flatten()
                .map(|station| station.target)
                .collect();
            Arc::new(Simulation::start(&route))
        };
        let mut running = self.simulation.lock().unwrap();
        running.get_or_insert_with(start).clone()
    }

    fn end_simulation(&self) {
        // Taken out first, so that nobody waits for the lock while it stops.
        let ended = self.simulation.lock().unwrap().take();
        if ended.is_some() {
            log!("simulation ends");
        }
    }

    /// Finds out in which language to speak. Whoever has used the app since before it knew English
    /// keeps the Arabic one.
    fn find_language(&self, new_here: bool) {
        let first = if new_here {
            system::language()
        } else {
            Language::Arabic
        };
        let chosen = self.real.query(move |store| {
            let stored = store.setting(LANGUAGE)?;
            let stored = stored.and_then(|text| serde_json::from_str(&text).ok());
            if stored.is_none() {
                store.set_setting(LANGUAGE, &in_words(first))?;
            }
            store::Result::Ok(stored.unwrap_or(first))
        });
        if let Some(Err(error)) = &chosen {
            log!("the language cannot be read: {error}");
        }
        language::set(chosen.and_then(Result::ok).unwrap_or(first));
        log!("language: {:?}", language::current());
    }

    /// What the user has said about the connection.
    fn find_line(&self) {
        let stored = self.real.query(|store| store.local_setting(line::SETTING));
        let stored = stored.and_then(Result::ok).flatten();
        line::set(stored.map_or(Line::Unknown, |text| line::parse(&text)));
        log!("line: {:?}", line::current());
    }

    fn choose_line(&self, line: Line) {
        line::set(line);
        self.real.query(move |store| {
            if let Err(error) = store.set_local_setting(line::SETTING, &line::in_words(line)) {
                log!("the kind of line could not be saved: {error}");
            }
        });
    }

    fn speak(&self, wanted: Language) {
        language::set(wanted);
        self.real.query(move |store| {
            if let Err(error) = store.set_setting(LANGUAGE, &in_words(wanted)) {
                log!("the language could not be saved: {error}");
            }
        });
    }

    fn remember_close_explained(&self) {
        self.close_explained.store(true, Ordering::Relaxed);
        self.real.query(|store| {
            if let Err(error) = store.set_setting(CLOSE_EXPLAINED, "1") {
                log!("could not remember that closing was explained: {error}");
            }
        });
    }

    /// Reads what the user has chosen before. Does not keep the window waiting for it.
    fn recall(handle: tauri::AppHandle) {
        std::thread::spawn(move || {
            let app = handle.state::<App>();
            let known = app.real.query(|store| {
                let explained = store.setting(CLOSE_EXPLAINED)?.is_some();
                store::Result::Ok((explained, play::Choices::load(store)?))
            });
            match known {
                Some(Ok((explained, choices))) => {
                    app.close_explained.store(explained, Ordering::Relaxed);
                    *app.play.choices() = choices;
                }
                Some(Err(error)) => log!("the settings cannot be read: {error}"),
                None => log!("the settings cannot be read"),
            }
        });
    }
}

fn in_words(language: Language) -> String {
    serde_json::to_string(&language).expect("it is a plain value")
}

#[cfg(windows)]
fn monitor(folder: PathBuf) -> Monitor {
    Monitor::start(Storage::Folder(folder), lagsight_platform::Windows::new)
}

/// Elsewhere there is nothing to measure with, so the pretend network stands in.
#[cfg(not(windows))]
fn monitor(folder: PathBuf) -> Monitor {
    Monitor::start(Storage::Folder(folder), |events| {
        lagsight_core::sim::Pretend::new(1, events)
    })
}

fn main() {
    let started = Instant::now();
    let in_background = std::env::args().any(|a| a == system::BACKGROUND);
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|handle, args, _| {
            // Nobody asks for the window when Windows starts the app.
            if !args.iter().any(|a| a == system::BACKGROUND) {
                window::show(handle);
            }
        }))
        .setup(move |app| {
            let folder = app.path().app_local_data_dir()?;
            std::fs::create_dir_all(&folder)?;
            logfile::open(&folder);
            let new_here = !folder.join("lagsight.db").exists();
            app.manage(App {
                real: Arc::new(monitor(folder.clone())),
                simulation: Mutex::default(),
                folder,
                opened: Mutex::new(started),
                page_ready: AtomicBool::new(false),
                minimized: AtomicBool::new(false),
                close_explained: AtomicBool::new(false),
                bounds: Mutex::default(),
                play: play::Play::default(),
                updates: update::Updates::default(),
            });
            app.state::<App>().find_language(new_here);
            app.state::<App>().find_line();
            let ms = started.elapsed().as_millis();
            if in_background {
                log!("starts in the background after {ms} ms");
            } else {
                log!("window opens after {ms} ms");
                window::open(app.handle())?;
            }
            if let Err(error) = tray::create(app.handle()) {
                log!("no icon beside the clock: {error}");
            }
            App::recall(app.handle().clone());
            update::follow(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::about,
            commands::set_language,
            commands::set_line,
            commands::status,
            commands::events,
            commands::timeline,
            commands::look,
            commands::reviews,
            commands::save_route,
            commands::trace,
            commands::answers,
            commands::set_match_mode,
            commands::mark,
            commands::set_overlay,
            commands::set_others,
            commands::move_overlay,
            commands::set_key,
            commands::start_with_windows,
            commands::service,
            commands::set_service,
            commands::simulate,
            commands::set_tour,
            commands::end_simulation,
            commands::open_page,
            commands::open_site,
            commands::look_for_updates,
            commands::want_updates,
            commands::hide_update,
            commands::update,
            commands::debug_report,
            commands::ready,
            commands::close_window,
            commands::quit
        ])
        .build(tauri::generate_context!())
        .expect("the app can be created")
        .run(|handle, event| match event {
            RunEvent::WindowEvent { event, .. } => match event {
                WindowEvent::Resized(size) => window::on_resize(handle, size),
                WindowEvent::CloseRequested { api, .. } if window::on_close(handle) => {
                    api.prevent_close();
                }
                _ => {}
            },
            // The last window is gone, and the measurements go on without it.
            RunEvent::ExitRequested {
                code: None, api, ..
            } => api.prevent_exit(),
            RunEvent::Exit => {
                if let Some(app) = handle.try_state::<App>() {
                    app.end_simulation();
                    app.real.stop();
                }
            }
            _ => {}
        });
}
