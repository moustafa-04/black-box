//! Runs the engine on a thread of its own and connects it to the network, the disk and the window.

use crate::engine::{Effect, Engine, Snapshot};
use crate::model::*;
use crate::path::{self, Leg};
use crate::pc::{Counters, Load, Meter};
use crate::route::{self, Echo, Route};
use crate::schedule::Mode;
use crate::store::{Store, DAY_MS, DNS_TARGET};
use crate::text_ar::{self, Headline};
use crate::{log, logfile};
use serde::Serialize;
use std::net::Ipv4Addr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FLUSH_EVERY_MS: i64 = 10_000;
const LINK_EVERY_MS: i64 = 1_000;
/// How often to look at what else runs on this PC. During a match every second counts.
const LOOK_EVERY_MS: i64 = 2_000;
const LOOK_OFTEN_MS: i64 = 1_000;
const TRACE_AGAIN_MS: i64 = 30_000;
const ROUTE_CONFIRMED: &str = "route_confirmed";

/// Everything that needs the operating system.
pub trait Platform: Send + Sync + 'static {
    /// Starts a probe and returns at once. The result comes back through `Events::probe`.
    fn send(&self, request: ProbeRequest);
    /// Looks up a name past every cache, and returns how long it took. May block for seconds.
    fn resolve(&self) -> Option<u32>;
    /// The network connection that leads to the internet.
    fn link(&self) -> LinkInfo;
    /// One ping that waits for its answer. Used to explore the route.
    fn echo(&self, address: Ipv4Addr, ttl: Option<u8>, timeout_ms: u32) -> Echo;
    /// What the programs on this PC have used so far. Also shows whether the game runs.
    fn counters(&self) -> Option<Counters>;
    fn web_works(&self) -> bool {
        crate::web::works()
    }
}

/// Where the measurements go.
#[derive(Debug, Clone)]
pub enum Storage {
    /// The database in this folder.
    Folder(PathBuf),
    /// Nowhere: gone at the end of the run. Starts with this route as if the user had confirmed it
    /// and every device had been known for a while, with the microseconds that it usually takes to
    /// answer. An empty route is still to be found.
    Memory(Vec<(Target, u32)>),
}

/// How the platform reports back.
#[derive(Debug, Clone)]
pub struct Events(Sender<Event>);

impl Events {
    pub fn probe(&self, token: u64, outcome: Outcome) {
        let _ = self.0.send(Event::Probe { token, outcome });
    }

    /// Returns when everything measured so far is stored, or after half a second.
    pub fn suspend(&self) {
        let (done, wait) = sync_channel(1);
        if self.0.send(Event::Suspend(done)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_millis(500));
        }
    }

    pub fn resume(&self) {
        let _ = self.0.send(Event::Resume);
    }
}

type Query = Box<dyn FnOnce(&mut Store) + Send>;

enum Event {
    Probe { token: u64, outcome: Outcome },
    Dns { token: u64, rtt_us: Option<u32> },
    Web(bool),
    Route(Route),
    Suspend(SyncSender<()>),
    Resume,
    SetMode(Mode),
    SaveRoute(Vec<Target>),
    Trace,
    CheckNames,
    StartOver,
    Mark,
    Status(SyncSender<Status>),
    Query(Query),
    Quit,
}

impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Event")
    }
}

/// What the window shows.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    #[serde(flatten)]
    pub snapshot: Snapshot,
    pub headline: Headline,
    pub legs: Vec<Leg>,
    /// The latest look at the route, if there was one during this run.
    pub route: Option<Route>,
    pub tracing: bool,
    pub route_confirmed: bool,
    pub game: Option<Game>,
    pub storage_error: Option<String>,
}

/// The game that match mode is for, while it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Game {
    /// Its process id.
    pub id: u32,
    /// Wall-clock milliseconds.
    pub since: i64,
}

/// The running monitor. Dropping it stops the measurements and stores what is left.
pub struct Monitor {
    events: Sender<Event>,
    platform: Arc<dyn Platform>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Monitor {
    pub fn start<P: Platform>(storage: Storage, platform: impl FnOnce(Events) -> P) -> Monitor {
        let (events, inbox) = channel();
        let platform = Arc::new(platform(Events(events.clone())));
        let (own_platform, own_events) = (platform.clone(), events.clone());
        let thread = Builder::new()
            .name("monitor".into())
            .spawn(move || supervise(&own_platform, &own_events, &inbox, &storage))
            .expect("the system can start a thread");
        Monitor {
            events,
            platform,
            thread: Mutex::new(Some(thread)),
        }
    }

    pub fn status(&self) -> Option<Status> {
        let (answer, wait) = sync_channel(1);
        self.events.send(Event::Status(answer)).ok()?;
        wait.recv_timeout(Duration::from_secs(2)).ok()
    }

    pub fn set_mode(&self, mode: Mode) {
        let _ = self.events.send(Event::SetMode(mode));
    }

    /// Stores the route as the user confirmed it and measures it from now on.
    pub fn save_route(&self, targets: Vec<Target>) {
        let _ = self.events.send(Event::SaveRoute(targets));
    }

    /// Looks at the route again. The result shows up in the status.
    pub fn trace(&self) {
        let _ = self.events.send(Event::Trace);
    }

    /// Looks up a name at once instead of waiting for the next turn.
    pub fn check_names(&self) {
        let _ = self.events.send(Event::CheckNames);
    }

    /// Forgets what has been wrong until now, so that what follows is judged on its own.
    pub fn start_over(&self) {
        let _ = self.events.send(Event::StartOver);
    }

    /// The user feels lag right now.
    pub fn mark(&self) {
        let _ = self.events.send(Event::Mark);
    }

    /// Runs a question against the storage, with everything measured so far included.
    pub fn query<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&mut Store) -> T + Send + 'static,
    ) -> Option<T> {
        let (answer, wait) = sync_channel(1);
        let query: Query = Box::new(move |store| {
            let _ = answer.send(ask(store));
        });
        self.events.send(Event::Query(query)).ok()?;
        wait.recv_timeout(Duration::from_secs(10)).ok()
    }

    /// Whether a device answers pings, for one the user adds by its address.
    pub fn answers(&self, address: Ipv4Addr) -> bool {
        (0..3).any(|_| matches!(self.platform.echo(address, None, 1_000), Echo::Reply { .. }))
    }

    pub fn stop(&self) {
        let thread = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(thread) = thread {
            let _ = self.events.send(Event::Quit);
            let _ = thread.join();
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Restarts the measurements if a bug ever makes them crash. A black box must keep recording.
fn supervise<P: Platform>(
    platform: &Arc<P>,
    events: &Sender<Event>,
    inbox: &Receiver<Event>,
    storage: &Storage,
) {
    if let Storage::Memory(_) = storage {
        logfile::mark("simulation: ");
    }
    let mut pause = Duration::from_secs(1);
    loop {
        let run = AssertUnwindSafe(|| Runner::new(platform, events, storage).run(inbox));
        match catch_unwind(run) {
            Ok(()) => return,
            Err(_) => {
                log!("the monitor crashed and starts again in {pause:?}");
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(60));
            }
        }
    }
}

struct Clock(Instant);

impl Clock {
    fn now(&self) -> Now {
        Now {
            mono: self.0.elapsed().as_millis() as i64,
            wall: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64),
        }
    }
}

struct Runner<P> {
    platform: Arc<P>,
    events: Sender<Event>,
    clock: Clock,
    engine: Engine,
    store: Store,
    /// Set when the database could not be opened and everything is lost at the end of the run.
    memory_only: Option<String>,
    write_error: Option<String>,
    targets: Vec<Target>,
    route: Option<Route>,
    route_confirmed: bool,
    tracing: bool,
    /// When to look for the route by itself, until the user has confirmed it.
    next_trace: Option<i64>,
    next_link: i64,
    next_look: i64,
    next_flush: i64,
    meter: Meter,
    /// The longest that this thread was kept waiting for a processor since the last look.
    late_ms: i64,
    game: Option<Game>,
}

impl<P: Platform> Runner<P> {
    fn new(platform: &Arc<P>, events: &Sender<Event>, storage: &Storage) -> Self {
        let clock = Clock(Instant::now());
        let now = clock.now();
        let (store, memory_only) = match storage {
            Storage::Folder(folder) => open_store(&folder.join("blackbox.db"), now.wall),
            Storage::Memory(route) => (store_in_memory(route, now.wall), None),
        };

        let link = platform.link();
        let last_seen = readable(store.last_seen()).flatten();
        let confirmed = readable(store.setting(ROUTE_CONFIRMED)).flatten();
        let known = readable(store.targets()).unwrap_or_default();
        let mut runner = Runner {
            engine: Engine::new(
                now,
                Vec::new(),
                DNS_TARGET,
                last_seen.filter(|t| *t < now.wall),
            ),
            platform: platform.clone(),
            events: events.clone(),
            clock,
            store,
            memory_only,
            write_error: None,
            targets: Vec::new(),
            route: None,
            route_confirmed: confirmed.is_some(),
            tracing: false,
            next_trace: confirmed.is_none().then_some(now.mono),
            next_link: now.mono + LINK_EVERY_MS,
            next_look: now.mono,
            next_flush: now.mono + FLUSH_EVERY_MS,
            meter: Meter::default(),
            late_ms: 0,
            game: None,
        };
        runner.engine.on_link(now, link);
        if known.is_empty() {
            runner.measure(now, route::router_only(link.gateway));
        } else {
            runner.use_targets(now, known);
        }
        log!("monitoring started: {link:?}, last sample {last_seen:?}");
        runner
    }

    fn run(mut self, inbox: &Receiver<Event>) {
        loop {
            let now = self.clock.now();
            let due = self.engine.next_wakeup().min(self.next_link);
            let due = due.min(self.next_look).max(now.mono);
            let wait = Duration::from_millis((due - now.mono) as u64);
            let mut event = match inbox.recv_timeout(wait) {
                Ok(event) => Some(event),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(Event::Quit),
            };
            self.late_ms = self.late_ms.max(self.clock.now().mono - due);
            while let Some(e) = event {
                if matches!(e, Event::Quit) {
                    self.quit();
                    return;
                }
                self.handle(e);
                event = inbox.try_recv().ok();
            }

            let now = self.clock.now();
            if now.mono >= self.next_link {
                self.next_link = now.mono + LINK_EVERY_MS;
                self.check_link(now);
            }
            if now.mono >= self.next_look {
                self.next_look = now.mono
                    + match self.engine.mode() {
                        Mode::Normal => LOOK_EVERY_MS,
                        Mode::Match => LOOK_OFTEN_MS,
                    };
                self.look_at_pc(now);
            }
            let effects = self.engine.poll(now);
            self.carry_out(effects);
            if now.mono >= self.next_flush {
                self.next_flush = now.mono + FLUSH_EVERY_MS;
                self.flush(now);
            }
        }
    }

    fn handle(&mut self, event: Event) {
        let now = self.clock.now();
        let effects = match event {
            Event::Probe { token, outcome } => self.engine.on_probe(now, token, outcome),
            Event::Dns { token, rtt_us } => self.engine.on_dns(now, token, rtt_us),
            Event::Web(worked) => {
                log!("pings fail everywhere, web works: {worked}");
                self.engine.on_web(now, worked);
                Vec::new()
            }
            Event::Suspend(done) => {
                let effects = self.engine.on_suspend(now);
                self.carry_out(effects);
                self.flush(now);
                log!("the PC goes to sleep");
                let _ = done.send(());
                Vec::new()
            }
            Event::Resume => {
                self.engine.on_resume(now);
                log!("the PC woke up");
                Vec::new()
            }
            Event::Route(route) => {
                self.found_route(now, route);
                Vec::new()
            }
            Event::SetMode(mode) => {
                self.engine.set_mode(now, mode);
                Vec::new()
            }
            Event::SaveRoute(targets) => {
                self.measure(now, targets);
                self.route_confirmed = true;
                self.next_trace = None;
                let saved = self.store.set_setting(ROUTE_CONFIRMED, "1");
                self.note_storage(saved);
                Vec::new()
            }
            Event::Trace => {
                self.trace();
                Vec::new()
            }
            Event::CheckNames => {
                self.engine.check_names(now);
                Vec::new()
            }
            Event::StartOver => {
                self.engine.on_link(now, self.platform.link());
                self.engine.start_over(now)
            }
            Event::Mark => self.engine.mark(now),
            Event::Status(answer) => {
                let _ = answer.send(self.status());
                Vec::new()
            }
            Event::Query(query) => {
                let progress = self.engine.write_progress();
                self.carry_out(progress);
                self.flush(now);
                query(&mut self.store);
                Vec::new()
            }
            Event::Quit => Vec::new(),
        };
        self.carry_out(effects);
    }

    fn status(&self) -> Status {
        let snapshot = self.engine.snapshot();
        Status {
            headline: text_ar::headline(&snapshot),
            legs: path::legs(&snapshot),
            snapshot,
            route: self.route.clone(),
            tracing: self.tracing,
            route_confirmed: self.route_confirmed,
            game: self.game,
            storage_error: self.memory_only.clone().or(self.write_error.clone()),
        }
    }

    fn carry_out(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Send(request) => self.platform.send(request),
                Effect::ResolveDns { token } => self.background("dns", move |platform| {
                    let rtt_us = platform.resolve();
                    Event::Dns { token, rtt_us }
                }),
                Effect::CheckWeb => {
                    self.background("web", |platform| Event::Web(platform.web_works()));
                }
                storage => self.store.apply(storage),
            }
        }
    }

    /// Runs something slow elsewhere and sends the result back as an event.
    fn background(&self, name: &str, work: impl FnOnce(&P) -> Event + Send + 'static) {
        let (platform, events) = (self.platform.clone(), self.events.clone());
        let thread = Builder::new().name(name.into()).spawn(move || {
            let _ = events.send(work(&platform));
        });
        if let Err(error) = thread {
            log!("could not start a thread for {name}: {error}");
        }
    }

    // ---- this PC --------------------------------------------------------------------------

    fn look_at_pc(&mut self, now: Now) {
        let late_ms = std::mem::take(&mut self.late_ms) as u32;
        let Some(counters) = self.platform.counters() else {
            return;
        };
        let game = counters.game();
        if game != self.game.map(|g| g.id) {
            self.game_changed(now, game);
        }
        if let Some(load) = self.meter.read(now.mono, counters) {
            let effects = self.engine.on_load(now, Load { late_ms, ..load });
            self.carry_out(effects);
        }
    }

    /// Match mode comes and goes with the game. In between, the user can change it.
    fn game_changed(&mut self, now: Now, id: Option<u32>) {
        let runs = id.is_some();
        log!("the game {}", if runs { "has started" } else { "is over" });
        self.game = id.map(|id| Game {
            id,
            since: now.wall,
        });
        let mode = if runs { Mode::Match } else { Mode::Normal };
        self.engine.set_mode(now, mode);
        let noted = self.store.note_game(runs, now.wall);
        self.note_storage(noted);
    }

    // ---- the route ------------------------------------------------------------------------

    fn check_link(&mut self, now: Now) {
        let link = self.platform.link();
        self.engine.on_link(now, link);
        let due = self.next_trace.is_some_and(|t| now.mono >= t);
        if due && link.gateway.is_some() && !self.tracing {
            self.next_trace = Some(now.mono + TRACE_AGAIN_MS);
            self.trace();
        }
    }

    fn trace(&mut self) {
        if self.tracing {
            return;
        }
        self.tracing = true;
        let gateway = self.platform.link().gateway;
        self.background("route", move |platform| {
            let echo = |address: Ipv4Addr, ttl, timeout_ms| platform.echo(address, ttl, timeout_ms);
            Event::Route(route::trace(&echo, gateway))
        });
    }

    fn found_route(&mut self, now: Now, route: Route) {
        log!("route: {route:?}");
        self.tracing = false;
        if !self.route_confirmed {
            let targets = route::suggest(&route);
            let devices = |targets: &[Target]| targets.iter().filter(|t| t.role.is_chain()).count();
            // While the internet is down only part of the route shows up. Better than nothing.
            if route.complete || devices(&targets) > devices(&self.targets) {
                self.measure(now, targets);
            }
            if route.complete {
                self.next_trace = None;
            }
        }
        self.route = Some(route);
    }

    /// Stores these targets and measures them from now on.
    fn measure(&mut self, now: Now, targets: Vec<Target>) {
        match self.store.set_targets(&targets) {
            Ok(saved) => self.use_targets(now, saved),
            Err(error) => self.note_storage(Err(error)),
        }
    }

    fn use_targets(&mut self, now: Now, targets: Vec<Target>) {
        let effects = self.engine.set_targets(now, targets.clone());
        self.carry_out(effects);
        for target in &targets {
            let medians = readable(self.store.medians(target.id, now.wall - DAY_MS));
            self.engine
                .seed_baseline(target.id, medians.unwrap_or_default());
        }
        self.targets = targets;
    }

    // ---- storage --------------------------------------------------------------------------

    fn flush(&mut self, now: Now) {
        let result = self.store.flush(now.wall);
        self.note_storage(result);
    }

    fn note_storage(&mut self, result: crate::store::Result<()>) {
        let error = result.err().map(|e| e.to_string());
        if error != self.write_error {
            log!("storage: {}", error.as_deref().unwrap_or("works again"));
            self.write_error = error;
        }
    }

    fn quit(&mut self) {
        let now = self.clock.now();
        // The same as before sleep: end what is running and store the rest.
        let effects = self.engine.on_suspend(now);
        self.carry_out(effects);
        self.flush(now);
        if self.game.is_some() {
            readable(self.store.note_game(false, now.wall));
        }
        log!("monitoring stopped");
    }
}

fn open_store(path: &Path, now: i64) -> (Store, Option<String>) {
    match Store::open_or_replace(path, now) {
        Ok((store, None)) => (store, None),
        Ok((store, Some(aside))) => {
            log!("the database was damaged and is now {}", aside.display());
            (store, None)
        }
        Err(error) => {
            log!("no database, recording to memory only: {error}");
            (store_in_memory(&[], now), Some(error.to_string()))
        }
    }
}

fn store_in_memory(route: &[(Target, u32)], now: i64) -> Store {
    let mut store = Store::in_memory().expect("a database in memory always opens");
    let mut prepare = || {
        let targets: Vec<Target> = route.iter().map(|(target, _)| target.clone()).collect();
        for (target, (_, usual)) in store.set_targets(&targets)?.iter().zip(route) {
            if target.answers_ping {
                store.pretend_past(target.id, *usual, now)?;
            }
        }
        store.set_setting(ROUTE_CONFIRMED, "1")
    };
    if !route.is_empty() {
        readable(prepare());
    }
    store
}

fn readable<T>(result: crate::store::Result<T>) -> Option<T> {
    result.map_err(|e| log!("could not read: {e}")).ok()
}
