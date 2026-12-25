//! The day that every simulation has behind it, so that there is something to look back at.

use blackbox_core::day;
use blackbox_core::diagnosis::Level;
use blackbox_core::review;
use blackbox_core::sim::targets;
use blackbox_core::store::{Store, DAY_MS};
use blackbox_core::timeline::{self, Absence, Lane};

const NOW: i64 = 1_800_000_000_000;

fn pretended(middle: bool) -> Store {
    let mut store = Store::in_memory().unwrap();
    store.set_targets(&targets(middle, true)).unwrap();
    day::record(&mut store, NOW).unwrap();
    store
}

#[test]
fn there_is_something_of_everything() {
    for middle in [false, true] {
        let store = pretended(middle);
        let day = timeline::read(&store, NOW - DAY_MS, NOW, 5 * 60_000, NOW).unwrap();
        let cable = match middle {
            true => Lane::MiddleProvider,
            false => Lane::RouterProvider,
        };
        for lane in [
            Lane::Pc,
            Lane::PcRouter,
            cable,
            Lane::Provider,
            Lane::Game,
            Lane::Dns,
        ] {
            let there = day.spans.iter().any(|span| span.lanes.contains(&lane));
            assert!(there, "nothing in {lane:?}");
        }
        assert!(day.spans.iter().any(|s| s.level == Level::High));
        assert!(day.spans.iter().any(|s| s.level == Level::Low));
        assert_eq!(day.flags.len(), 7);
        assert_eq!(day.games.len(), 3);
        assert!(day.voids.iter().all(|v| v.kind == Absence::Off));
        assert_eq!(day.voids.len(), 2);
        // Without a break up to now.
        assert!(day.points.last().unwrap().at >= NOW - 5 * 60_000);
    }
}

#[test]
fn each_match_says_something_else() {
    let reviews = review::reviews(&pretended(true), NOW, 20).unwrap();
    let said: Vec<&str> = reviews.iter().map(|r| r.conclusion.as_str()).collect();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[0].starts_with("5 لحظات لاق، 4 منها بين"));
    assert_eq!(said[1], "3 لحظات لاق، كلها من سيرفر اللعبة أو طريقه");
    assert_eq!(said[2], "لا لحظات لاق");
}
