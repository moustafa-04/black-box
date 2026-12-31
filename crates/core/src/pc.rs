//! What this PC itself is doing: how busy its processors are, how much it sends and receives, and
//! which programs are behind that. A busy PC feels like a bad line, and a download makes a good
//! line slow.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

/// The program of the game that the app is made for.
pub const GAME: &str = "Overwatch.exe";

/// A game that match mode knows.
#[derive(Debug, PartialEq, Eq)]
pub struct Title {
    pub name: &'static str,
    /// Its programs, any of which means that it runs.
    pub programs: &'static [&'static str],
}

/// Overwatch comes first, so it counts if another one runs too. With the others only the line is
/// measured: nobody has tried the service with them, and some guard themselves strictly.
pub const TITLES: &[Title] = &[
    title("Overwatch", &[GAME]),
    title("Valorant", &["VALORANT-Win64-Shipping.exe"]),
    title("Call of Duty", &["cod.exe"]),
    title("Counter-Strike 2", &["cs2.exe"]),
    title("Fortnite", &["FortniteClient-Win64-Shipping.exe"]),
    title("Apex Legends", &["r5apex.exe", "r5apex_dx12.exe"]),
    title("Marvel Rivals", &["Marvel-Win64-Shipping.exe"]),
    title("Rainbow Six Siege", &["RainbowSix.exe"]),
    title("PUBG", &["TslGame.exe"]),
    title("Battlefield 6", &["bf6.exe"]),
    title("League of Legends", &["League of Legends.exe"]),
    title("Dota 2", &["dota2.exe"]),
    title("Rocket League", &["RocketLeague.exe"]),
    title("EA Sports FC 26", &["FC26.exe"]),
];

const fn title(name: &'static str, programs: &'static [&'static str]) -> Title {
    Title { name, programs }
}

impl Title {
    fn is(&self, program: &str) -> bool {
        self.programs
            .iter()
            .any(|p| p.eq_ignore_ascii_case(program))
    }

    /// The service, the small window and the key are made for this one.
    pub fn is_main(&self) -> bool {
        self.is(GAME)
    }
}

/// As long as the longest diagnosis window.
const KEEP_MS: i64 = 905_000;
/// Two looks further apart than this say nothing about now.
const STALE_MS: i64 = 10_000;
/// What was measured about the programs is renewed every second.
const FRESH_MS: i64 = 3_000;

/// Less traffic than this is not worth naming a program for.
const NOTABLE_KBPS: f64 = 500.0;
/// What a program moves is only taken for network traffic if it comes close to what went through
/// the network, as a share of that. A local proxy moves everything twice.
const PLAUSIBLE: std::ops::RangeInclusive<f64> = 0.4..=2.5;

/// This much more traffic than before can fill a home line.
const HEAVY_DOWN_KBPS: f64 = 1_500.0;
const HEAVY_UP_KBPS: f64 = 500.0;
/// A game and a voice chat need less than this.
const LIGHT_DOWN_KBPS: f64 = 700.0;
const LIGHT_UP_KBPS: f64 = 350.0;
/// The time before a fault that it is compared with, without the seconds right before it.
const BEFORE_MS: i64 = 60_000;
const EDGE_MS: i64 = 3_000;
const LATELY_MS: i64 = 30_000;
/// If this PC moved so many times as much a while ago and the line stayed fast, the traffic of now
/// cannot have filled it. On a fast line, an ordinary web page is more than a home line can carry
/// elsewhere.
const CARRIED: f64 = 5.0;

/// The processors have nothing left to give.
const BUSY_PCT: f64 = 95.0;
/// The first and the last look at a stretch are this far apart. A shorter one is over before a
/// game suffers.
const STRETCH_MS: std::ops::RangeInclusive<i64> = 3_500..=4_500;
/// If this app itself had to wait so long for a processor, so had the game.
const STOOD_STILL_MS: u32 = 150;

/// What Windows has counted since the PC or a program started.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counters {
    /// The time of all processors together, and how much of it they had nothing to do.
    pub time: u64,
    pub idle: u64,
    /// Tells the network adapters apart, because each one counts for itself.
    pub adapter: u64,
    pub received: u64,
    pub sent: u64,
    pub programs: Vec<Program>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Program {
    pub id: u32,
    pub name: String,
    /// Processor time, in the same unit as that of the PC.
    pub time: u64,
    /// Bytes that went neither to a file nor came from one. Most of them are network traffic.
    pub moved: u64,
}

impl Counters {
    /// The game that runs, and its process ids. One that hangs may still be there when the next one
    /// begins.
    pub fn game(&self) -> Option<(&'static Title, Vec<u32>)> {
        TITLES.iter().find_map(|title| {
            let programs = self.programs.iter().filter(|p| title.is(&p.name));
            let ids: Vec<u32> = programs.map(|p| p.id).collect();
            (!ids.is_empty()).then_some((title, ids))
        })
    }
}

/// A program and how much of something it uses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub program: String,
    pub amount: f64,
}

/// What the PC did between two looks.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Load {
    /// Of all processors together.
    pub cpu_pct: f64,
    /// The program that uses most of it, apart from the game.
    pub busiest: Option<Share>,
    pub down_kbps: f64,
    pub up_kbps: f64,
    /// The program that uses most of the network.
    pub heaviest: Option<Share>,
    /// Whether that was measured and not guessed.
    pub exact: bool,
    /// The longest time that this app had to wait for a processor.
    pub late_ms: u32,
}

impl Load {
    /// The PC did nothing at all for a while.
    pub fn stood_still(&self) -> bool {
        self.late_ms >= STOOD_STILL_MS
    }

    /// The program that keeps the processors busy, unless it is the game itself.
    pub fn culprit(&self) -> Option<&str> {
        let share = self.busiest.as_ref()?;
        (share.amount >= 10.0).then_some(share.program.as_str())
    }
}

/// The network traffic of every program, as the optional service has measured it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Measured {
    /// How long that took.
    pub passed_ms: i64,
    /// The process id of each program, and the bytes that it received and sent.
    pub programs: Vec<(u32, u64, u64)>,
}

/// Turns what Windows counts into what happens right now.
#[derive(Debug, Default)]
pub struct Meter {
    last: Option<(i64, Counters)>,
    measured: Option<(i64, Measured)>,
}

impl Meter {
    /// Takes over what was measured, which is better than any guess for a while.
    pub fn note(&mut self, at: i64, measured: Measured) {
        self.measured = Some((at, measured)).filter(|(_, m)| m.passed_ms > 0);
    }

    /// `None` until there is something to compare with.
    pub fn read(&mut self, at: i64, now: Counters) -> Option<Load> {
        let (then, before) = self.last.replace((at, now))?;
        let now = &self.last.as_ref()?.1;
        let passed = at - then;
        let time = now.time.checked_sub(before.time).filter(|t| *t > 0)?;
        if !(1..=STALE_MS).contains(&passed) || now.adapter != before.adapter {
            return None;
        }
        // Bytes per millisecond, in bits, are kilobits per second.
        let kbps = |bytes: u64| bytes as f64 * 8.0 / passed as f64;
        let (down_kbps, up_kbps) = (
            kbps(now.received.saturating_sub(before.received)),
            kbps(now.sent.saturating_sub(before.sent)),
        );

        let known: HashMap<(u32, &str), &Program> = before
            .programs
            .iter()
            .map(|p| ((p.id, p.name.as_str()), p))
            .collect();
        // Browsers and others consist of many processes with one name.
        let mut spent: HashMap<&str, (u64, u64)> = HashMap::new();
        for program in &now.programs {
            let earlier = known.get(&(program.id, program.name.as_str()));
            let grown = |now: u64, of: fn(&Program) -> u64| {
                // One that is new has done all of it since then.
                now.saturating_sub(earlier.map_or(0, |p| of(p)))
            };
            let sum = spent.entry(&program.name).or_default();
            sum.0 += grown(program.time, |p| p.time);
            sum.1 += grown(program.moved, |p| p.moved);
        }
        let most = |shares: &mut dyn Iterator<Item = Share>| {
            shares.max_by(|a, b| a.amount.total_cmp(&b.amount))
        };
        let share = |program: &str, amount| Share {
            program: program.to_owned(),
            amount,
        };
        let others = spent
            .iter()
            .filter(|(name, _)| !TITLES.iter().any(|t| t.is(name)));
        let busiest = most(
            &mut others.map(|(name, (busy, _))| share(name, 100.0 * *busy as f64 / time as f64)),
        );
        let traffic = down_kbps + up_kbps;
        let fresh = self.measured.as_ref();
        let fresh = fresh.filter(|(noted, _)| at - noted < FRESH_MS);
        let heaviest = match fresh {
            Some((_, measured)) => {
                let programs = now.programs.iter().chain(&before.programs);
                let names: HashMap<u32, &str> = programs.map(|p| (p.id, &p.name[..])).collect();
                let mut moved: HashMap<&str, u64> = HashMap::new();
                for (id, received, sent) in &measured.programs {
                    if let Some(name) = names.get(id) {
                        *moved.entry(name).or_default() += received + sent;
                    }
                }
                let kbps = |bytes: u64| bytes as f64 * 8.0 / measured.passed_ms as f64;
                most(&mut moved.iter().map(|(name, bytes)| share(name, kbps(*bytes))))
            }
            None => most(
                &mut spent
                    .iter()
                    .map(|(name, (_, moved))| share(name, kbps(*moved)))
                    .filter(|s| PLAUSIBLE.contains(&(s.amount / traffic))),
            ),
        };
        Some(Load {
            cpu_pct: 100.0 - 100.0 * now.idle.saturating_sub(before.idle) as f64 / time as f64,
            busiest: busiest.filter(|s| s.amount >= 1.0),
            down_kbps,
            up_kbps,
            heaviest: heaviest.filter(|_| traffic >= NOTABLE_KBPS),
            exact: fresh.is_some(),
            late_ms: 0,
        })
    }
}

/// What this PC sends and receives while the line is slow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub down_kbps: f64,
    pub up_kbps: f64,
    pub program: Option<String>,
    /// Whether the program was measured and not guessed.
    pub exact: bool,
    pub part: Part,
}

/// What this PC has to do with a slow line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// This PC hardly uses it.
    None,
    Unclear,
    /// It got slow when this PC began to use it a lot.
    Cause,
}

/// The loads of the last minutes, oldest first, by monotonic time.
#[derive(Debug, Default)]
pub struct History(VecDeque<(i64, Load)>);

impl History {
    pub fn push(&mut self, at: i64, load: Load) {
        self.0.push_back((at, load));
        while self.0.front().is_some_and(|(t, _)| *t < at - KEEP_MS) {
            self.0.pop_front();
        }
    }

    /// The looks after `from` and up to `to`.
    pub fn between(&self, from: i64, to: i64) -> impl DoubleEndedIterator<Item = &Load> + Clone {
        self.0
            .iter()
            .filter(move |(at, _)| *at > from && *at <= to)
            .map(|(_, load)| load)
    }

    pub fn latest(&self) -> Option<&Load> {
        self.0.back().map(|(_, load)| load)
    }

    /// How this PC used the network between `since`, when the line got slow, and `until`, compared
    /// with before. `troubles` are the times when the line was bad.
    pub fn usage(&self, since: i64, until: i64, troubles: &[(i64, i64)]) -> Option<Usage> {
        let during = self.between(since.max(until - LATELY_MS), until);
        let before = self.between(since - BEFORE_MS, since - EDGE_MS);
        if during.clone().count() < 2 {
            return None;
        }
        let (down_kbps, up_kbps) = (
            average(during.clone(), |l| l.down_kbps)?,
            average(during.clone(), |l| l.up_kbps)?,
        );
        let rose = |during: f64, before: Option<f64>, heavy: f64| match before {
            Some(before) => during >= heavy && during >= 2.0 * before,
            None => during >= 3.0 * heavy,
        };
        let fills =
            |kbps: f64, of: fn(&Load) -> f64| kbps * CARRIED > self.carried(since, troubles, of);
        let down = rose(
            down_kbps,
            average(before.clone(), |l| l.down_kbps),
            HEAVY_DOWN_KBPS,
        ) && fills(down_kbps, |l| l.down_kbps);
        let up = rose(up_kbps, average(before, |l| l.up_kbps), HEAVY_UP_KBPS)
            && fills(up_kbps, |l| l.up_kbps);
        let part = if down || up {
            Part::Cause
        } else if down_kbps < LIGHT_DOWN_KBPS && up_kbps < LIGHT_UP_KBPS {
            Part::None
        } else {
            Part::Unclear
        };
        let heaviest = heaviest(during);
        Some(Usage {
            down_kbps,
            up_kbps,
            exact: heaviest.is_some_and(|l| l.exact),
            program: heaviest.and_then(|l| l.heaviest.as_ref().map(|s| s.program.clone())),
            part,
        })
    }

    /// The most that went over the line before `since` for at least two looks in a row while nothing
    /// was wrong with it.
    fn carried(&self, since: i64, troubles: &[(i64, i64)], of: fn(&Load) -> f64) -> f64 {
        let fine = |at: i64| {
            let near = |(from, to): &(i64, i64)| {
                (from.saturating_sub(EDGE_MS)..=to.saturating_add(EDGE_MS)).contains(&at)
            };
            at <= since - EDGE_MS && !troubles.iter().any(near)
        };
        let looks = self.0.iter().zip(self.0.iter().skip(1));
        let both = looks.filter(|((a, _), (b, _))| fine(*a) && fine(*b));
        both.map(|((_, a), (_, b))| of(a).min(of(b)))
            .fold(0.0, f64::max)
    }

    /// What the PC did, if it stood still or had no time left for anything else.
    pub fn strain(&self, from: i64, to: i64) -> Option<Load> {
        if let Some(still) = self.between(from, to).rfind(|l| l.stood_still()) {
            return Some(still.clone());
        }
        // Idle seconds before and after it do not make up for a stretch with nothing left.
        let looks: Vec<&(i64, Load)> = self
            .0
            .iter()
            .filter(|(at, _)| *at > from && *at <= to)
            .collect();
        let stretches = looks.iter().enumerate().filter_map(|(last, (end, load))| {
            let first = looks.partition_point(|(at, _)| end - at > *STRETCH_MS.end());
            if !STRETCH_MS.contains(&(end - looks[first].0)) {
                return None;
            }
            let stretch = looks[first..=last].iter().map(|(_, l)| l);
            Some((average(stretch, |l| l.cpu_pct)?, load))
        });
        let (cpu_pct, load) = stretches.max_by(|a, b| a.0.total_cmp(&b.0))?;
        (cpu_pct >= BUSY_PCT).then(|| Load {
            cpu_pct,
            ..load.clone()
        })
    }
}

pub fn average<'a>(
    loads: impl Iterator<Item = &'a Load> + Clone,
    of: impl Fn(&Load) -> f64,
) -> Option<f64> {
    let count = loads.clone().count();
    (count > 0).then(|| loads.map(of).sum::<f64>() / count as f64)
}

/// The look at which one program used the network the most.
pub fn heaviest<'a>(loads: impl Iterator<Item = &'a Load>) -> Option<&'a Load> {
    let amount = |l: &Load| l.heaviest.as_ref().map_or(0.0, |s| s.amount);
    loads
        .filter(|l| l.heaviest.is_some())
        .max_by(|a, b| amount(a).total_cmp(&amount(b)))
}

/// The worst of each thing that this PC did at any of these looks.
pub fn most<'a>(looks: impl Iterator<Item = &'a Load> + Clone) -> Option<Load> {
    let busiest = looks.clone();
    let busiest = busiest.max_by(|a, b| a.cpu_pct.total_cmp(&b.cpu_pct))?;
    let heaviest = heaviest(looks.clone());
    Some(Load {
        late_ms: looks.clone().map(|l| l.late_ms).max().unwrap_or(0),
        down_kbps: looks.clone().map(|l| l.down_kbps).fold(0.0, f64::max),
        up_kbps: looks.map(|l| l.up_kbps).fold(0.0, f64::max),
        heaviest: heaviest.and_then(|l| l.heaviest.clone()),
        exact: heaviest.is_some_and(|l| l.exact),
        ..busiest.clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(id: u32, name: &str, time: u64, moved: u64) -> Program {
        Program {
            id,
            name: name.to_owned(),
            time,
            moved,
        }
    }

    /// Eight processors that count in units of 100 ns, as on Windows.
    fn look(second: u64, busy: f64, received: u64, programs: Vec<Program>) -> (i64, Counters) {
        let time = second * 80_000_000;
        let counters = Counters {
            time,
            idle: (time as f64 * (1.0 - busy)) as u64,
            adapter: 1,
            received,
            sent: 0,
            programs,
        };
        (second as i64 * 1_000, counters)
    }

    fn between(a: (i64, Counters), b: (i64, Counters)) -> Option<Load> {
        let mut meter = Meter::default();
        assert_eq!(meter.read(a.0, a.1), None);
        meter.read(b.0, b.1)
    }

    #[test]
    fn a_download_is_put_down_to_its_program() {
        let load = between(
            look(
                10,
                0.25,
                0,
                vec![
                    program(4, "steam.exe", 0, 1_000),
                    program(5, "disk.exe", 0, 0),
                ],
            ),
            look(
                12,
                0.25,
                12_500_000,
                vec![
                    program(4, "steam.exe", 16_000_000, 12_101_000),
                    // Far more than went through the network, so it must be something else.
                    program(5, "disk.exe", 0, 90_000_000),
                ],
            ),
        )
        .unwrap();
        assert!((load.cpu_pct - 25.0).abs() < 0.1, "{load:?}");
        assert!((load.down_kbps - 50_000.0).abs() < 1.0);
        assert_eq!(load.heaviest.unwrap().program, "steam.exe");
        let busiest = load.busiest.unwrap();
        assert_eq!(busiest.program, "steam.exe");
        assert!((busiest.amount - 10.0).abs() < 0.1);
    }

    #[test]
    fn what_the_service_has_measured_is_no_guess() {
        let programs = |moved| {
            vec![
                program(4, "steam.exe", 0, 0),
                program(5, "steam.exe", 0, 0),
                // It copies files, and also has a little to do with the network.
                program(6, "disk.exe", 0, moved),
            ]
        };
        let mut meter = Meter::default();
        let looks = [10, 12, 14, 16].map(|s| look(s, 0.1, s * 5_000_000, programs(s * 5_000_000)));
        let [first, second, third, last] = looks;
        assert_eq!(meter.read(first.0, first.1), None);
        meter.note(
            11_900,
            Measured {
                passed_ms: 1_000,
                programs: vec![
                    (4, 2_000_000, 10_000),
                    (5, 2_990_000, 0),
                    (6, 4_000, 0),
                    (99, 1, 1),
                ],
            },
        );
        let load = meter.read(second.0, second.1).unwrap();
        assert!(load.exact);
        let heaviest = load.heaviest.unwrap();
        assert_eq!(heaviest.program, "steam.exe");
        assert!((heaviest.amount - 40_000.0).abs() < 1.0, "{heaviest:?}");
        // When the service falls silent, the estimate takes its place.
        assert!(meter.read(third.0, third.1).unwrap().exact);
        let load = meter.read(last.0, last.1).unwrap();
        assert!(!load.exact);
        assert_eq!(load.heaviest.unwrap().program, "disk.exe");
    }

    #[test]
    fn the_processes_of_a_browser_count_together() {
        let load = between(
            look(
                1,
                1.0,
                0,
                vec![program(1, "chrome.exe", 0, 0), program(2, "tool.exe", 0, 0)],
            ),
            look(
                2,
                1.0,
                1_000_000,
                vec![
                    program(1, "chrome.exe", 20_000_000, 300_000),
                    // One that has just been opened.
                    program(9, "chrome.exe", 20_000_000, 600_000),
                    program(2, "tool.exe", 30_000_000, 0),
                    program(3, "overwatch.exe", 90_000_000, 0),
                ],
            ),
        )
        .unwrap();
        assert_eq!(load.culprit(), Some("chrome.exe"));
        assert_eq!(load.heaviest.unwrap().program, "chrome.exe");
    }

    #[test]
    fn little_traffic_has_no_culprit() {
        let a = look(1, 0.1, 0, vec![program(1, "chat.exe", 0, 0)]);
        let b = look(2, 0.1, 20_000, vec![program(1, "chat.exe", 0, 20_000)]);
        assert_eq!(between(a, b).unwrap().heaviest, None);
    }

    #[test]
    fn numbers_that_do_not_belong_together_are_not_compared() {
        let mut other = look(2, 0.1, 5, vec![]);
        other.1.adapter = 7;
        assert_eq!(between(look(1, 0.1, 9_000_000, vec![]), other), None);
        // The PC slept in between.
        assert_eq!(
            between(look(1, 0.1, 0, vec![]), look(60, 0.1, 0, vec![])),
            None
        );
    }

    #[test]
    fn the_game_is_known_by_its_name() {
        let running = |names: &[&str]| {
            let ids = 77..;
            let programs = ids.zip(names).map(|(id, name)| program(id, name, 0, 0));
            let game = look(1, 0.1, 0, programs.collect()).1.game();
            game.map(|(title, ids)| (title.name, ids))
        };
        assert_eq!(running(&["Overwatch.exe"]), Some(("Overwatch", vec![77])));
        assert_eq!(running(&["overwatch.EXE"]), Some(("Overwatch", vec![77])));
        assert_eq!(running(&["Overwatch Launcher.exe"]), None);
        assert_eq!(running(&["VALORANT.exe"]), None);
        let other = running(&["steam.exe", "r5apex_dx12.exe"]);
        assert_eq!(other, Some(("Apex Legends", vec![78])));
        // The one that the app is made for comes first.
        let two = running(&["cs2.exe", "Overwatch.exe"]);
        assert_eq!(two, Some(("Overwatch", vec![78])));
        // One that hangs, and the one that is played.
        let both = ["Overwatch.exe", "steam.exe", "Overwatch.exe"];
        assert_eq!(running(&both), Some(("Overwatch", vec![77, 79])));
    }

    fn history(before: (f64, f64), during: (f64, f64)) -> History {
        let mut history = History::default();
        for second in 0..80 {
            let (down_kbps, up_kbps) = if second < 60 { before } else { during };
            let load = Load {
                down_kbps,
                up_kbps,
                ..Load::default()
            };
            history.push(second * 1_000, load);
        }
        history
    }

    #[test]
    fn a_line_that_slows_down_with_this_pc_is_slowed_down_by_it() {
        let part = |before, during| {
            history(before, during)
                .usage(60_000, 79_000, &[])
                .unwrap()
                .part
        };
        assert_eq!(part((300.0, 100.0), (40_000.0, 900.0)), Part::Cause);
        assert_eq!(part((300.0, 100.0), (300.0, 2_000.0)), Part::Cause);
        assert_eq!(part((300.0, 100.0), (320.0, 90.0)), Part::None);
        // It was the same before, when the line was still fast.
        assert_eq!(part((9_000.0, 100.0), (9_500.0, 100.0)), Part::Unclear);
    }

    #[test]
    fn a_little_traffic_does_not_fill_a_fast_line() {
        let line = |fast: std::ops::Range<i64>, now_kbps: f64, troubles: &[(i64, i64)]| {
            let mut history = History::default();
            for second in 0..420 {
                let down_kbps = match second {
                    s if fast.contains(&s) => 600_000.0,
                    400.. => now_kbps,
                    _ => 200.0,
                };
                let load = Load {
                    down_kbps,
                    ..Load::default()
                };
                history.push(second * 1_000, load);
            }
            history.usage(400_000, 419_000, troubles).unwrap().part
        };
        assert_eq!(line(0..0, 3_000.0, &[]), Part::Cause);
        assert_eq!(line(100..110, 3_000.0, &[]), Part::Unclear);
        assert_eq!(line(100..110, 400_000.0, &[]), Part::Cause);
        // One look alone is no measure, and a line that was slow then was full.
        assert_eq!(line(100..101, 3_000.0, &[]), Part::Cause);
        assert_eq!(line(100..110, 3_000.0, &[(101_000, 112_000)]), Part::Cause);
    }

    #[test]
    fn a_processor_is_busy_when_nothing_is_left() {
        let strain = |every_ms: i64, busy: &[f64]| {
            let mut history = History::default();
            for (i, &cpu_pct) in (1..).zip(busy) {
                let load = Load {
                    cpu_pct,
                    ..Load::default()
                };
                history.push(i * every_ms, load);
            }
            history.strain(0, 60_000).map(|l| l.cpu_pct.round())
        };
        let (idle, busy) = (30.0, 98.0);
        assert_eq!(strain(1_000, &[busy; 5]), Some(98.0));
        assert_eq!(strain(2_000, &[idle, busy, busy, busy, idle]), Some(98.0));
        // Too short to matter, even if it comes back.
        assert_eq!(strain(1_000, &[busy; 4]), None);
        assert_eq!(
            strain(1_000, &[busy, busy, busy, idle, busy, busy, busy]),
            None
        );
        // What was before does not make up for it.
        let mut late = [idle; 20];
        late[15..].fill(busy);
        assert_eq!(strain(1_000, &late), Some(98.0));
    }

    #[test]
    fn a_pc_that_stood_still_is_noticed_however_idle_it_was() {
        let mut history = History::default();
        let still = Load {
            late_ms: 400,
            ..Load::default()
        };
        history.push(4_000, still.clone());
        history.push(5_000, Load::default());
        assert_eq!(history.strain(0, 5_000), Some(still));
        assert_eq!(history.strain(4_000, 5_000), None, "that was before");
    }
}
