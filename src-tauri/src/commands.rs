//! Everything the page can ask for.

use crate::play;
use crate::system::{self, Service};
use crate::update::{self, Found};
use crate::{window, App};
use lagsight_core::advice::Page;
use lagsight_core::language::{self, Language};
use lagsight_core::line::Line;
use lagsight_core::look::{self, Look};
use lagsight_core::model::{Role, Target};
use lagsight_core::pc::TITLES;
use lagsight_core::review::{self, Review};
use lagsight_core::route::{self, Hop};
use lagsight_core::runner::Status;
use lagsight_core::schedule::Mode;
use lagsight_core::simulation::{self, Scenario};
use lagsight_core::store::{self, Store};
use lagsight_core::text::{self, EventRow};
use lagsight_core::timeline::{self, Timeline};
use lagsight_core::update::SITE;
use lagsight_core::{log, report};
use lagsight_overlay::key::Key;
use lagsight_overlay::when::When;
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, State, WebviewWindow};

const EVENTS: u32 = 100;
const MATCHES: u32 = 20;

/// What the window shows, and whether it is real.
#[derive(Serialize)]
pub struct View {
    #[serde(flatten)]
    status: Status,
    simulation: Option<simulation::View>,
    play: Playing,
    update: update::View,
}

/// How the user wants to have it during play. It can change without the page: in the menu of the
/// icon, or when a game comes to the front.
#[derive(Serialize)]
pub struct Playing {
    overlay: When,
    /// The name of the key that marks a moment.
    key: String,
    /// The key and the small window are there for every game, not only for Overwatch.
    others: bool,
    /// The small window waits to be dragged to another place.
    moving: bool,
}

#[derive(Serialize)]
pub struct Named {
    id: Scenario,
    name: &'static str,
}

/// What stays the same while the page is open, or only changes when the page asks for it.
#[derive(Serialize)]
pub struct About {
    version: &'static str,
    language: Language,
    starts_with_windows: bool,
    scenarios: Vec<Named>,
    /// The other games that match mode knows.
    games: Vec<&'static str>,
}

/// What the user says about one hop of the route.
#[derive(Deserialize)]
pub struct Choice {
    ttl: Option<u8>,
    address: Ipv4Addr,
    role: Role,
    name: String,
}

#[tauri::command(async)]
pub fn about() -> About {
    About {
        version: env!("CARGO_PKG_VERSION"),
        language: language::current(),
        starts_with_windows: system::starts_with_windows(),
        scenarios: Scenario::ALL
            .into_iter()
            .map(|id| Named {
                id,
                name: text::scenario(id),
            })
            .collect(),
        games: TITLES
            .iter()
            .filter(|title| !title.is_main())
            .map(|title| title.name)
            .collect(),
    }
}

#[tauri::command(async)]
pub fn status(app: State<App>) -> Option<View> {
    let simulation = app.simulation();
    let status = match &simulation {
        Some(simulation) => simulation.monitor().status(),
        None => app.real.status(),
    };
    let choices = *app.play.choices();
    Some(View {
        status: status?,
        simulation: simulation.map(|s| s.view()),
        play: Playing {
            overlay: choices.when,
            key: choices.key.to_string(),
            others: choices.others,
            moving: choices.moving,
        },
        update: app.updates.view(),
    })
}

#[tauri::command(async)]
pub fn events(app: State<App>) -> Vec<EventRow> {
    match app.shown().query(|store| text::events(store, EVENTS)) {
        Some(Ok(rows)) => rows,
        Some(Err(error)) => {
            log!("the events cannot be read: {error}");
            Vec::new()
        }
        None => Vec::new(),
    }
}

/// Everything between two times, in steps that are at least so long, for a chart.
#[tauri::command(async)]
pub fn timeline(app: State<App>, from: i64, to: i64, step: i64) -> Option<Timeline> {
    let read = move |store: &Store, now| timeline::read(store, from, to, step, now);
    look_back(&app, "the timeline", read)
}

/// Everything about one moment.
#[tauri::command(async)]
pub fn look(app: State<App>, at: i64) -> Option<Look> {
    look_back(&app, "a moment", move |store, now| {
        look::look(store, at, now)
    })
}

/// The latest matches, or times of play, and what was wrong in them.
#[tauri::command(async)]
pub fn reviews(app: State<App>) -> Option<Vec<Review>> {
    look_back(&app, "the matches", |store, now| {
        review::reviews(store, now, MATCHES)
    })
}

/// Asks the records of what the window shows, beside the measurements.
fn look_back<T: Send + 'static>(
    app: &App,
    what: &str,
    read: impl FnOnce(&Store, i64) -> store::Result<T> + Send + 'static,
) -> Option<T> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let now = now.as_millis() as i64;
    let found = app.shown().read(move |store| read(store, now))?;
    found
        .map_err(|error| log!("{what} cannot be read: {error}"))
        .ok()
}

#[tauri::command(async)]
pub fn save_route(app: State<App>, choices: Vec<Choice>) {
    let monitor = app.shown();
    let hops = monitor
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
    monitor.save_route(targets);
}

#[tauri::command(async)]
pub fn trace(app: State<App>) {
    app.shown().trace();
}

/// Whether a device answers, for one that does not show up on the route by itself.
#[tauri::command(async)]
pub fn answers(app: State<App>, address: Ipv4Addr) -> bool {
    app.shown().answers(address)
}

#[tauri::command(async)]
pub fn set_match_mode(app: State<App>, on: bool) {
    app.real
        .set_mode(if on { Mode::Match } else { Mode::Normal });
}

/// The user felt lag, and has no hand on the key.
#[tauri::command(async)]
pub fn mark(app: State<App>) {
    app.mark();
}

#[tauri::command(async)]
pub fn set_overlay(app: State<App>, when: When) {
    app.choose(|c| c.show(when));
}

/// The page starts anew afterwards, because everything on it changes.
#[tauri::command(async)]
pub fn set_language(app: State<App>, window: WebviewWindow, language: Language) {
    app.speak(language);
    let _ = window.set_title(system::NAME);
}

/// How the internet gets into this home. Faults get other names then, in the past too.
#[tauri::command(async)]
pub fn set_line(app: State<App>, line: Line) {
    app.choose_line(line);
}

#[tauri::command(async)]
pub fn set_others(app: State<App>, on: bool) {
    app.choose(|c| c.others = on);
}

/// Lets the user drag the small window to another place, or fixes it there.
#[tauri::command(async)]
pub fn move_overlay(app: State<App>, handle: AppHandle, on: bool) {
    app.play.choices().moving = on;
    play::keep(&handle, None);
}

/// `code` is what the browser calls the key. Returns the name of the key that counts from now on,
/// or nothing if this one cannot be had.
#[tauri::command(async)]
pub fn set_key(app: State<App>, code: String) -> Option<String> {
    let key = Key::from_code(&code)?;
    app.choose(|c| c.key = key);
    Some(key.to_string())
}

/// Returns whether the app starts with Windows from now on.
#[tauri::command(async)]
pub fn start_with_windows(on: bool) -> bool {
    system::start_with_windows(on)
}

#[tauri::command(async)]
pub fn service() -> Service {
    system::service()
}

/// Installs or removes the optional service. Returns when the user has decided and it is done, with
/// the number that Windows gives the reason if it did not work.
#[tauri::command(async)]
pub fn set_service(window: WebviewWindow, on: bool) -> Option<u32> {
    let what = if on { "installed" } else { "removed" };
    match system::set_service(on, &window) {
        Ok(()) => {
            log!("the service was {what}");
            None
        }
        Err(error) => {
            let why = std::io::Error::from_raw_os_error(error as i32);
            log!("the service was not {what}: {why}");
            Some(error)
        }
    }
}

#[tauri::command(async)]
pub fn simulate(app: State<App>, scenario: Scenario) {
    app.simulate().play(scenario);
}

/// Lets the simulation go through the faults by itself.
#[tauri::command(async)]
pub fn set_tour(app: State<App>, on: bool) {
    app.simulate().set_tour(on);
}

#[tauri::command(async)]
pub fn end_simulation(app: State<App>) {
    app.end_simulation();
}

/// Opens a page of Windows that helps with a step. The user changes there what they want.
#[tauri::command(async)]
pub fn open_page(page: Page) {
    system::open(page);
}

/// A page of this project.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Site {
    /// What is new in the newer version.
    News,
    /// The form for a wrong verdict.
    Report,
}

/// Opens a page of this project in the browser.
#[tauri::command(async)]
pub fn open_site(app: State<App>, site: Site) {
    let version = env!("CARGO_PKG_VERSION");
    system::browse(&match site {
        Site::News => app.updates.page(),
        Site::Report => {
            format!("{SITE}/issues/new?template=wrong-verdict.yml&version={version}")
        }
    });
}

#[tauri::command(async)]
pub fn look_for_updates(app: State<App>) -> Found {
    app.look_for_updates()
}

#[tauri::command(async)]
pub fn want_updates(app: State<App>, on: bool) {
    app.want_updates(on);
}

#[tauri::command(async)]
pub fn hide_update(app: State<App>) {
    app.hide_update();
}

/// Ends the app if all goes well. The installer opens it again.
#[tauri::command(async)]
pub fn update(app: State<App>, handle: AppHandle) {
    if app.update() {
        handle.exit(0);
    }
}

/// Always about the real measurements.
#[tauri::command(async)]
pub fn debug_report(app: State<App>) -> String {
    let about = format!(
        "lagsight {} on {} {}, service: {:?}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        system::service()
    );
    report::write(&app.real, &app.folder, &about)
}

/// The page shows its first numbers.
#[tauri::command(async)]
pub fn ready(app: State<App>) {
    app.page_ready.store(true, Ordering::Relaxed);
    let opened = app.opened.lock().unwrap().elapsed().as_millis();
    log!("page ready {opened} ms after opening the window");
}

/// The user has read what closing the window means.
#[tauri::command(async)]
pub fn close_window(app: State<App>, handle: AppHandle) {
    app.remember_close_explained();
    window::close(&handle);
}

#[tauri::command(async)]
pub fn quit(handle: AppHandle) {
    handle.exit(0);
}
