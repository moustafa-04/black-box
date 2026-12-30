//! What the simulation has recorded before it begins: a day with trouble of all kinds and a few
//! matches, so that there is something to look back at.

use crate::baseline::Minute;
use crate::diagnosis::Segment;
use crate::engine::{Effect, Record};
use crate::model::{Gap, GapReason, LossCause, Outcome, Role, Sample, Target};
use crate::pc::{self, Load, Share};
use crate::schedule::Mode;
use crate::sim::{Fault, Network, World, GAME};
use crate::stats;
use crate::store::{Result, Store};
use std::collections::BTreeMap;
use std::num::NonZero;
use std::sync::Mutex;
use std::thread;

const SECOND_MS: i64 = 1_000;
const MINUTE_MS: i64 = 60 * SECOND_MS;
/// Longer than a day, so that a whole one can be seen.
const LENGTH_MS: i64 = 26 * 60 * MINUTE_MS;
/// While all is well, so few pings are enough to show it.
const CALM_EVERY_MS: i64 = 5 * SECOND_MS;
/// For so long every device has been known before something happens.
const KNOWN_MINUTES: usize = 30;

/// Something that happened.
struct Scene {
    /// So many minutes ago.
    ago: i64,
    what: What,
}

enum What {
    /// Trouble while nobody plays.
    Trouble(Story),
    /// The game talks to its server.
    Match(Story),
    /// The PC does not run, for so many minutes.
    Absence(GapReason, i64),
}

/// Told on the pretend network, with the place of the long cable.
type Story = fn(&mut World, Segment);

/// From the oldest to the latest.
const SCENES: [Scene; 11] = [
    Scene {
        ago: 1_400,
        what: What::Match(|world, _| world.run(780.0)),
    },
    Scene {
        ago: 1_300,
        what: What::Trouble(|world, _| {
            world.run_with(Fault::Delay(Segment::Provider, 130.0), 540.0);
        }),
    },
    Scene {
        ago: 1_200,
        what: What::Absence(GapReason::AppClosed, 370),
    },
    Scene {
        ago: 750,
        what: What::Trouble(|world, _| {
            world.run_with(Fault::Loss(Segment::PcRouter, 0.35), 80.0);
        }),
    },
    Scene {
        ago: 680,
        what: What::Absence(GapReason::Sleep, 35),
    },
    Scene {
        ago: 570,
        what: What::Trouble(|world, cable| {
            world.run_with(Fault::Cut(cable), 48.0);
            world.run(170.0);
            world.run_with(Fault::Cut(cable), 21.0);
        }),
    },
    Scene {
        ago: 460,
        what: What::Trouble(|world, _| world.run_with(Fault::DnsDown, 240.0)),
    },
    Scene {
        ago: 370,
        what: What::Trouble(|world, cable| {
            world.load = Some(load("steam.exe", 22.0, 46_000.0));
            world.run_with(Fault::Delay(cable, 90.0), 330.0);
            world.load = None;
        }),
    },
    Scene {
        ago: 290,
        // Too little to be sure of the place.
        what: What::Trouble(|world, cable| {
            world.run_with(Fault::Loss(cable, 0.06), 40.0);
        }),
    },
    Scene {
        ago: 200,
        what: What::Match(|world, _| {
            for calm in [130.0, 210.0, 95.0] {
                world.run(calm);
                felt(world, Fault::Cut(Segment::Game), 1.4);
            }
            world.run(140.0);
        }),
    },
    Scene {
        ago: 18,
        what: What::Match(|world, cable| {
            world.run(125.0);
            felt(world, Fault::Cut(cable), 1.3);
            world.run(140.0);
            felt(world, Fault::LossUp(cable, 0.4), 7.0);
            world.run(150.0);
            felt(world, Fault::Cut(Segment::Provider), 1.6);
            world.run(170.0);
            // Too short to be missed, but measured.
            world.run_with(Fault::Cut(cable), 1.0);
            world.run(155.0);
            felt(world, Fault::Cut(cable), 1.8);
            world.run(80.0);
        }),
    },
];

/// The user notices it and presses the key.
fn felt(world: &mut World, fault: Fault, seconds: f64) {
    world.run_with(fault, seconds);
    world.run(1.1);
    world.mark();
}

fn load(program: &str, cpu_pct: f64, down_kbps: f64) -> Load {
    let share = |program: &str, amount| {
        Some(Share {
            program: program.to_owned(),
            amount,
        })
    };
    Load {
        cpu_pct,
        busiest: share("Discord.exe", 6.0),
        down_kbps,
        up_kbps: 95.0,
        heaviest: share(program, down_kbps),
        ..Load::default()
    }
}

/// How fast this device answers when all is well. Almost all of the day is like that.
pub fn usual(target: &Target) -> Option<Minute> {
    answers(&mut Network::new(0), target, 0).filter(|_| target.answers_ping)
}

/// Fills an empty store that knows its targets with everything up to `now`. Once the day is not
/// `wanted` any more, it stays unfinished.
pub fn record(store: &mut Store, now: i64, wanted: &(impl Fn() -> bool + Sync)) -> Result<()> {
    let targets = store.targets()?;
    // One after the other would take too long, but the real measurements go on meanwhile and must
    // not wait for a processor.
    let processors = thread::available_parallelism().map_or(1, NonZero::get);
    let hands = processors.saturating_sub(1).clamp(1, SCENES.len());
    let scenes = Mutex::new(SCENES.iter().zip(1..));
    let worlds = Mutex::new(BTreeMap::new());
    let work = || loop {
        let next = scenes.lock().unwrap().next();
        let Some((scene, seed)) = next.filter(|_| wanted()) else {
            return;
        };
        let world = scene.perform(seed, &targets, now - scene.ago * MINUTE_MS);
        worlds.lock().unwrap().insert(seed, world);
    };
    thread::scope(|scope| {
        let hands: Vec<_> = (0..hands).map(|_| scope.spawn(work)).collect();
        // What fails is only missing.
        hands.into_iter().for_each(|hand| drop(hand.join()));
    });
    let mut worlds = worlds.into_inner().unwrap();

    let mut net = Network::new(0);
    let mut until = now - LENGTH_MS;
    for (scene, nth) in SCENES.iter().zip(1..) {
        if !wanted() {
            return Ok(());
        }
        let begin = now - scene.ago * MINUTE_MS;
        calm(store, &mut net, &targets, until, begin);
        until = begin;
        if let What::Absence(reason, minutes) = scene.what {
            until = begin + minutes * MINUTE_MS;
            store.apply(Effect::Store(Record::Gap(Gap {
                start: begin,
                end: until,
                reason,
            })));
        }
        if let Some(world) = worlds.remove(&nth).flatten() {
            until = world.now.wall;
            world.save_as(store, nth)?;
            if let What::Match(_) = scene.what {
                store.note_game(true, begin)?;
                store.note_game(false, until)?;
            }
        }
    }
    calm(store, &mut net, &targets, until, now);
    store.flush(now)
}

impl Scene {
    fn perform(&self, seed: u64, targets: &[Target], begin: i64) -> Option<World> {
        let middle = targets.iter().any(|t| t.role == Role::Middle);
        let cable = match middle {
            true => Segment::MiddleProvider,
            false => Segment::RouterProvider,
        };
        let mut world = World::at(seed, targets.to_vec(), begin);
        for target in targets {
            // Otherwise the first slow minutes would look usual.
            let usual = answers(&mut world.net, target, world.now.mono);
            let minutes = usual.into_iter().cycle();
            world
                .engine
                .seed_baseline(target.id, minutes.take(KNOWN_MINUTES));
        }
        let silent = targets.iter().filter(|t| !t.answers_ping);
        world.net.faults = silent.map(|t| Fault::IgnoresPing(t.role)).collect();
        match self.what {
            What::Absence(..) => return None,
            What::Trouble(story) => {
                world.run(90.0);
                story(&mut world, cable);
                world.run(120.0);
            }
            What::Match(story) => {
                world.engine.set_mode(world.now, Mode::Match);
                world.load = Some(load(pc::GAME, 41.0, 310.0));
                world.play(Some(GAME));
                story(&mut world, cable);
                world.play(None);
            }
        }
        Some(world)
    }
}

/// A minute in which nothing happens to this device.
fn answers(net: &mut Network, target: &Target, now: i64) -> Option<Minute> {
    let mut calm = || net.ping(target.role, target.address, false, now);
    let mut calm: Vec<u32> = (0..99).filter_map(|_| calm()).collect();
    stats::median(&mut calm).map(Minute::steady)
}

/// Every device answers as it always does.
fn calm(store: &mut Store, net: &mut Network, targets: &[Target], from: i64, to: i64) {
    let mut ts = from;
    while ts < to {
        for target in targets {
            let rtt_us = net.ping(target.role, target.address, false, ts);
            let rtt_us = rtt_us.filter(|_| target.answers_ping);
            store.apply(Effect::Store(Record::Sample(Sample {
                ts,
                target: target.id,
                outcome: match rtt_us {
                    Some(rtt_us) => Outcome::Reply { rtt_us },
                    None => Outcome::Lost(LossCause::Timeout),
                },
                large: false,
            })));
        }
        ts += CALM_EVERY_MS;
    }
}
