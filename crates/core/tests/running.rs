//! The whole core in real time: threads, storage and the pretend network together.

use lagsight_core::diagnosis::Segment;
use lagsight_core::engine::State;
use lagsight_core::model::{GapReason, NetworkMark, Role};
use lagsight_core::runner::{Listening, Monitor, Status, Storage};
use lagsight_core::schedule::Mode;
use lagsight_core::sim::{Activity, Fault, Pretend, GAME, PROVIDER, ROUTER};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// These tests run in real time, and each has many threads. Side by side on a small machine they would
/// hold each other up. So whoever has a folder is the only one.
struct Folder(PathBuf, #[allow(dead_code)] MutexGuard<'static, ()>);

impl Folder {
    fn new(name: &str) -> Folder {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let alone = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        let path = std::env::temp_dir().join(format!("lagsight-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path, alone)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start(folder: &Folder) -> (Monitor, Pretend) {
    let mut network = None;
    let monitor = Monitor::start(Storage::Folder(folder.0.clone()), |events| {
        let pretend = Pretend::new(1, events);
        network = Some(pretend.clone());
        pretend
    });
    (monitor, network.unwrap())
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
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_first_run_finds_the_route_and_a_second_one_remembers_it() {
    let folder = Folder::new("running");
    let (monitor, network) = start(&folder);
    monitor.set_mode(Mode::Match);

    // It measures from the start, whether the route is known already or not.
    let known = |s: &Status| {
        let mut stations = s.snapshot.stations.iter();
        stations.any(|s| s.target.role == Role::Provider)
    };
    let status = wait_for(&monitor, 15, |s| {
        s.snapshot.state == State::Healthy && known(s)
    });
    assert_eq!(status.headline.title, "ممتاز");
    assert!(!status.route_confirmed);
    assert_eq!(status.storage_error, None);
    let mut targets: Vec<_> = status
        .snapshot
        .stations
        .iter()
        .map(|s| s.target.clone())
        .collect();
    let found: Vec<_> = targets.iter().map(|t| (t.role, t.address)).collect();
    assert_eq!(
        found[..2],
        [(Role::Router, ROUTER), (Role::Provider, PROVIDER)]
    );

    targets[1].name = "جهاز المزوّد".into();
    monitor.save_route(targets);
    network.network().faults.push(Fault::Cut(Segment::Provider));
    wait_for(&monitor, 15, |s| {
        s.headline.title == "الإنترنت مقطوع، والمشكلة من المزوّد"
    });
    network.network().faults.clear();
    monitor.stop();

    let (monitor, _network) = start(&folder);
    let status = wait_for(&monitor, 15, |s| s.snapshot.state != State::Waking);
    assert!(status.route_confirmed);
    assert_eq!(status.snapshot.stations[1].target.name, "جهاز المزوّد");
    let (incidents, gaps, samples) = monitor
        .query(|store| {
            (
                store.incidents(10).unwrap(),
                store.gaps(10).unwrap(),
                store.samples(0, i64::MAX).unwrap().len(),
            )
        })
        .unwrap();
    assert_eq!(incidents.len(), 1, "{incidents:#?}");
    assert!(incidents[0].end.is_some(), "stopping ends what is running");
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert_eq!(gaps[0].reason, GapReason::AppClosed);
    assert!(samples > 20);
}

#[test]
fn the_route_is_found_soon_after_an_outage_that_was_there_at_the_start() {
    let folder = Folder::new("outage");
    let mut network = None;
    let monitor = Monitor::start(Storage::Folder(folder.0.clone()), |events| {
        let pretend = Pretend::new(1, events);
        let cut = Fault::Cut(Segment::RouterProvider);
        pretend.network().faults.push(cut);
        network = Some(pretend.clone());
        pretend
    });
    let status = wait_for(&monitor, 15, |s| s.route.is_some());
    assert!(!status.route.unwrap().complete);
    std::thread::sleep(Duration::from_secs(3));
    network.unwrap().network().faults.clear();
    // Without a sign from outside it would look every half a minute only.
    let status = wait_for(&monitor, 15, |s| s.route.as_ref().unwrap().complete);
    let mut stations = status.snapshot.stations.iter();
    assert!(stations.any(|s| s.target.address == PROVIDER));
}

#[test]
fn every_network_has_a_route_and_habits_of_its_own() {
    let folder = Folder::new("networks");
    let mark = |name: &str| Some(NetworkMark::of(name.as_bytes()));
    let mut network = None;
    let monitor = Monitor::start(Storage::Folder(folder.0.clone()), |events| {
        let pretend = Pretend::new(1, events);
        pretend.network().mark = mark("home");
        network = Some(pretend.clone());
        pretend
    });
    let network = network.unwrap();
    let ids = |s: &Status| -> Vec<_> { s.snapshot.stations.iter().map(|s| s.target.id).collect() };
    let whole = |s: &Status| s.route.as_ref().is_some_and(|r| r.complete);

    // At home the user confirms the route and gives the router a name.
    let status = wait_for(&monitor, 15, whole);
    assert!(!status.settled);
    let stations = status.snapshot.stations.into_iter();
    let mut route: Vec<_> = stations.map(|s| s.target).collect();
    route[0].name = "mine".to_owned();
    monitor.save_route(route);
    let home = wait_for(&monitor, 5, |s| s.route_confirmed);
    std::thread::sleep(Duration::from_secs(3));

    // Then the PC goes to a place where the router has the same address, and all is slower.
    network.network().mark = mark("cafe");
    let slower = Fault::Delay(Segment::RouterProvider, 150.0);
    network.network().faults.push(slower);
    let there = wait_for(&monitor, 15, |s| !s.route_confirmed && whole(s));
    assert!(there.settled, "it would ask everything again");
    assert_ne!(there.snapshot.stations[0].target.name, "mine");
    assert!(ids(&there).iter().all(|id| !ids(&home).contains(id)));
    let end = Instant::now() + Duration::from_secs(12);
    while Instant::now() < end {
        let status = monitor.status().unwrap();
        assert!(status.snapshot.finding.is_none(), "{status:#?}");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(monitor.status().unwrap().snapshot.state, State::Healthy);

    // Back at home everything is as it was. While Windows does not know the router again yet,
    // nothing changes.
    network.network().faults.clear();
    network.network().mark = None;
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(ids(&monitor.status().unwrap()), ids(&there));
    network.network().mark = mark("home");
    let back = wait_for(&monitor, 5, |s| s.route_confirmed);
    assert_eq!(ids(&back), ids(&home));
    assert_eq!(back.snapshot.stations[0].target.name, "mine");
    let incidents = monitor.query(|store| store.incidents(10).unwrap());
    assert_eq!(incidents, Some(Vec::new()));
}

#[test]
fn match_mode_comes_and_goes_with_the_game() {
    let folder = Folder::new("game");
    let (monitor, pc) = start(&folder);
    let mode = |wanted: Mode| wait_for(&monitor, 10, |s| s.snapshot.mode == wanted);
    assert_eq!(mode(Mode::Normal).game, None);
    // By hand it can be had without the game.
    monitor.set_mode(Mode::Match);
    std::thread::sleep(Duration::from_millis(2_500));
    assert_eq!(mode(Mode::Match).game, None);
    monitor.set_mode(Mode::Normal);
    mode(Mode::Normal);

    pc.set_activity(Activity::PLAYING);
    assert!(mode(Mode::Match).game.is_some());
    // Whoever switches it off means it, until the game is started again.
    monitor.set_mode(Mode::Normal);
    std::thread::sleep(Duration::from_millis(2_500));
    assert!(mode(Mode::Normal).game.is_some());
    pc.set_activity(Activity::IDLE);
    wait_for(&monitor, 10, |s| s.game.is_none());
    pc.set_activity(Activity::PLAYING);
    mode(Mode::Match);
    pc.set_activity(Activity::IDLE);
    assert_eq!(mode(Mode::Normal).game, None);

    let games = monitor.query(|store| store.games(10).unwrap()).unwrap();
    assert_eq!(games.len(), 2, "{games:?}");
    assert!(games.iter().all(|(_, end)| end.is_some()));
}

#[test]
fn a_game_that_hangs_does_not_stand_in_the_way_of_the_next_one() {
    let folder = Folder::new("hangs");
    let (monitor, pc) = start(&folder);
    let run = |games| {
        pc.set_activity(Activity {
            games,
            ..Activity::PLAYING
        });
        let ready = |s: &Status| s.game.as_ref().is_some_and(|g| g.ids.len() == games);
        wait_for(&monitor, 10, ready)
    };
    let first = run(1).game.unwrap();
    monitor.set_mode(Mode::Normal);
    let status = run(2);
    // Match mode comes with every start.
    assert_eq!(status.snapshot.mode, Mode::Match);
    let both = status.game.unwrap();
    assert_eq!((both.ids[0], both.since), (first.ids[0], first.since));

    monitor.set_mode(Mode::Normal);
    let status = run(1);
    // It does not come because the old one is gone at last.
    assert_eq!(status.snapshot.mode, Mode::Normal);
    assert_eq!(status.game.unwrap().ids, both.ids[1..]);
    let games = monitor.query(|store| store.games(10).unwrap()).unwrap();
    assert_eq!(games.len(), 1, "{games:?}");
}

#[test]
fn with_another_game_only_the_line_is_measured() {
    let folder = Folder::new("other");
    let (monitor, pc) = start(&folder);
    let other = Activity {
        others: 1,
        ..Activity::IDLE
    };
    pc.set_activity(other.clone());
    let status = wait_for(&monitor, 10, |s| s.game.is_some());
    let game = status.game.unwrap();
    assert_eq!((game.name, game.main), ("Counter-Strike 2", false));
    assert_eq!(status.snapshot.mode, Mode::Match);
    // The service would have reported a server by now.
    std::thread::sleep(Duration::from_secs(8));
    let status = monitor.status().unwrap();
    assert_eq!(status.listening, Listening::Unsupported);
    assert_eq!(status.snapshot.server, None);

    // The one that the app is made for takes over, and gives way again.
    pc.set_activity(Activity {
        others: 1,
        ..Activity::PLAYING
    });
    let status = wait_for(&monitor, 15, |s| s.snapshot.server.is_some());
    assert!(status.game.unwrap().main);
    assert_eq!(status.listening, Listening::Works);
    pc.set_activity(other);
    let status = wait_for(&monitor, 10, |s| s.listening == Listening::Unsupported);
    assert_eq!(status.snapshot.server, None);
    assert_eq!(status.snapshot.mode, Mode::Match);
    pc.set_activity(Activity::IDLE);
    let status = wait_for(&monitor, 10, |s| s.game.is_none());
    assert_eq!(status.snapshot.mode, Mode::Normal);
    let games = monitor.query(|store| store.games(10).unwrap()).unwrap();
    assert_eq!(games.len(), 3, "{games:?}");
}

#[test]
fn the_game_server_is_found_and_measured_while_the_game_runs() {
    let folder = Folder::new("server");
    let (monitor, pc) = start(&folder);
    let status = wait_for(&monitor, 5, |s| !s.snapshot.stations.is_empty());
    assert_eq!(status.listening, Listening::Off);
    let measured = |s: &Status| {
        let mut all = s.snapshot.stations.iter();
        all.any(|s| s.target.address == GAME && s.figures.median_us.is_some())
    };
    assert!(!measured(&status));

    pc.set_activity(Activity::PLAYING);
    let status = wait_for(&monitor, 10, measured);
    assert_eq!(status.listening, Listening::Works);
    let server = status.snapshot.server.unwrap();
    assert_eq!(*server.address.ip(), GAME);
    // Looking for the devices at home again does not touch it.
    let known = status.snapshot.stations.iter().map(|s| s.target.clone());
    monitor.save_route(known.filter(|t| t.role != Role::Game).collect());
    let status = wait_for(&monitor, 5, |s| s.route_confirmed);
    assert!(measured(&status), "{status:#?}");

    pc.set_activity(Activity::IDLE);
    let status = wait_for(&monitor, 10, |s| s.game.is_none());
    assert_eq!(status.listening, Listening::Off);
    assert_eq!(status.snapshot.server, None);
    assert!(!measured(&status));
    let stored = monitor.query(|store| (store.matches(10).unwrap(), store.targets().unwrap()));
    let (matches, targets) = stored.unwrap();
    assert_eq!(matches.len(), 1, "{matches:?}");
    assert_eq!(*matches[0].server.ip(), GAME);
    assert!(targets.iter().all(|t| t.role != Role::Game));
}

#[test]
fn a_download_shows_up_with_its_program() {
    let folder = Folder::new("download");
    let (monitor, pc) = start(&folder);
    pc.set_activity(Activity {
        down_kbps: 52_000.0,
        loads: "steam.exe",
        ..Activity::IDLE
    });
    let status = wait_for(&monitor, 10, |s| {
        let load = s.snapshot.load.as_ref();
        load.is_some_and(|l| l.down_kbps > 50_000.0)
    });
    let load = status.snapshot.load.unwrap();
    assert_eq!(load.heaviest.unwrap().program, "steam.exe");
    monitor.mark();
    let status = wait_for(&monitor, 10, |s| {
        let moment = s.snapshot.moment.as_ref();
        moment.is_some_and(|m| m.verdict.is_some())
    });
    let moments = monitor.query(|store| store.moments(10).unwrap()).unwrap();
    assert_eq!(moments, [status.snapshot.moment.unwrap()]);
    let loads = monitor.query(|store| store.loads(0, i64::MAX).unwrap());
    assert!(!loads.unwrap().is_empty());
}

#[test]
fn long_questions_are_answered_beside_the_measurements() {
    let folder = Folder::new("beside");
    let (monitor, _network) = start(&folder);
    let status = wait_for(&monitor, 15, |s| s.snapshot.state == State::Healthy);
    let id = status.snapshot.stations[0].target.id;
    let before = monitor
        .read(move |store| {
            std::thread::sleep(Duration::from_millis(1_500));
            assert!(store.set_setting("written", "by the reader").is_err());
            store.samples(0, i64::MAX).unwrap()
        })
        .unwrap();
    assert!(before.iter().any(|s| s.target == id));
    // Nobody waited for it, and nothing was missed.
    let status = monitor.status().unwrap();
    assert_eq!(status.snapshot.state, State::Healthy);
    let gaps = monitor.query(|store| store.gaps(10).unwrap()).unwrap();
    assert!(gaps.is_empty(), "{gaps:?}");
    let recent = before.iter().map(|s| s.ts).max().unwrap();
    let after = monitor.read(move |store| store.samples(recent, i64::MAX).unwrap());
    assert!(after.unwrap().len() > 3);
}

#[test]
fn what_is_only_in_memory_can_be_asked_too() {
    let monitor = Monitor::start(Storage::Memory(Vec::new()), |events| {
        Pretend::new(2, events)
    });
    wait_for(&monitor, 15, |s| s.snapshot.state == State::Healthy);
    let samples = monitor.read(|store| store.samples(0, i64::MAX).unwrap());
    assert!(!samples.unwrap().is_empty());
}
