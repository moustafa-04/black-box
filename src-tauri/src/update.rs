//! Tells of a newer version, and installs it if the user wants that. Nothing is downloaded before.

use crate::{system, App};
use lagsight_core::log;
use lagsight_core::schedule::Mode;
use lagsight_core::update::{self, Trouble, Version};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// `false` if the user does not want to be told.
const LOOK: &str = "look_for_updates";
/// The version that the user does not want to hear of again.
const HIDDEN: &str = "hidden_update";

/// The start of the PC is busy enough.
const FIRST: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// After there was no answer.
const AGAIN: Duration = Duration::from_secs(60 * 60);
const PAUSE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Step {
    #[default]
    Idle,
    Loading {
        percent: u8,
    },
    /// The installer takes over in a moment.
    Installing,
    Failed {
        why: Trouble,
    },
}

#[derive(Default)]
struct Known {
    unwanted: bool,
    newer: Option<Version>,
    hidden: Option<Version>,
    step: Step,
}

#[derive(Default)]
pub struct Updates(Mutex<Known>);

/// What the page shows.
#[derive(Serialize)]
pub struct View {
    /// The user wants to be told.
    wanted: bool,
    /// The newer version, if there is one.
    version: Option<String>,
    /// The user does not want to hear of this one again.
    hidden: bool,
    step: Step,
}

/// What came of a search that the user has asked for.
#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    Newer,
    Nothing,
    NoAnswer,
}

impl Updates {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap()
    }

    pub fn view(&self) -> View {
        let known = self.known();
        View {
            wanted: !known.unwanted,
            version: known.newer.map(|v| v.to_string()),
            hidden: known.newer.is_some() && known.newer == known.hidden,
            step: known.step,
        }
    }

    /// The page of the newer version, or the one of all.
    pub fn page(&self) -> String {
        let newer = self.known().newer;
        newer.map_or_else(|| format!("{}/releases", update::SITE), Version::page)
    }
}

impl App {
    pub fn look_for_updates(&self) -> Found {
        match update::newest(&system::Https) {
            Ok(newest) if newest > Version::mine() => {
                let mut known = self.updates.known();
                if known.newer.replace(newest) != Some(newest) {
                    log!("version {newest} is there");
                }
                Found::Newer
            }
            Ok(_) => {
                self.updates.known().newer = None;
                Found::Nothing
            }
            Err(error) => {
                log!("nobody says which version is the newest: {error}");
                Found::NoAnswer
            }
        }
    }

    pub fn want_updates(&self, wanted: bool) {
        self.updates.known().unwanted = !wanted;
        self.keep_setting(LOOK, wanted.to_string());
    }

    pub fn hide_update(&self) {
        let mut known = self.updates.known();
        known.hidden = known.newer;
        known.step = Step::Idle;
        let hidden = known.hidden;
        drop(known);
        if let Some(version) = hidden {
            self.keep_setting(HIDDEN, version.to_string());
        }
    }

    fn keep_setting(&self, name: &'static str, value: String) {
        self.real.query(move |store| {
            if let Err(error) = store.set_setting(name, &value) {
                log!("{name} could not be saved: {error}");
            }
        });
    }

    fn plays(&self) -> bool {
        let status = self.real.status();
        status.is_some_and(|s| s.game.is_some() || s.snapshot.mode == Mode::Match)
    }

    fn updates_folder(&self) -> PathBuf {
        self.folder.join("updates")
    }

    /// Gets the newer version and starts its installer. Returns whether the app has to make room.
    pub fn update(&self) -> bool {
        // A download during a match would be the very lag that this app is after.
        if self.plays() {
            return false;
        }
        let version = {
            let mut known = self.updates.known();
            let Some(newer) = known.newer else {
                return false;
            };
            if matches!(known.step, Step::Loading { .. } | Step::Installing) {
                return false;
            }
            known.step = Step::Loading { percent: 0 };
            newer
        };
        log!("version {version} is wanted");
        let step = |step| self.updates.known().step = step;
        let done = update::download(&system::Https, version, &mut |percent| {
            step(Step::Loading { percent });
        })
        .and_then(|installer| {
            step(Step::Installing);
            let started = start(&self.updates_folder(), version, &installer);
            started.map_err(|error| (Trouble::Refused, error.to_string()))
        });
        match done {
            Ok(()) => {
                log!("its installer takes over");
                true
            }
            Err((why, error)) => {
                log!("it was not installed: {error}");
                step(Step::Failed { why });
                false
            }
        }
    }
}

fn start(folder: &Path, version: Version, installer: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let file = folder.join(version.installer());
    std::fs::write(&file, installer)?;
    system::install(&file)
}

/// Looks once a day, unless the user does not want that.
pub fn follow(handle: AppHandle) {
    let work = move || {
        let app = handle.state::<App>();
        // The installer of the version that runs now has done its work.
        let _ = std::fs::remove_dir_all(app.updates_folder());
        let stored = app
            .real
            .query(|store| Some((store.setting(LOOK).ok()?, store.setting(HIDDEN).ok()?)));
        if let Some((look, hidden)) = stored.flatten() {
            let mut known = app.updates.known();
            known.unwanted = look.as_deref() == Some("false");
            known.hidden = hidden.and_then(|text| Version::parse(&text));
        }
        let mut next = Instant::now() + FIRST;
        loop {
            std::thread::sleep(PAUSE);
            if Instant::now() < next || app.updates.known().unwanted || app.plays() {
                continue;
            }
            next = Instant::now()
                + match app.look_for_updates() {
                    Found::NoAnswer => AGAIN,
                    _ => DAY,
                };
        }
    };
    let started = std::thread::Builder::new().name("updates".into());
    if let Err(error) = started.spawn(work) {
        log!("nobody looks for updates: {error}");
    }
}
