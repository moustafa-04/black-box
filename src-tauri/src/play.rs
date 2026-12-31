//! What is only there during play: the small window over the game, and the key that marks a moment
//! of lag. Both live on a thread that exists only while match mode is on.

use crate::App;
use lagsight_core::glance::Watcher;
use lagsight_core::log;
use lagsight_core::runner::{Monitor, Status};
use lagsight_core::schedule::Mode;
use lagsight_core::store::{self, Store};
use lagsight_overlay::key::Key;
use lagsight_overlay::picture::Face;
use lagsight_overlay::spot::Spot;
use lagsight_overlay::when::When;
use lagsight_overlay::{Host, Wishes};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tauri::{AppHandle, Manager};

const WHEN: &str = "overlay";
const SHOWN: &str = "overlay_shown";
const SPOT: &str = "overlay_spot";
const KEY: &str = "lag_key";
const OTHERS: &str = "other_games";

/// What the user wants to have during play.
#[derive(Debug, Clone, Copy, Default)]
pub struct Choices {
    pub when: When,
    /// The last choice with which the small window was there at all, for when it comes back.
    shown: When,
    pub spot: Spot,
    pub key: Key,
    /// The small window and the key are there for games other than Overwatch too. Not unless the
    /// user wants it, because some of these games guard themselves strictly.
    pub others: bool,
    /// The user is about to drag the small window to another place. That is not remembered.
    pub moving: bool,
}

impl Choices {
    pub fn load(store: &Store) -> store::Result<Choices> {
        let mut choices = Choices::default();
        if let Some(when) = store.setting(WHEN)? {
            choices.when = serde_json::from_str(&when).unwrap_or_default();
        }
        choices.shown = choices.when;
        if let Some(shown) = store.setting(SHOWN)? {
            choices.shown = serde_json::from_str(&shown).unwrap_or_default();
        }
        if let Some(spot) = store.setting(SPOT)? {
            choices.spot = serde_json::from_str(&spot).unwrap_or_default();
        }
        if let Some(code) = store.setting(KEY)? {
            choices.key = Key::from_code(&code).unwrap_or_default();
        }
        choices.others = store.setting(OTHERS)?.as_deref() == Some("true");
        Ok(choices)
    }

    fn save(&self, store: &Store) -> store::Result<()> {
        let json = |value: Result<String, _>| value.expect("it consists of plain values");
        store.set_setting(WHEN, &json(serde_json::to_string(&self.when)))?;
        store.set_setting(SHOWN, &json(serde_json::to_string(&self.shown)))?;
        store.set_setting(SPOT, &json(serde_json::to_string(&self.spot)))?;
        store.set_setting(OTHERS, &self.others.to_string())?;
        store.set_setting(KEY, self.key.code())
    }

    pub fn show(&mut self, when: When) {
        self.when = when;
        if when != When::Never {
            self.shown = when;
        }
    }

    /// Hides the small window, or brings it back as it was.
    pub fn toggle(&mut self) {
        self.show(self.when.toggled(self.shown));
    }

    /// Whether anything of this belongs to what is played now.
    pub fn apply(&self, status: &Status) -> bool {
        let playing = status.snapshot.mode == Mode::Match;
        playing && (self.others || status.game.as_ref().is_none_or(|game| game.main))
    }
}

#[derive(Default)]
pub struct Play {
    choices: Mutex<Choices>,
    /// The thread runs.
    on: AtomicBool,
}

impl Play {
    pub fn choices(&self) -> MutexGuard<'_, Choices> {
        self.choices.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl App {
    /// The monitor for whatever is being played, and whether that is only a simulation. A real
    /// game comes first.
    fn played(&self) -> (Arc<Monitor>, bool) {
        let simulation = self.simulation();
        let real_game = || self.real.status().is_some_and(|s| s.game.is_some());
        match simulation {
            Some(simulation) if !real_game() => (simulation.monitor(), true),
            _ => (self.real.clone(), false),
        }
    }

    /// The user felt lag just now.
    pub fn mark(&self) {
        let (monitor, simulated) = self.played();
        let kind = if simulated { "pretended " } else { "" };
        log!("a {kind}moment of lag is marked");
        monitor.mark();
    }

    /// Changes something about the small window or the key, and remembers it.
    pub fn choose(&self, change: impl FnOnce(&mut Choices)) {
        let choices = {
            let mut choices = self.play.choices();
            change(&mut choices);
            *choices
        };
        self.real.query(move |store| {
            if let Err(error) = choices.save(store) {
                log!("the settings for playing could not be saved: {error}");
            }
        });
    }
}

/// Starts the thread if there is something to do for it. Call it about once a second with what the
/// window shows, and whenever the user begins to move the small window.
pub fn keep(handle: &AppHandle, status: Option<&Status>) {
    let app = handle.state::<App>();
    let choices = *app.play.choices();
    let playing = status.is_some_and(|s| choices.apply(s));
    if !playing && !choices.moving || app.play.on.swap(true, Ordering::AcqRel) {
        return;
    }
    let companion = Companion {
        handle: handle.clone(),
        watcher: Watcher::default(),
    };
    let thread = std::thread::Builder::new().name("play".into());
    if let Err(error) = thread.spawn(move || companion.run()) {
        log!("nothing for playing: {error}");
        app.play.on.store(false, Ordering::Release);
    }
}

struct Companion {
    handle: AppHandle,
    watcher: Watcher,
}

impl Companion {
    #[cfg(windows)]
    fn run(self) {
        let handle = self.handle.clone();
        lagsight_overlay::run(self);
        handle
            .state::<App>()
            .play
            .on
            .store(false, Ordering::Release);
    }

    /// The small window exists only on Windows. Elsewhere this at least does the same work.
    #[cfg(not(windows))]
    fn run(mut self) {
        while self.wishes().is_some() {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let app = self.handle.state::<App>();
        app.play.on.store(false, Ordering::Release);
    }
}

impl Host for Companion {
    fn wishes(&mut self) -> Option<Wishes> {
        let app = self.handle.state::<App>();
        let choices = *app.play.choices();
        let (monitor, simulated) = app.played();
        let status = monitor.status()?;
        let playing = choices.apply(&status);
        if !playing && !choices.moving {
            return None;
        }
        let glance = self.watcher.look(&status.snapshot);
        let wanted = match choices.when {
            _ if choices.moving => true,
            When::Always => true,
            When::Trouble => glance.place.is_some(),
            When::Never => false,
        };
        let game = status.game.filter(|_| !simulated);
        Some(Wishes {
            face: wanted.then_some(Face {
                glance,
                simulated,
                loose: choices.moving,
            }),
            spot: choices.spot,
            game: game.map_or(Vec::new(), |game| game.ids),
            key: playing.then_some(choices.key),
        })
    }

    fn pressed(&mut self) {
        self.handle.state::<App>().mark();
    }

    fn moved(&mut self, spot: Spot) {
        self.handle.state::<App>().choose(|c| c.spot = spot);
    }

    fn settled(&mut self) {
        self.handle.state::<App>().play.choices().moving = false;
    }
}
