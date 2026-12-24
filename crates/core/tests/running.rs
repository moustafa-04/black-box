//! The whole core in real time: threads, storage and the pretend network together.

use blackbox_core::diagnosis::Segment;
use blackbox_core::engine::State;
use blackbox_core::model::{GapReason, Role};
use blackbox_core::runner::{Monitor, Status, Storage};
use blackbox_core::schedule::Mode;
use blackbox_core::sim::{Fault, Pretend, PROVIDER, ROUTER};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("blackbox-{name}-{}", std::process::id()));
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

    let status = wait_for(&monitor, 15, |s| s.snapshot.state == State::Healthy);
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
        s.headline.title == "النت مقطوع، والمشكلة من المزوّد"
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
