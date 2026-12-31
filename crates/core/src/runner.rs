//! Runs the engine on a thread of its own and connects it to the network, the disk and the window.

use crate::advice::{advise, Advice, Source};
use crate::baseline::Minute;
use crate::engine::{Effect, Engine, Snapshot};
use crate::line::{self, Line};
use crate::model::*;
use crate::path::{self, Leg};
use crate::pc::{Counters, Load, Measured, Meter, Title};
use crate::route::{self, Echo, Ping, Route};
use crate::schedule::Mode;
use crate::store::{Store, DAY_MS, DNS_TARGET};
use crate::stream::Packet;
use crate::text::{self, Headline};
use crate::web::Answer;
use crate::window::Shows;
use crate::{day, log, logfile};
use serde::Serialize;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, Weak};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FLUSH_EVERY_MS: i64 = 10_000;
const LINK_EVERY_MS: i64 = 1_000;
/// How often to look at what else runs on this PC. During a match every second counts.
const LOOK_EVERY_MS: i64 = 2_000;
const LOOK_OFTEN_MS: i64 = 1_000;
const TRACE_AGAIN_MS: i64 = 30_000;
/// How often the log says what the game is connected to.
const CONNECTIONS_EVERY_MS: i64 = 600_000;
const ROUTE_CONFIRMED: &str = "route_confirmed";
/// Windows learns who the router is with the first packet to it. One that has kept quiet about it for
/// so long is told apart by its address alone.
const NAMELESS_AFTER_MS: i64 = 10_000;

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
    /// Begins or ends to listen to the optional service that times the game's packets. How that
    /// goes, and what it reports, comes back through `Events`.
    fn listen(&self, _on: bool) {}
    /// What two well-known pages answer. May block for seconds.
    fn ask_web(&self) -> Answer {
        crate::web::ask()
    }
}

/// Where the measurements go.
#[derive(Debug, Clone)]
pub enum Storage {
    /// The database in this folder.
    Folder(PathBuf),
    /// Nowhere: gone at the end of the run. Starts with this route as if the user had confirmed it
    /// long ago, and with a pretended day behind it. An empty route is still to be found.
    Memory(Vec<Target>),
}

/// What the optional service does while the game runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum Listening {
    /// Nobody plays.
    #[default]
    Off,
    /// It is not made for the game that runs.
    Unsupported,
    /// It is not installed.
    Missing,
    /// It is, but it belongs to another version of the app.
    Outdated,
    Works,
    /// With the number that Windows gives the reason.
    Fails {
        error: u32,
    },
}

/// What the optional service has noted since its last report. Times are those of `Events::at`.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// The packets of the game.
    pub packets: Vec<Packet>,
    /// None is missing up to here.
    pub until: i64,
    /// Before that, some could not be noted.
    pub missed: bool,
    pub measured: Option<Measured>,
}

/// How the platform reports back.
#[derive(Debug, Clone)]
pub struct Events {
    sender: Sender<Event>,
    /// Where the monotonic time begins.
    begin: Instant,
}

impl Events {
    fn send(&self, event: Event) -> bool {
        self.sender.send(event).is_ok()
    }

    /// The monotonic time in microseconds.
    pub fn at(&self, time: Instant) -> i64 {
        match time.checked_duration_since(self.begin) {
            Some(after) => after.as_micros() as i64,
            None => -(self.begin.duration_since(time).as_micros() as i64),
        }
    }

    pub fn probe(&self, token: u64, outcome: Outcome) {
        self.send(Event::Probe { token, outcome });
    }

    pub fn listening(&self, state: Listening) {
        self.send(Event::Listening(state));
    }

    /// Returns whether anybody is still interested.
    pub fn report(&self, report: Report) -> bool {
        self.send(Event::Report(report))
    }

    /// Returns when everything measured so far is stored, or after half a second.
    pub fn suspend(&self) {
        let (done, wait) = sync_channel(1);
        if self.send(Event::Suspend(done)) {
            let _ = wait.recv_timeout(Duration::from_millis(500));
        }
    }

    pub fn resume(&self) {
        self.send(Event::Resume);
    }
}

type Query = Box<dyn FnOnce(&mut Store) + Send>;

enum Event {
    Probe {
        token: u64,
        outcome: Outcome,
    },
    Dns {
        token: u64,
        rtt_us: Option<u32>,
    },
    Web(Answer),
    Route(u32, Route),
    /// How a game server can be measured, if at all.
    Approached(Ipv4Addr, Option<(Target, Shows)>),
    Listening(Listening),
    Report(Report),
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
    /// The pretended day, in the storage that goes on from there, and whether somebody wants it.
    Day(Box<Store>, Weak<()>),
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
    /// What can be done about what is wrong now.
    pub advice: Option<Advice>,
    pub legs: Vec<Leg>,
    /// The latest look at the route, if there was one during this run.
    pub route: Option<Route>,
    pub tracing: bool,
    pub route_confirmed: bool,
    /// The user has confirmed a route before, on this network or another one.
    pub settled: bool,
    /// What the user says about the connection.
    pub line: Line,
    pub game: Option<Game>,
    pub listening: Listening,
    pub storage_error: Option<String>,
}

/// The game that match mode is for, while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Game {
    pub name: &'static str,
    /// The one that the app is made for. With another one only the line is measured.
    pub main: bool,
    /// Its process ids. There can be more than one while an older one hangs.
    pub ids: Vec<u32>,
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
        let (sender, inbox) = channel();
        let events = Events {
            sender: sender.clone(),
            begin: Instant::now(),
        };
        let platform = Arc::new(platform(events.clone()));
        let own_platform = platform.clone();
        let thread = Builder::new()
            .name("monitor".into())
            .spawn(move || supervise(&own_platform, &events, &inbox, &storage))
            .expect("the system can start a thread");
        Monitor {
            events: sender,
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

    /// The same for a question that takes a while. The measurements go on meanwhile.
    pub fn read<T: Send + 'static>(
        &self,
        ask: impl FnOnce(&Store) -> T + Send + 'static,
    ) -> Option<T> {
        match self.query(|store| store.file())? {
            Some(file) => readable(Store::read_only(&file)).map(|store| ask(&store)),
            // There is no way past the monitor to what it only keeps in memory.
            None => self.query(move |store| ask(store)),
        }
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

/// Restarts the measurements if a bug ever makes them crash. Lagsight must keep recording.
fn supervise<P: Platform>(
    platform: &Arc<P>,
    events: &Events,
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

/// Making up the pretended day takes a while. The measurements begin without it, and what they find
/// is not written before it is there. So nobody ever sees half a day.
#[derive(Default)]
struct Awaited {
    /// What asks for the records or changes them has to wait.
    events: Vec<Event>,
    /// Gone together with this, which tells whoever makes up the day that nobody wants it any more.
    wanted: Arc<()>,
}

struct Runner<P> {
    platform: Arc<P>,
    events: Events,
    clock: Clock,
    engine: Engine,
    store: Store,
    /// Set until the pretended day is there.
    day: Option<Awaited>,
    /// Set when the database could not be opened and everything is lost at the end of the run.
    memory_only: Option<String>,
    write_error: Option<String>,
    targets: Vec<Target>,
    route: Option<Route>,
    route_confirmed: bool,
    settled: bool,
    /// Goes up with every other network. A search that began before belongs to the last one.
    network: u32,
    /// The gateway of the network that it is on, and since when it is another one that Windows
    /// cannot name yet.
    entered: Option<LinkInfo>,
    nameless_since: Option<i64>,
    tracing: bool,
    /// A public server has answered since the start, and the search for the route knows about it.
    heard: bool,
    /// When to look for the route by itself, until the user has confirmed it.
    next_trace: Option<i64>,
    next_link: i64,
    /// It is about this PC, and not only pretended.
    is_real: bool,
    /// The way out when the route was last looked at.
    traced_from: Option<LinkInfo>,
    next_look: i64,
    next_flush: i64,
    meter: Meter,
    /// The longest that this thread was kept waiting for a processor since the last look.
    late_ms: i64,
    game: Option<Game>,
    listening: Listening,
    /// The server that the game talks to, and when to log its connections again.
    server: Option<SocketAddrV4>,
    next_connections: i64,
}

impl<P: Platform> Runner<P> {
    fn new(platform: &Arc<P>, events: &Events, storage: &Storage) -> Self {
        let clock = Clock(events.begin);
        let now = clock.now();
        let (store, memory_only) = match storage {
            Storage::Folder(folder) => open_store(&folder.join("lagsight.db"), now.wall),
            Storage::Memory(route) => (store_in_memory(route), None),
        };

        let is_real = matches!(storage, Storage::Folder(_));
        let link = platform.link();
        let last_seen = match storage {
            Storage::Folder(_) => readable(store.last_seen()).flatten(),
            // The pretended day goes on without a break.
            Storage::Memory(_) => None,
        };
        let mut store = store;
        // Known at once in most cases, since other programs have used the network before.
        let entered = (link.state == LinkState::Up && link.network.is_some()).then_some(link);
        if let Some(link) = entered {
            readable(store.enter_network(link.network, link.gateway));
        }
        let confirmed = readable(store.local_setting(ROUTE_CONFIRMED)).flatten();
        let settled = readable(store.is_set_anywhere(ROUTE_CONFIRMED)).unwrap_or(false);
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
            day: None,
            memory_only,
            write_error: None,
            targets: Vec::new(),
            route: None,
            route_confirmed: confirmed.is_some(),
            settled,
            network: 0,
            entered,
            nameless_since: None,
            tracing: false,
            heard: false,
            next_trace: confirmed.is_none().then_some(now.mono),
            next_link: now.mono,
            is_real,
            traced_from: None,
            next_look: now.mono,
            next_flush: now.mono + FLUSH_EVERY_MS,
            meter: Meter::default(),
            late_ms: 0,
            game: None,
            listening: Listening::Off,
            server: None,
            next_connections: 0,
        };
        runner.engine.on_link(now, link);
        if let Storage::Memory(route) = storage {
            runner.make_up_day(now, route);
        }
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
        if let Some(day) = &mut self.day {
            if let Event::Query(_) | Event::SaveRoute(_) | Event::Approached(..) = event {
                day.events.push(event);
                return;
            }
        }
        let effects = match event {
            Event::Probe { token, outcome } => self.engine.on_probe(now, token, outcome),
            Event::Dns { token, rtt_us } => self.engine.on_dns(now, token, rtt_us),
            Event::Web(answer) => {
                log!("the web: {answer:?}");
                self.engine.on_web(now, answer);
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
            Event::Route(network, route) => {
                self.found_route(now, network, route);
                Vec::new()
            }
            Event::Approached(server, found) => {
                self.approached(now, server, found);
                Vec::new()
            }
            Event::Listening(state) => {
                self.note_listening(state);
                Vec::new()
            }
            Event::Report(report) => self.take_report(now, report),
            Event::SetMode(mode) => {
                self.engine.set_mode(now, mode);
                Vec::new()
            }
            Event::SaveRoute(targets) => {
                self.measure(now, targets);
                self.route_confirmed = true;
                self.settled = true;
                self.next_trace = None;
                let saved = self.store.set_local_setting(ROUTE_CONFIRMED, "1");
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
            Event::Day(store, wanted) => {
                // One that was begun before a crash may be unfinished.
                if wanted.strong_count() > 0 {
                    self.go_on_from(*store);
                }
                Vec::new()
            }
            Event::Quit => Vec::new(),
        };
        self.carry_out(effects);
    }

    fn status(&self) -> Status {
        let mut snapshot = self.engine.snapshot();
        for station in &mut snapshot.stations {
            text::rename(&mut station.target.name);
        }
        Status {
            headline: text::headline(&snapshot),
            advice: Source::of_now(&snapshot).map(|source| advise(&source)),
            legs: path::legs(&snapshot, self.listening),
            snapshot,
            route: self.route.clone(),
            tracing: self.tracing,
            route_confirmed: self.route_confirmed,
            settled: self.settled,
            line: line::chosen(),
            game: self.game.clone(),
            listening: self.listening,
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
                    self.background("web", |platform| Event::Web(platform.ask_web()));
                }
                Effect::Approach(server) => {
                    let known: Vec<Ipv4Addr> = self.targets.iter().map(|t| t.address).collect();
                    self.background("approach", move |platform| {
                        let echo = pings(platform);
                        let found = route::approach(&echo, *server.ip(), &known);
                        Event::Approached(*server.ip(), found)
                    });
                }
                storage => self.store.apply(storage),
            }
        }
    }

    /// Runs something slow elsewhere and sends the result back as an event.
    fn background(&self, name: &str, work: impl FnOnce(&Arc<P>) -> Event + Send + 'static) {
        let (platform, events) = (self.platform.clone(), self.events.clone());
        let thread = Builder::new().name(name.into()).spawn(move || {
            events.send(work(&platform));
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
        match (&mut self.game, counters.game()) {
            (None, None) => {}
            // The next one began before this one had ended, or the other way round.
            (Some(game), Some((title, ids))) if game.name == title.name => {
                let again = ids.iter().any(|id| !game.ids.contains(id));
                game.ids = ids;
                if again {
                    self.engine.set_mode(now, Mode::Match);
                }
            }
            (before, game) => {
                // From one game right to another.
                if before.is_some() && game.is_some() {
                    self.game_changed(now, None);
                }
                self.game_changed(now, game);
            }
        }
        if let Some(load) = self.meter.read(now.mono, counters) {
            let effects = self.engine.on_load(now, Load { late_ms, ..load });
            self.carry_out(effects);
        }
    }

    /// Match mode comes and goes with the game. In between, the user can change it.
    fn game_changed(&mut self, now: Now, game: Option<(&'static Title, Vec<u32>)>) {
        let runs = game.is_some();
        match &game {
            Some((title, _)) => log!("the game has started: {}", title.name),
            None => log!("the game is over"),
        }
        self.game = game.map(|(title, ids)| Game {
            name: title.name,
            main: title.is_main(),
            ids,
            since: now.wall,
        });
        let mode = if runs { Mode::Match } else { Mode::Normal };
        self.engine.set_mode(now, mode);
        let noted = self.store.note_game(runs, now.wall);
        self.note_storage(noted);
        self.platform.listen(self.is_heard());
        self.note_listening(Listening::Off);
        if !runs {
            let effects = self.engine.end_game(now);
            self.carry_out(effects);
        }
    }

    // ---- the game's own packets -------------------------------------------------------------

    /// The game that runs is one whose packets the service times.
    fn is_heard(&self) -> bool {
        self.game.as_ref().is_some_and(|game| game.main)
    }

    fn note_listening(&mut self, state: Listening) {
        // The last word of the service may come after the end of the game.
        let state = match &self.game {
            None => Listening::Off,
            Some(game) if !game.main => Listening::Unsupported,
            Some(_) => state,
        };
        if state != self.listening {
            log!("the service that times packets: {state:?}");
            self.listening = state;
            if state != Listening::Works {
                self.engine.on_missed_packets();
            }
        }
    }

    fn take_report(&mut self, now: Now, report: Report) -> Vec<Effect> {
        if !self.is_heard() {
            return Vec::new();
        }
        if report.missed {
            log!("some packets of the game were not noted");
            self.engine.on_missed_packets();
        }
        if let Some(measured) = report.measured {
            self.meter.note(now.mono, measured);
        }
        let effects = self.engine.on_packets(now, report.packets, report.until);
        let server = self.engine.server();
        if server != self.server || now.mono >= self.next_connections {
            self.server = server;
            self.next_connections = now.mono + CONNECTIONS_EVERY_MS;
            let connections = self.engine.connections();
            log!("game server {server:?}, connections: {connections}");
        }
        effects
    }

    fn approached(&mut self, now: Now, server: Ipv4Addr, found: Option<(Target, Shows)>) {
        log!("game server {server} is measured by {found:?}");
        let Some((target, shows)) = found else {
            return;
        };
        match self.store.remember_target(&target) {
            Ok(target) => {
                let minutes = self.usual_day(now, &target);
                let id = target.id;
                self.engine.set_game(now, target, server, shows);
                self.engine.seed_baseline(id, minutes);
            }
            Err(error) => self.note_storage(Err(error)),
        }
    }

    // ---- the route ------------------------------------------------------------------------

    fn check_link(&mut self, now: Now) {
        let link = self.platform.link();
        self.engine.on_link(now, link);
        if self.is_real {
            line::set_mobile(link.medium == Medium::Mobile);
        }
        self.follow_network(now, link);
        // Plugged in instead of over Wi-Fi, say. What the user has confirmed stays.
        let moved = self
            .traced_from
            .is_some_and(|before| before.gateway != link.gateway || before.medium != link.medium);
        let up = link.state == LinkState::Up;
        if moved && up && !self.route_confirmed && self.next_trace.is_none() {
            self.next_trace = Some(now.mono);
        }
        // The internet was down at the start and is there now. A search that is still under way may
        // have begun too early to find everything.
        if !self.heard && !self.tracing && self.engine.was_online() {
            self.heard = true;
            self.next_trace = self.next_trace.map(|_| now.mono);
        }
        let due = self.next_trace.is_some_and(|t| now.mono >= t);
        // Without a gateway, the PC itself is connected to the provider.
        if due && up && !self.tracing {
            self.next_trace = Some(now.mono + TRACE_AGAIN_MS);
            self.trace();
        }
    }

    /// Notices when the PC is on another network than before.
    fn follow_network(&mut self, now: Now, link: LinkInfo) {
        // What only pretends stays where it is, and so does everything while the PC is offline.
        if self.day.is_some() || link.state != LinkState::Up {
            self.nameless_since = None;
            return;
        }
        if link.network.is_none() {
            let same = |e: LinkInfo| e.gateway == link.gateway && e.medium == link.medium;
            if self.entered.is_some_and(same) {
                self.nameless_since = None;
                return;
            }
            if now.mono - *self.nameless_since.get_or_insert(now.mono) < NAMELESS_AFTER_MS {
                return;
            }
        } else if self.entered.is_some_and(|e| e.network == link.network) {
            self.entered = Some(link);
            self.nameless_since = None;
            return;
        }
        self.nameless_since = None;
        self.entered = Some(link);
        match self.store.enter_network(link.network, link.gateway) {
            Ok(true) => self.begin_anew(now, link),
            Ok(false) => {}
            Err(error) => self.note_storage(Err(error)),
        }
    }

    /// Another network has other devices, another route and other habits.
    fn begin_anew(&mut self, now: Now, link: LinkInfo) {
        let confirmed = readable(self.store.local_setting(ROUTE_CONFIRMED)).flatten();
        let known = readable(self.store.targets()).unwrap_or_default();
        log!("another network: {link:?}, {} known devices", known.len());
        if self.is_real {
            let chosen = readable(self.store.local_setting(line::SETTING)).flatten();
            line::set(chosen.map_or(Line::Unknown, |text| line::parse(&text)));
        }
        self.network += 1;
        self.route_confirmed = confirmed.is_some();
        self.route = None;
        self.tracing = false;
        self.heard = false;
        self.next_trace = (!self.route_confirmed).then_some(now.mono);
        let effects = self.engine.change_network(now, known.clone());
        self.carry_out(effects);
        if known.is_empty() {
            self.measure(now, route::router_only(link.gateway));
        } else {
            self.use_targets(now, known);
        }
    }

    fn trace(&mut self) {
        if self.tracing {
            return;
        }
        self.tracing = true;
        let link = self.platform.link();
        self.traced_from = Some(link);
        let gateway = link.gateway;
        let network = self.network;
        self.background("route", move |platform| {
            Event::Route(network, route::trace(&pings(platform), gateway))
        });
    }

    fn found_route(&mut self, now: Now, network: u32, route: Route) {
        log!("route: {route:?}");
        if network != self.network {
            return;
        }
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
            let minutes = self.usual_day(now, target);
            self.engine.seed_baseline(target.id, minutes);
        }
        self.targets = targets;
    }

    /// How fast this target answered in every minute of the last day.
    fn usual_day(&self, now: Now, target: &Target) -> Vec<Minute> {
        let day = now.wall - DAY_MS;
        if self.day.is_some() {
            // Not there yet, but known beforehand.
            let minutes = day::usual(target).into_iter().cycle();
            return minutes.take((DAY_MS / 60_000) as usize).collect();
        }
        readable(self.store.usual_minutes(target.id, day, now.wall)).unwrap_or_default()
    }

    // ---- the pretended day ------------------------------------------------------------------

    /// Fills another storage with the day before `now`. Without a route there was none.
    fn make_up_day(&mut self, now: Now, route: &[Target]) {
        if route.is_empty() {
            return;
        }
        let day = self.day.insert(Awaited::default());
        let (wanted, route) = (Arc::downgrade(&day.wanted), route.to_vec());
        self.background("day", move |_| {
            logfile::mark("simulation: ");
            let mut store = store_in_memory(&route);
            let is_wanted = || wanted.strong_count() > 0;
            readable(day::record(&mut store, now.wall, &is_wanted));
            Event::Day(Box::new(store), wanted)
        });
    }

    /// The day is there. What has been measured since then follows it.
    fn go_on_from(&mut self, mut store: Store) {
        let Some(day) = self.day.take() else { return };
        store.take_pending(&mut self.store);
        self.store = store;
        if let Some(game) = &self.game {
            let noted = self.store.note_game(true, game.since);
            self.note_storage(noted);
        }
        for event in day.events {
            self.handle(event);
        }
    }

    // ---- storage --------------------------------------------------------------------------

    fn flush(&mut self, now: Now) {
        if self.day.is_some() {
            return;
        }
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
            (store_in_memory(&[]), Some(error.to_string()))
        }
    }
}

fn pings<P: Platform>(platform: &Arc<P>) -> Ping {
    let platform = platform.clone();
    Arc::new(move |address, ttl, timeout_ms| platform.echo(address, ttl, timeout_ms))
}

fn store_in_memory(route: &[Target]) -> Store {
    let mut store = Store::in_memory().expect("a database in memory always opens");
    let mut prepare = || {
        store.set_targets(route)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Record;
    use crate::sim::{targets, Pretend};

    /// All there is, once the last minutes are summarized too.
    fn everything(store: &mut Store, now: i64) -> String {
        store.flush(now + 120_000).unwrap();
        let (from, to) = (0, i64::MAX);
        format!(
            "{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}",
            store.known_targets(),
            store.samples(from, to),
            store.minutes(from, to),
            store.incidents(1_000),
            store.moments(1_000),
            store.loads(from, to),
            store.traffic(from, to),
            store.games(1_000),
            store.matches(1_000),
            store.gaps(1_000),
        )
    }

    /// Nobody hands the day over here before the test does, however long that takes.
    #[test]
    fn the_first_answer_does_not_wait_for_the_pretended_day() {
        let (sender, inbox) = channel();
        let begin = Instant::now();
        let events = Events { sender, begin };
        let platform = Arc::new(Pretend::new(1, events.clone()));
        let route = targets(true, true);
        let mut runner = Runner::new(&platform, &events, &Storage::Memory(route.clone()));

        // What is usual is known already, so that a slow line is not taken for it.
        let stations = runner.status().snapshot.stations;
        assert_eq!(stations.len(), route.len());
        assert!(stations.iter().all(|s| s.baseline_us.is_some()));

        // What is measured meanwhile is not lost, and whoever asks for it sees all or nothing.
        let measured = |now| {
            Effect::Store(Record::Sample(Sample {
                ts: now + 1,
                target: 2,
                outcome: Outcome::Reply { rtt_us: 1_234 },
                large: false,
            }))
        };
        let (answer, wait) = channel();
        let ask = move |store: &mut Store| {
            // The long absence tells when the day ended.
            let gaps = store.gaps(10).unwrap();
            let absence = gaps.iter().find(|g| g.reason == GapReason::AppClosed);
            let now = absence.unwrap().start + 1_200 * 60_000;
            answer.send((now, everything(store, now))).unwrap();
        };
        runner.handle(Event::Query(Box::new(ask)));
        assert!(wait.try_recv().is_err());
        let day = loop {
            let event = inbox.recv_timeout(Duration::from_secs(120)).unwrap();
            if let Event::Day(..) = event {
                break event;
            }
        };
        let now = runner.clock.now().wall;
        runner.carry_out(vec![measured(now)]);
        runner.flush(runner.clock.now());
        assert!(wait.try_recv().is_err());
        runner.handle(day);
        let (begun, found) = wait.try_recv().unwrap();

        let mut alone = store_in_memory(&route);
        day::record(&mut alone, begun, &|| true).unwrap();
        alone.apply(measured(now));
        assert!(found == everything(&mut alone, begun), "it is another day");
    }

    #[test]
    fn nobody_goes_on_with_a_day_that_is_not_wanted_any_more() {
        let route = Storage::Memory(targets(false, true));
        let monitor = Monitor::start(route, |events| Pretend::new(1, events));
        assert!(monitor.status().is_some());
        // Whatever still runs in the background holds on to it.
        let platform = Arc::downgrade(&monitor.platform);
        drop(monitor);
        let end = Instant::now() + Duration::from_secs(60);
        while platform.strong_count() > 0 {
            assert!(Instant::now() < end, "it never ends");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
