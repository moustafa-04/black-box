//! Runs only on a real Windows. The PC's own loopback addresses stand in for the devices on the
//! route, because they always answer, and addresses reserved for documentation never do.
#![cfg(windows)]

use lagsight_core::diagnosis::Note;
use lagsight_core::engine::State;
use lagsight_core::model::{LinkState, Outcome, Role, Target};
use lagsight_core::route::Echo;
use lagsight_core::runner::{Listening, Monitor, Platform, Status, Storage};
use lagsight_core::schedule::Mode;
use lagsight_core::store::Store;
use lagsight_platform::Windows;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const NOWHERE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("lagsight-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn target(role: Role, address: Ipv4Addr) -> Target {
    Target {
        id: 0,
        role,
        name: role.as_str().to_owned(),
        address,
        via_ttl: None,
        answers_ping: true,
    }
}

/// Starts the real monitor on a route that was confirmed earlier.
fn start(folder: &Folder, targets: &[Target]) -> Monitor {
    // It belongs to the network that this PC is on. On another one it would not count.
    let link = with_platform(|windows| windows.link());
    let mut store = Store::open(&folder.0.join("lagsight.db")).unwrap();
    store.enter_network(link.network, link.gateway).unwrap();
    store.set_targets(targets).unwrap();
    store.set_local_setting("route_confirmed", "1").unwrap();
    drop(store);
    let monitor = Monitor::start(Storage::Folder(folder.0.clone()), Windows::new);
    monitor.set_mode(Mode::Match);
    monitor
}

#[track_caller]
fn wait_for(monitor: &Monitor, seconds: u64, what: impl Fn(&Status) -> bool) -> Status {
    let end = Instant::now() + Duration::from_secs(seconds);
    loop {
        let status = monitor.status().expect("the monitor answers");
        if what(&status) {
            return status;
        }
        assert!(Instant::now() < end, "it never happened: {status:#?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The platform alone, borrowed from a monitor that has nothing to do.
fn with_platform<T: Send + 'static>(ask: impl FnOnce(&Windows) -> T + Send + 'static) -> T {
    let folder = Folder::new(&format!("platform-{:?}", std::thread::current().id()));
    let (send, receive) = std::sync::mpsc::channel();
    let _monitor = Monitor::start(Storage::Folder(folder.0.clone()), |events| {
        let windows = Windows::new(events);
        send.send(ask(&windows)).unwrap();
        windows
    });
    receive.recv().unwrap()
}

fn all_local() -> [Target; 4] {
    let local = |last| Ipv4Addr::new(127, 0, 0, last);
    [
        target(Role::Router, local(1)),
        target(Role::Provider, local(2)),
        target(Role::Internet, local(3)),
        target(Role::Internet, local(4)),
    ]
}

/// Every stored ping so far, in microseconds, shortest first.
fn stored_pings(monitor: &Monitor) -> Vec<u32> {
    let samples = monitor
        .query(|store| store.samples(0, i64::MAX).unwrap())
        .unwrap();
    let mut rtts: Vec<u32> = samples
        .iter()
        .filter(|s| s.target != 1)
        .map(|s| match s.outcome {
            Outcome::Reply { rtt_us } => rtt_us,
            Outcome::Lost(cause) => panic!("lost a loopback ping: {cause:?}"),
        })
        .collect();
    rtts.sort_unstable();
    println!(
        "{} pings, median {} us, 99% under {} us, worst {} us",
        rtts.len(),
        rtts[rtts.len() / 2],
        rtts[rtts.len() * 99 / 100],
        rtts[rtts.len() - 1]
    );
    rtts
}

#[test]
fn windows_knows_which_network_this_is() {
    let [one, other] = with_platform(|windows| [windows.link(), windows.link()]);
    assert_eq!(one.state, LinkState::Up);
    assert!(one.network.is_some(), "{one:?}");
    assert_eq!(one.network, other.network);
}

#[test]
fn pings_reach_the_storage_with_fine_times() {
    let folder = Folder::new("loopback");
    let monitor = start(&folder, &all_local());
    wait_for(&monitor, 20, |s| s.snapshot.state == State::Healthy);
    std::thread::sleep(Duration::from_secs(8));
    let rtts = stored_pings(&monitor);
    // 4 + 4 + 2 + 2 probes per second.
    assert!(rtts.len() > 80, "only {} pings", rtts.len());
    let median = rtts[rtts.len() / 2];
    assert!((1..5_000).contains(&median), "{median} us");
}

/// A game that keeps every core busy must not look like a slow network.
#[test]
fn a_busy_processor_does_not_look_like_lag() {
    let folder = Folder::new("busy");
    let busy = Arc::new(AtomicBool::new(true));
    let cores = std::thread::available_parallelism().unwrap().get();
    for _ in 0..cores * 2 {
        let busy = busy.clone();
        std::thread::spawn(move || {
            while busy.load(Ordering::Relaxed) {
                std::hint::spin_loop();
            }
        });
    }
    let monitor = start(&folder, &all_local());
    wait_for(&monitor, 20, |s| s.snapshot.state == State::Healthy);
    std::thread::sleep(Duration::from_secs(10));
    let status = monitor.status().unwrap();
    let rtts = stored_pings(&monitor);
    busy.store(false, Ordering::Relaxed);
    assert_eq!(status.snapshot.state, State::Healthy, "{status:#?}");
    assert!(rtts.len() > 100, "only {} pings", rtts.len());
    let nearly_all = rtts[rtts.len() * 98 / 100];
    assert!(nearly_all < 10_000, "{nearly_all} us");
}

#[test]
fn a_device_that_never_answers_is_only_silent() {
    let folder = Folder::new("silent");
    let monitor = start(
        &folder,
        &[
            target(Role::Router, Ipv4Addr::LOCALHOST),
            target(Role::Provider, NOWHERE),
            target(Role::Internet, Ipv4Addr::new(127, 0, 0, 3)),
            target(Role::Internet, Ipv4Addr::new(127, 0, 0, 4)),
        ],
    );
    let status = wait_for(&monitor, 30, |s| {
        s.snapshot.state == State::Healthy && !s.snapshot.notes.is_empty()
    });
    assert!(matches!(
        status.snapshot.notes[..],
        [Note::IgnoresPing { .. }]
    ));
}

/// GitHub's machines have working internet but drop every ping that leaves them.
#[test]
fn blocked_pings_with_a_working_web_are_recognized() {
    let folder = Folder::new("blocked");
    let monitor = start(
        &folder,
        &[
            target(Role::Router, Ipv4Addr::LOCALHOST),
            target(Role::Internet, NOWHERE),
            target(Role::Internet, Ipv4Addr::new(198, 51, 100, 1)),
        ],
    );
    let status = wait_for(&monitor, 40, |s| s.snapshot.state == State::PingBlocked);
    println!("{}", status.headline.title);
    assert!(monitor
        .query(|store| store.incidents(10).unwrap())
        .unwrap()
        .is_empty());
}

#[test]
fn the_network_connection_is_described() {
    let link = with_platform(|w| w.link());
    println!("{link:?}");
    assert_eq!(link.state, LinkState::Up);
    assert!(link.gateway.is_some());
}

#[test]
fn names_are_looked_up() {
    let took = with_platform(|w| [w.resolve(), w.resolve(), w.resolve()]);
    println!("{took:?} us");
    assert!(took.iter().all(Option::is_some));
}

#[test]
fn a_single_ping_waits_for_its_answer() {
    let (near, nowhere) = with_platform(|w| {
        (
            w.echo(Ipv4Addr::LOCALHOST, None, 1_000),
            w.echo(NOWHERE, None, 300),
        )
    });
    assert!(matches!(near, Echo::Reply { rtt_us } if rtt_us < 100_000));
    assert_eq!(nowhere, Echo::Nothing);
}

/// Shows what the route looks like here. There is nothing to insist on: these machines are not
/// somebody's home.
#[test]
fn exploring_the_route_ends() {
    let folder = Folder::new("explores");
    let started = Instant::now();
    let monitor = Monitor::start(Storage::Folder(folder.0.clone()), Windows::new);
    monitor.trace();
    let found = loop {
        assert!(started.elapsed() < Duration::from_secs(20));
        if let Some(route) = monitor.status().unwrap().route {
            break route;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    println!("{found:#?} in {:?}", started.elapsed());
    assert!(!found.hops.is_empty());
}

#[test]
fn the_work_of_a_program_is_counted() {
    let (before, after, asked) = with_platform(|windows| {
        let start = Instant::now();
        let before = windows.counters().expect("Windows tells what runs");
        let asked = start.elapsed();
        while start.elapsed() < Duration::from_secs(1) {
            std::hint::spin_loop();
        }
        (before, windows.counters().unwrap(), asked)
    });
    println!("{} programs, asked within {asked:?}", before.programs.len());
    assert!(before.game().is_none());
    let own = |counters: &lagsight_core::pc::Counters| {
        let id = std::process::id();
        counters.programs.iter().find(|p| p.id == id).cloned()
    };
    let (own_before, own_after) = (own(&before).unwrap(), own(&after).unwrap());
    let path = std::env::current_exe().unwrap();
    assert_eq!(own_after.name, path.file_name().unwrap().to_str().unwrap());
    // In units of 100 nanoseconds, like the time of the processors.
    let worked = (own_after.time - own_before.time) as f64 / 1e7;
    let passed = (after.time - before.time) as f64 / 1e7;
    let processors = std::thread::available_parallelism().unwrap().get() as f64;
    // Other tests may have left something to do.
    assert!(
        worked > 0.5 && worked < passed,
        "{worked} of {passed} seconds"
    );
    let each = passed / processors;
    assert!((0.8..1.3).contains(&each), "{each} seconds each");
    assert!(after.idle >= before.idle);
}

/// Stands in for the game, which is known by its name alone.
#[test]
#[ignore = "the next test starts it"]
fn a_game() {
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn during_a_game_the_app_looks_for_the_service() {
    let folder = Folder::new("game");
    let program = folder.0.join("Overwatch.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let monitor = start(&folder, &[]);
    let status = wait_for(&monitor, 5, |_| true);
    assert_eq!((status.game, status.listening), (None, Listening::Off));

    let mut game = Command::new(&program)
        .args(["a_game", "--exact", "--ignored"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let status = wait_for(&monitor, 10, |s| s.listening != Listening::Off);
    let _ = game.kill();
    let _ = game.wait();
    // Nobody has installed it here.
    assert_eq!(status.listening, Listening::Missing);
    assert_eq!(status.game.map(|g| g.ids), Some(vec![game.id()]));
    wait_for(&monitor, 10, |s| {
        s.game.is_none() && s.listening == Listening::Off
    });
}
