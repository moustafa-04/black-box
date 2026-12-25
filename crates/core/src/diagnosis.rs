//! Decides whether something is wrong, and where.
//!
//! Every possible explanation ("all is well", "the fault is between the router and the
//! provider", ...) predicts which targets lose packets and which do not. The explanations are
//! compared by how well they predict what was measured (Bayes' rule), and the winner's
//! probability is the confidence shown to the user. All the rules follow from that:
//!
//! * a fault on a link hits everything behind it, so a device that looks bad while later ones
//!   are fine is only neglecting pings;
//! * a handful of packets barely moves the odds, so the answer stays "not sure";
//! * a silent device carries no information, so the fault can only be placed around it.

use crate::model::{Role, TargetId};
use crate::stats::{ln_add, ln_rare, ln_unknown};
use crate::window::{Counts, Entry, Kind, Window};
use serde::{Deserialize, Serialize};

/// The most bad results, as a share, that a healthy line may have.
fn background(kind: Kind) -> f64 {
    match kind {
        Kind::Loss => 0.005,
        Kind::Late | Kind::Trouble => 0.03,
        Kind::LargeLoss => 0.01,
    }
}

/// How often a device neglects pings, or ignores them, while forwarding traffic normally.
const LAZY_DEVICE: f64 = 0.02;

/// How much it takes to believe in a fault.
#[derive(Debug, Clone, Copy)]
struct Rules {
    /// Prior odds of a fault at any one place, against a healthy line.
    fault: f64,
    /// The same for unusual mixes, such as one public server and the game but not the other server.
    partial: f64,
    /// Fewer bad packets than this never lead to a conclusion, whatever the odds say.
    min_bad: usize,
}

/// Nobody asked. The line is judged every second, and most of the time it is fine.
const WATCHING: Rules = Rules {
    fault: 0.01,
    partial: 0.003,
    min_bad: 3,
};
/// The user has just felt that something is wrong, and is right about as often as not.
const ASKED: Rules = Rules {
    fault: 0.2,
    partial: 0.06,
    min_bad: 2,
};

/// Packets lost closer together than this count as one event.
const SAME_INSTANT_MS: i64 = 100;

const WINDOWS_MS: [i64; 6] = [6_000, 15_000, 40_000, 100_000, 300_000, 900_000];
/// A fault can be much shorter than that. Where it was shows best in what was sent while it lasted,
/// because the good packets from before and after only blur the picture.
const BURSTS_MS: [i64; 4] = [500, 1_000, 2_000, 4_000];
/// How much better such a burst must explain the losses, as a logarithm. By chance, a weak trickle
/// of loss has moments that look like a short cut somewhere else.
const BURST_MARGIN: f64 = 7.0;
/// How much better two faults in a row must explain the results than a single one, before the fault
/// counts as moved. The prior odds of the second one come on top.
const MOVE_MARGIN: f64 = 7.0;
/// Where to look for the moment it moved, besides the first and last bad packet of each target.
const MOVED_AGO_MS: [i64; 8] = [2_000, 4_000, 7_000, 12_000, 20_000, 35_000, 60_000, 100_000];

const SURE_FAULT: f64 = 0.95;
const MAYBE_FAULT: f64 = 0.5;
/// Needed to name one place. Faults are watched continuously, and looking many times makes lucky
/// streaks more likely, so these are strict. `tests/calibration.rs` measures what they deliver:
/// medium is right nine times out of ten or better, high at least 99 times out of 100.
const HIGH: f64 = 0.98;
const MEDIUM: f64 = 0.94;

/// All comparison servers silent for this long is an outage rather than packet loss.
const OUTAGE_MS: i64 = 2_000;
const OUTAGE_PACKETS: usize = 3;
/// A silence this long is a fault of its own, even if the line was weak before and is weak after it.
pub(crate) const DEAD_MS: i64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Segment {
    PcRouter,
    /// Only when the intermediate router is visible.
    RouterMiddle,
    /// Only when the intermediate router is visible.
    MiddleProvider,
    /// The cable or the intermediate router, when the latter is not visible.
    RouterProvider,
    /// Beyond the provider's first device.
    Provider,
    Game,
    Dns,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultKind {
    Dns,
    /// Replies come back, but much later than usual.
    Delay,
    /// Only long packets get lost.
    LargeLoss,
    Loss,
    Outage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Shown as "غير مؤكد".
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hint {
    /// Packets vanish without any rise in latency: typical of a bad cable or connector.
    WeakLink,
    /// Latency climbs: something is filling the line.
    Congestion,
    /// Nothing gets through at all: unplugged, cut or switched off.
    Cut,
    Wifi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Note {
    /// Never answers, while later targets are fine.
    IgnoresPing { target: TargetId },
    /// Answers late or skips pings, while later targets are fine.
    NeglectsPing { target: TargetId },
    /// One public server is bad while the others are fine.
    DestinationOnly { target: TargetId },
    /// Packets were lost, but too few to mean anything.
    TooFewToJudge { lost: u32 },
}

#[derive(Debug)]
pub struct Station<'a> {
    pub id: TargetId,
    pub role: Role,
    pub window: &'a Window,
    pub baseline_us: Option<u32>,
    /// Known not to answer pings, so its losses say nothing.
    pub silent: bool,
}

/// One fault, located.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub kind: FaultKind,
    pub segments: Vec<Segment>,
    /// Probability that there is a fault at all.
    pub p_fault: f64,
    /// Probability that there is a fault and that it is where `segments` says.
    pub confidence: f64,
    pub level: Level,
    /// How strongly the measurements speak for a fault. It grows as data comes in.
    pub evidence: f64,
    /// Share of lost or late packets at the affected targets while the fault lasts.
    pub rate: f64,
    /// How much later than usual the replies came. When it is a delay, only the late ones count.
    pub added_us: Option<u32>,
    pub hint: Option<Hint>,
    /// Monotonic send times of the first and last bad packet.
    pub first_bad: i64,
    pub last_bad: i64,
    /// It gave way to another fault without a healthy moment in between. This is the verdict on it
    /// alone, while the ones just before still mixed the two.
    pub moved: bool,
}

impl Finding {
    /// Strong enough to state, though perhaps not where it is.
    pub fn is_sure(&self) -> bool {
        self.p_fault >= SURE_FAULT
    }
}

#[derive(Debug, Default)]
pub struct Verdict {
    /// The fault going on now, if any.
    pub active: Option<Finding>,
    /// Faults that have stopped since the last call. Each one is reported once.
    pub over: Vec<Finding>,
    pub notes: Vec<Note>,
    /// Pass this to the next call: results up to here belong to faults that are over.
    pub floor: i64,
}

/// Probability of each explanation.
#[derive(Debug)]
struct Posterior {
    /// Entry `i` is a fault right before chain device `i`; the last one is the provider's uplink.
    links: Vec<f64>,
    /// Bit mask of affected far targets, never all of them.
    partial: Vec<(u32, f64)>,
    /// How well a fault, wherever it is, explains the data, as a logarithm.
    ln_fault: f64,
    /// How much better that is than what a healthy line explains.
    evidence: f64,
}

fn explain(chain: &[Counts], leaves: &[Counts], background: f64, rules: Rules) -> Posterior {
    let rare = |c: &Counts| ln_rare(c.bad, c.total, background);
    let unknown = |c: &Counts| ln_unknown(c.bad, c.total);

    // A device that is fine, allowing for the few that neglect pings.
    let device_fine: Vec<f64> = chain
        .iter()
        .map(|c| {
            ln_add(
                (1.0 - LAZY_DEVICE).ln() + rare(c),
                LAZY_DEVICE.ln() + unknown(c),
            )
        })
        .collect();
    let leaf_fine: Vec<f64> = leaves.iter().map(rare).collect();
    let healthy = device_fine.iter().sum::<f64>() + leaf_fine.iter().sum::<f64>();

    // Everything behind the fault shares one unknown rate, unless a device also neglects pings.
    let hit = |behind: &[Counts], far: &[Counts]| {
        let mut sum = f64::NEG_INFINITY;
        for lazy in 0u32..1 << behind.len() {
            let mut pool = Counts::default();
            let mut ln = 0.0;
            for (i, c) in behind.iter().enumerate() {
                if lazy >> i & 1 == 1 {
                    ln += LAZY_DEVICE.ln() + unknown(c);
                } else {
                    ln += (1.0 - LAZY_DEVICE).ln();
                    pool.total += c.total;
                    pool.bad += c.bad;
                }
            }
            for c in far {
                pool.total += c.total;
                pool.bad += c.bad;
            }
            sum = ln_add(sum, ln + unknown(&pool));
        }
        sum
    };

    let links: Vec<f64> = (0..=chain.len())
        .map(|i| rules.fault.ln() + device_fine[..i].iter().sum::<f64>() + hit(&chain[i..], leaves))
        .collect();

    let devices = device_fine.iter().sum::<f64>();
    let all = (1u32 << leaves.len()) - 1;
    let mut partial = Vec::new();
    for mask in 1..=all {
        // With a single far target, its own trouble looks exactly like the provider's.
        if mask == all && leaves.len() > 1 {
            continue;
        }
        let mut pool = Counts::default();
        let mut ln = devices;
        for (i, c) in leaves.iter().enumerate() {
            if mask >> i & 1 == 1 {
                pool.total += c.total;
                pool.bad += c.bad;
            } else {
                ln += leaf_fine[i];
            }
        }
        let prior = if mask.count_ones() == 1 {
            rules.fault
        } else {
            rules.partial
        };
        partial.push((mask, prior.ln() + ln + unknown(&pool)));
    }

    let faults = links
        .iter()
        .copied()
        .chain(partial.iter().map(|p| p.1))
        .fold(f64::NEG_INFINITY, ln_add);
    let total = ln_add(healthy, faults);
    Posterior {
        links: links.iter().map(|l| (l - total).exp()).collect(),
        partial: partial
            .iter()
            .map(|(m, l)| (*m, (l - total).exp()))
            .collect(),
        ln_fault: faults,
        evidence: faults - healthy,
    }
}

/// The links covered by a fault right before chain device `index`.
pub(crate) fn links_before(chain: &[Role], index: usize) -> Vec<Segment> {
    use Segment::*;
    let from = index.checked_sub(1).map(|i| chain[i]);
    match (from, chain.get(index)) {
        (None, Some(Role::Router)) => vec![PcRouter],
        (None, Some(Role::Middle)) => vec![PcRouter, RouterMiddle],
        (None, Some(_)) => vec![PcRouter, RouterProvider],
        (None, None) => vec![PcRouter, RouterProvider, Provider],
        (Some(Role::Router), Some(Role::Middle)) => vec![RouterMiddle],
        (Some(Role::Router), Some(_)) => vec![RouterProvider],
        // The provider's device is not known, so the two cannot be told apart.
        (Some(Role::Router), None) => vec![RouterProvider, Provider],
        (Some(Role::Middle), Some(_)) => vec![MiddleProvider],
        (Some(Role::Middle), None) => vec![MiddleProvider, Provider],
        (Some(_), _) => vec![Provider],
    }
}

struct Place {
    segments: Vec<Segment>,
    /// Probability of a real fault, wherever it is.
    p_fault: f64,
    p_here: f64,
    /// Which stations the fault affects, as indices into chain and leaves.
    chain_from: usize,
    leaf_mask: u32,
}

/// Turns the probabilities into the narrowest place that deserves to be named.
fn locate(posterior: &Posterior, chain: &[Role], leaves: &[Role]) -> Place {
    let all = (1u32 << leaves.len()) - 1;
    let mut links = posterior.links.clone();
    let uplink = links.len() - 1;
    let (mut p_game, mut game_mask) = (0.0, 0);
    let (mut best_mix, mut mix_mask) = (0.0, all);
    for (mask, p) in &posterior.partial {
        if mask.count_ones() == 1 {
            // One public server alone is that server's business, not a fault of the line.
            if leaves[mask.trailing_zeros() as usize] == Role::Game {
                p_game += p;
                game_mask = *mask;
            }
        } else {
            links[uplink] += p;
            if *p > best_mix {
                (best_mix, mix_mask) = (*p, *mask);
            }
        }
    }

    let p_links: f64 = links.iter().sum();
    let p_fault = p_links + p_game;
    if p_game > p_links {
        return Place {
            segments: vec![Segment::Game],
            p_fault,
            p_here: p_game,
            chain_from: chain.len(),
            leaf_mask: game_mask,
        };
    }

    let best = (0..links.len())
        .max_by(|a, b| links[*a].total_cmp(&links[*b]))
        .unwrap_or(uplink);
    let (mut low, mut high, mut mass) = (best, best, links[best]);
    if mass < 0.8 * p_links {
        while mass < 0.9 * p_links {
            let before = if low > 0 { links[low - 1] } else { -1.0 };
            let after = links.get(high + 1).copied().unwrap_or(-1.0);
            if before < 0.0 && after < 0.0 {
                break;
            } else if before > after {
                low -= 1;
                mass += before;
            } else {
                high += 1;
                mass += after;
            }
        }
    }
    let mut segments: Vec<Segment> = (low..=high).flat_map(|i| links_before(chain, i)).collect();
    segments.dedup();
    let only_some_leaves = best == uplink && best_mix > posterior.links[uplink];
    Place {
        segments,
        p_fault,
        p_here: mass,
        chain_from: high,
        leaf_mask: if only_some_leaves { mix_mask } else { all },
    }
}

/// Chance of a run of good packets this long while the fault is still there. Below it, the fault
/// counts as over. Such a run can begin after every lost packet, and there may be several of those
/// in a second, so a steady fault would be over every now and then if this were not so small.
const RUN_BY_CHANCE: f64 = 0.000_1;

/// Whether so many good packets in a row do not happen on a line that loses `bad` out of `total`.
fn is_no_chance(good_in_row: usize, bad: usize, total: usize) -> bool {
    let rate = (bad as f64 / total as f64).min(0.7);
    (1.0 - rate).powi(good_in_row as i32) < RUN_BY_CHANCE
}

/// When a fault most likely began, given all results in the order they were sent, each with whether
/// it was bad. A single packet that got lost long before the others is not a part of it.
fn beginning(results: &[(i64, bool)], kind: Kind) -> Option<i64> {
    // Most healthy lines are far better than they would have to be.
    let by_chance = background(kind) / 5.0;
    let bad: Vec<usize> = (0..results.len()).filter(|i| results[*i].1).collect();
    let end = bad.last()? + 1;
    let begins = (0..bad.len()).max_by(|a, b| {
        let likelihood = |n: usize| {
            // The ones before it went wrong by chance.
            let (lost, good) = (
                (bad.len() - n) as f64,
                (end - bad[n] - (bad.len() - n)) as f64,
            );
            let share = lost / (lost + good);
            let during = lost * share.ln() + good * (1.0 - share).max(f64::MIN_POSITIVE).ln();
            during + n as f64 * by_chance.ln() + (bad[n] - n) as f64 * (1.0 - by_chance).ln()
        };
        // The earlier one in doubt.
        likelihood(*a).total_cmp(&likelihood(*b)).then(b.cmp(a))
    })?;
    Some(results[bad[begins]].0)
}

/// What `Search::find` comes back with.
struct Found {
    finding: Finding,
    /// Start of the window that shows it best.
    from: i64,
    /// Whether it has stopped since.
    over: bool,
}

/// A spell without a single answer from outside.
#[derive(Debug, Clone, Copy)]
struct Silence {
    /// When the first and the last unanswered packets were sent.
    first: i64,
    last: i64,
    /// Whether an answer has come since.
    ended: bool,
}

struct Search<'a> {
    chain: Vec<&'a Station<'a>>,
    leaves: Vec<&'a Station<'a>>,
    chain_roles: Vec<Role>,
    leaf_roles: Vec<Role>,
    horizon: i64,
    rules: Rules,
}

impl<'a> Search<'a> {
    /// `None` when there is nothing to compare with.
    fn new(stations: &'a [Station<'a>], horizon: i64, rules: Rules) -> Option<Self> {
        let mut chain: Vec<&Station> = stations.iter().filter(|s| s.role.is_chain()).collect();
        chain.sort_by_key(|s| s.role);
        let leaves: Vec<&Station> = stations
            .iter()
            .filter(|s| matches!(s.role, Role::Internet | Role::Game))
            .collect();
        (!leaves.is_empty()).then(|| Search {
            chain_roles: chain.iter().map(|s| s.role).collect(),
            leaf_roles: leaves.iter().map(|s| s.role).collect(),
            chain,
            leaves,
            horizon,
            rules,
        })
    }

    fn counts(&self, stations: &[&Station], kind: Kind, from: i64, to: i64) -> Vec<Counts> {
        stations
            .iter()
            .map(|s| match s.silent {
                true => Counts::default(),
                false => s.window.counts(kind, from, to),
            })
            .collect()
    }

    /// What explains the results sent after `from` and up to `to`.
    fn explain(&self, kind: Kind, from: i64, to: i64) -> Posterior {
        explain(
            &self.counts(&self.chain, kind, from, to),
            &self.counts(&self.leaves, kind, from, to),
            background(kind),
            self.rules,
        )
    }

    /// Finds the fault going on now, after setting aside the ones that are over. An old fault must
    /// not colour the judgement of a new one, which may be somewhere else entirely.
    fn settle(&self, kind: Kind, mut floor: i64, over: &mut Vec<Finding>) -> Option<Finding> {
        loop {
            let found = self.find(kind, floor, self.horizon)?;
            if kind == Kind::Loss && !found.over {
                if let Some(at) = self.edge_of_silence(floor) {
                    let old = self.find(kind, floor, at).map(|f| f.finding);
                    let sure = old.filter(Finding::is_sure);
                    over.extend(sure.map(|f| Finding { moved: true, ..f }));
                    floor = at;
                    continue;
                }
            }
            let old = if found.over {
                found.finding
            } else {
                let moved = self
                    .moved(kind, found.from)
                    .and_then(|at| self.find(kind, floor, at));
                match moved {
                    Some(old) => Finding {
                        moved: true,
                        ..old.finding
                    },
                    None => return Some(found.finding),
                }
            };
            floor = old.last_bad;
            over.push(old);
        }
    }

    /// When a fault moves on without a healthy moment in between, no single place explains all the
    /// results. A router that restarts is such a case: first nothing answers, then the router does
    /// and everything behind it does not. Returns the moment up to which the old place holds.
    fn moved(&self, kind: Kind, from: i64) -> Option<i64> {
        let together = self.explain(kind, from, self.horizon).ln_fault;
        let mut moments: Vec<i64> = MOVED_AGO_MS.iter().map(|ago| self.horizon - ago).collect();
        for station in self.chain.iter().chain(&self.leaves).filter(|s| !s.silent) {
            let mut bad = station
                .window
                .between(from, self.horizon)
                .filter(|e| kind.is_bad(e) == Some(true))
                .map(|e| e.at);
            let first = bad.next();
            moments.extend(first.map(|at| at - 1));
            moments.extend(bad.next_back().or(first));
        }
        moments
            .into_iter()
            .filter(|at| (from + 1..self.horizon).contains(at))
            .filter_map(|at| {
                let old = self.explain(kind, from, at);
                let new = self.explain(kind, at, self.horizon);
                let gain = old.ln_fault + new.ln_fault - together;
                if gain < MOVE_MARGIN {
                    return None;
                }
                let old = locate(&old, &self.chain_roles, &self.leaf_roles);
                let new = locate(&new, &self.chain_roles, &self.leaf_roles);
                let elsewhere = match new.segments[..] {
                    [place] => new.p_here >= MEDIUM && !old.segments.contains(&place),
                    _ => false,
                };
                elsewhere.then_some((at, gain))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(at, _)| at)
    }

    /// A line that is weak, dies and comes back weak has three faults in a row, all in one place.
    /// Returns the end of the first one that is still in the results after `floor`.
    fn edge_of_silence(&self, floor: i64) -> Option<i64> {
        let dead = self.silence(floor, DEAD_MS)?;
        if dead.first - 1 > floor {
            return Some(dead.first - 1);
        }
        // A single answer does not make the line alive again.
        let explained = |from, to| self.explain(Kind::Loss, from, to).ln_fault;
        let apart = explained(floor, dead.last) + explained(dead.last, self.horizon);
        let weak = dead.ended
            && apart - explained(floor, self.horizon) >= MOVE_MARGIN
            && self.find(Kind::Loss, dead.last, self.horizon).is_some();
        weak.then_some(dead.last)
    }

    /// Looks for one kind of trouble at several time scales and keeps the clearest picture:
    /// short windows catch sudden faults, long ones catch a steady trickle of loss. Only results
    /// sent after `floor` and up to `to` count.
    fn find(&self, kind: Kind, floor: i64, to: i64) -> Option<Found> {
        let starts = WINDOWS_MS.map(|w| (to - w).max(floor));
        let tally = |stations: &[&Station]| -> Vec<[Counts; WINDOWS_MS.len()]> {
            stations
                .iter()
                .map(|s| match s.silent {
                    true => Default::default(),
                    false => s.window.tally(kind, starts, to),
                })
                .collect()
        };
        let (chain, leaves) = (tally(&self.chain), tally(&self.leaves));
        let bad: u32 = chain
            .iter()
            .chain(&leaves)
            .map(|t| t[t.len() - 1].bad)
            .sum();
        if (bad as usize) < self.rules.min_bad {
            return None;
        }
        let (mut from, posterior) = (0..starts.len())
            .map(|w| {
                let pick = |t: &[[Counts; WINDOWS_MS.len()]]| -> Vec<Counts> {
                    t.iter().map(|t| t[w]).collect()
                };
                let posterior =
                    explain(&pick(&chain), &pick(&leaves), background(kind), self.rules);
                (starts[w], posterior)
            })
            .max_by(|a, b| a.1.evidence.total_cmp(&b.1.evidence))?;
        let mut evidence = posterior.evidence;
        let mut place = locate(&posterior, &self.chain_roles, &self.leaf_roles);
        if place.p_fault < MAYBE_FAULT {
            return None;
        }
        if let Some((start, burst)) = self.burst(kind, from, to) {
            if burst.evidence > evidence + BURST_MARGIN {
                let p_fault = place.p_fault;
                place = locate(&burst, &self.chain_roles, &self.leaf_roles);
                // Whether there is a fault at all remains for the longer windows to say. Looking
                // for the worst moment always finds one.
                let share = (p_fault / place.p_fault).min(1.0);
                place.p_fault *= share;
                place.p_here *= share;
                (from, evidence) = (start, burst.evidence);
            }
        }

        let affected = self.affected(&place);
        let mut results: Vec<(i64, bool)> = affected
            .iter()
            .flat_map(|s| s.window.between(from, to))
            .filter_map(|e: &Entry| kind.is_bad(e).map(|bad| (e.at, bad)))
            .collect();
        results.sort_unstable_by_key(|r| r.0);
        let bad: Vec<i64> = results.iter().filter(|r| r.1).map(|r| r.0).collect();
        let (first_bad, last_bad) = (*bad.first()?, *bad.last()?);

        let mut events = 0;
        let mut previous = i64::MIN / 2;
        for at in &bad {
            if at - previous >= SAME_INSTANT_MS {
                events += 1;
                previous = *at;
            }
        }
        if events < self.rules.min_bad {
            return None;
        }

        // Once enough good packets have followed the last bad one, the fault is over. How many
        // are enough depends on how often it was losing packets while it lasted.
        let while_active = results
            .iter()
            .filter(|r| (first_bad..=last_bad).contains(&r.0))
            .count();
        let after = results.iter().filter(|r| r.0 > last_bad).count();
        let over = is_no_chance(after, bad.len(), while_active);

        let fault = match kind {
            Kind::Loss => FaultKind::Loss,
            Kind::Late | Kind::Trouble => FaultKind::Delay,
            Kind::LargeLoss => FaultKind::LargeLoss,
        };
        let level = if place.segments.len() > 1 {
            Level::Low
        } else if place.p_here >= HIGH && events >= 5 {
            Level::High
        } else if place.p_here >= MEDIUM && bad.len() >= 3 {
            Level::Medium
        } else {
            Level::Low
        };
        // How large it is follows from the time since it began. The first bad packet itself does not
        // count, because it was picked for being bad.
        let begun = beginning(&results, kind).unwrap_or(first_bad);
        let until = if over { last_bad } else { to };
        let lasted = || {
            let during = results.iter().filter(|r| (begun..=until).contains(&r.0));
            during.skip(1).map(|r| r.1)
        };
        let rate = lasted().filter(|bad| *bad).count() as f64 / lasted().count().max(1) as f64;
        let finding = Finding {
            kind: fault,
            segments: place.segments,
            p_fault: place.p_fault.min(1.0),
            confidence: place.p_here.min(1.0),
            level,
            evidence,
            rate,
            added_us: self.added_latency(kind, &affected, begun - 1, until),
            hint: None,
            first_bad: begun,
            last_bad,
            moved: false,
        };
        Some(Found {
            finding,
            from,
            over,
        })
    }

    /// The spell up to the last bad packet that a fault explains best, and since when.
    fn burst(&self, kind: Kind, from: i64, to: i64) -> Option<(i64, Posterior)> {
        let mut bad: Vec<i64> = self
            .chain
            .iter()
            .chain(&self.leaves)
            .filter(|s| !s.silent)
            .flat_map(|s| s.window.between(from, to))
            .filter(|e| kind.is_bad(e) == Some(true))
            .map(|e| e.at)
            .collect();
        bad.sort_unstable();
        let last = *bad.last()?;
        BURSTS_MS
            .iter()
            .map(|length| {
                let start = bad[bad.partition_point(|at| *at < last - length)] - 1;
                (start, self.explain(kind, start, last))
            })
            .max_by(|a, b| a.1.evidence.total_cmp(&b.1.evidence))
    }

    /// The spell after `from` that is most likely what was felt at `felt`.
    fn spell(&self, kind: Kind, from: i64, felt: i64) -> Option<Finding> {
        let stations = || self.chain.iter().chain(&self.leaves).filter(|s| !s.silent);
        let mut starts: Vec<i64> = stations()
            .flat_map(|s| s.window.between(from, self.horizon))
            .filter(|e| kind.is_bad(e) == Some(true))
            .map(|e| e.at)
            .collect();
        starts.sort_unstable();
        starts.dedup();
        let period = (self.horizon - from).max(1) as f64;
        let mut best: Option<(f64, i64, i64, Posterior)> = None;
        for start in starts {
            let distant = match start - felt {
                late if late > 1_000 => TOO_LATE,
                early if early < -REACTION_MS => LONG_AGO,
                _ => 0.0,
            };
            for length in SPELLS_MS {
                let end = (start + length).min(self.horizon);
                let posterior = self.explain(kind, start - 1, end);
                // The worst one of many always looks bad, even where all is well.
                let picked = (period / length as f64).max(1.0) * SPELLS_MS.len() as f64;
                let evidence = posterior.evidence - picked.ln() - distant;
                if best.as_ref().is_none_or(|b| evidence > b.0) {
                    best = Some((evidence, start, end, posterior));
                }
            }
        }
        let (evidence, start, end, posterior) = best?;
        let mut place = locate(&posterior, &self.chain_roles, &self.leaf_roles);
        let own = 1.0 / (1.0 + (-posterior.evidence).exp());
        let share = 1.0 / (1.0 + (-evidence).exp()) / own.max(f64::MIN_POSITIVE);
        place.p_fault = (place.p_fault * share).min(1.0);
        place.p_here = (place.p_here * share).min(1.0);
        if place.p_fault < MAYBE_FAULT {
            return None;
        }

        let affected = self.affected(&place);
        let count = |kind| {
            let counts = affected
                .iter()
                .map(|s| s.window.counts(kind, start - 1, end));
            counts.fold((0, 0), |sum, c| (sum.0 + c.bad, sum.1 + c.total))
        };
        let (bad, total) = count(kind);
        let last_bad = affected
            .iter()
            .flat_map(|s| s.window.between(start - 1, end))
            .filter(|e| kind.is_bad(e) == Some(true))
            .map(|e| e.at)
            .max()?;
        if (bad as usize) < self.rules.min_bad {
            return None;
        }
        let dead = self.silence(start - 1, OUTAGE_MS);
        let fault = match kind {
            _ if kind != Kind::LargeLoss && dead.is_some() => FaultKind::Outage,
            Kind::LargeLoss => FaultKind::LargeLoss,
            _ if count(Kind::Loss).0 * 2 >= bad => FaultKind::Loss,
            _ => FaultKind::Delay,
        };
        let level = if place.segments.len() > 1 {
            Level::Low
        } else if place.p_here >= HIGH && bad >= 5 {
            Level::High
        } else if place.p_here >= MEDIUM && bad >= 3 {
            Level::Medium
        } else {
            Level::Low
        };
        let timed = match fault {
            FaultKind::Delay => Kind::Late,
            _ => Kind::Loss,
        };
        Some(Finding {
            kind: fault,
            segments: place.segments,
            p_fault: place.p_fault,
            confidence: place.p_here,
            level,
            evidence,
            rate: f64::from(bad) / f64::from(total.max(1)),
            added_us: self.added_latency(timed, &affected, start - 1, last_bad),
            hint: None,
            first_bad: start,
            last_bad,
            moved: false,
        })
    }

    fn affected(&self, place: &Place) -> Vec<&Station<'_>> {
        let chain = self.chain.iter().skip(place.chain_from);
        let leaves = self
            .leaves
            .iter()
            .enumerate()
            .filter(|(i, _)| place.leaf_mask >> i & 1 == 1)
            .map(|(_, s)| s);
        chain.chain(leaves).filter(|s| !s.silent).copied().collect()
    }

    /// How much later than usual the affected targets answered, at the median.
    fn added_latency(&self, kind: Kind, affected: &[&Station], from: i64, to: i64) -> Option<u32> {
        let mut added: Vec<u32> = affected
            .iter()
            .filter_map(|s| {
                let sent = s.window.between(from, to);
                let mut replies: Vec<u32> = sent
                    .filter(|e| !e.large && (e.late || kind != Kind::Late))
                    .filter_map(|e| e.rtt_us)
                    .collect();
                let median = crate::stats::median(&mut replies)?;
                Some(median.saturating_sub(s.baseline_us?))
            })
            .collect();
        crate::stats::median(&mut added)
    }

    /// The latest spell of at least `length` since `from` in which no comparison server answered.
    fn silence(&self, from: i64, length: i64) -> Option<Silence> {
        let leaves: Vec<&Window> = self
            .leaves
            .iter()
            .filter(|s| !s.silent)
            .map(|s| s.window)
            .collect();
        let mut answers: Vec<i64> = leaves
            .iter()
            .flat_map(|w| w.between(from, self.horizon))
            .filter(|e| e.rtt_us.is_some())
            .map(|e| e.at)
            .collect();
        answers.sort_unstable();
        // Nothing sent between two answers in a row was answered, so all of it was lost.
        let mut until = self.horizon;
        let mut ended = false;
        for answer in answers.into_iter().rev().chain([from]) {
            if until - answer >= length {
                let lost: Vec<(i64, i64)> = leaves
                    .iter()
                    .map(|w| w.between(answer, until))
                    .filter(|sent| sent.clone().count() >= OUTAGE_PACKETS)
                    .filter_map(|mut sent| {
                        let first = sent.next()?.at;
                        Some((first, sent.next_back()?.at))
                    })
                    .collect();
                let first = lost.iter().map(|l| l.0).min();
                let last = lost.iter().map(|l| l.1).max();
                if let (Some(first), Some(last)) = (first, last) {
                    if lost.len() == leaves.len() && until - first >= length {
                        return Some(Silence { first, last, ended });
                    }
                }
            }
            until = answer - 1;
            ended = true;
        }
        None
    }

    /// Remarks on what is left after `floor`, which no fault explains.
    fn notes(&self, active: Option<&Finding>, floor: i64) -> Vec<Note> {
        const RECENT_MS: i64 = 40_000;
        let from = (self.horizon - RECENT_MS).max(floor);
        let mut notes = Vec::new();
        let answers = |s: &Station| {
            let c = s.window.counts(Kind::Loss, from, self.horizon);
            c.total > 0 && c.bad * 2 < c.total
        };
        for (i, station) in self.chain.iter().enumerate() {
            let later_fine = self.chain[i + 1..].iter().any(|s| answers(s))
                || self.leaves.iter().any(|s| answers(s));
            if !later_fine {
                continue;
            }
            let lost = station.window.counts(Kind::Loss, from, self.horizon);
            let late = station.window.counts(Kind::Late, from, self.horizon);
            // Silent from the start, but it is too early to tell which of the two it is.
            let never_answered = lost.bad == lost.total;
            if station.silent || (never_answered && lost.total >= 5) {
                notes.push(Note::IgnoresPing { target: station.id });
            } else if active.is_none()
                && !never_answered
                && [lost, late]
                    .iter()
                    .any(|c| c.bad >= 3 && c.bad * 10 >= c.total)
            {
                notes.push(Note::NeglectsPing { target: station.id });
            }
        }

        if active.is_none() {
            let chain = self.counts(&self.chain, Kind::Loss, from, self.horizon);
            let leaves = self.counts(&self.leaves, Kind::Loss, from, self.horizon);
            let posterior = explain(&chain, &leaves, background(Kind::Loss), self.rules);
            let alone = posterior.partial.iter().find(|(mask, p)| {
                let i = mask.trailing_zeros() as usize;
                mask.count_ones() == 1
                    && *p >= MAYBE_FAULT
                    && self.leaf_roles[i] != Role::Game
                    && leaves[i].bad as usize >= self.rules.min_bad
            });
            let lost: u32 = leaves.iter().map(|c| c.bad).sum();
            match alone {
                Some((mask, _)) => notes.push(Note::DestinationOnly {
                    target: self.leaves[mask.trailing_zeros() as usize].id,
                }),
                None if lost > 0 => notes.push(Note::TooFewToJudge { lost }),
                None => {}
            }
        }
        notes
    }
}

/// How long the trouble may have lasted that somebody has just felt.
const SPELLS_MS: [i64; 6] = [400, 1_000, 2_500, 6_000, 15_000, 60_000];
/// Whoever feels something says so within this time.
const REACTION_MS: i64 = 10_000;
/// How much less likely, as a logarithm, trouble is meant that is further back than that, or that
/// only began afterwards.
const LONG_AGO: f64 = 1.5;
const TOO_LATE: f64 = 2.5;

/// Explains what was felt at `felt`, from what was sent after `from` and up to `to`. It takes less
/// than `judge` to be convinced, because there was a reason to ask.
pub fn look_back(stations: &[Station], from: i64, felt: i64, to: i64) -> Option<Finding> {
    let search = Search::new(stations, to, ASKED)?;
    [Kind::Loss, Kind::Late, Kind::Trouble, Kind::LargeLoss]
        .into_iter()
        .filter_map(|kind| search.spell(kind, from, felt))
        .max_by(|a, b| a.evidence.total_cmp(&b.evidence))
}

/// Judges everything sent after `floor` and up to `horizon`. Later packets may still be on their
/// way, and counting only the replies that are already back would make a bad line look good.
pub fn judge(stations: &[Station], horizon: i64, floor: i64) -> Verdict {
    let mut verdict = Verdict {
        floor,
        ..Verdict::default()
    };
    let Some(search) = Search::new(stations, horizon, WATCHING) else {
        return verdict;
    };

    let mut over = Vec::new();
    let loss = search.settle(Kind::Loss, floor, &mut over);
    let late = search.settle(Kind::Late, floor, &mut over);
    // Long packets only matter on their own when short ones get through.
    let short_ones_fine = over
        .iter()
        .filter(|f| f.kind == FaultKind::Loss)
        .fold(floor, |from, f| from.max(f.last_bad));
    let large = match loss {
        None => search.settle(Kind::LargeLoss, short_ones_fine, &mut over),
        Some(_) => None,
    };
    let slowed = late.as_ref().is_some_and(Finding::is_sure)
        || over
            .iter()
            .any(|f| f.kind == FaultKind::Delay && f.is_sure());
    let hint = |kind: FaultKind| match kind {
        FaultKind::Loss | FaultKind::LargeLoss if !slowed => Hint::WeakLink,
        _ => Hint::Congestion,
    };

    for finding in &mut over {
        finding.hint = Some(hint(finding.kind));
        verdict.floor = verdict.floor.max(finding.last_bad);
    }
    verdict.over = over;

    // Loss outranks delay, and anything certain outranks anything doubtful.
    let mut active: Vec<Finding> = [loss, late, large].into_iter().flatten().collect();
    let certain = active.iter().position(Finding::is_sure);
    let doubtful =
        (0..active.len()).max_by(|a, b| active[*a].p_fault.total_cmp(&active[*b].p_fault));
    if let Some(index) = certain.or(doubtful) {
        let mut finding = active.swap_remove(index);
        finding.hint = Some(hint(finding.kind));
        // A slow line that goes dead sends no more late replies, but no prompt ones either.
        for mut other in active {
            if finding.is_sure() && other.last_bad < finding.first_bad {
                other.hint = Some(hint(other.kind));
                other.moved = true;
                verdict.floor = verdict.floor.max(other.last_bad);
                verdict.over.push(other);
            }
        }
        if finding.kind == FaultKind::Loss {
            // The silence may have begun with a fault somewhere else, so it counts from the floor.
            let silence = search.silence(verdict.floor, OUTAGE_MS);
            if let Some(silence) = silence.filter(|s| !s.ended) {
                finding.kind = FaultKind::Outage;
                finding.hint = Some(Hint::Cut);
                finding.first_bad = silence.first;
                finding.rate = 1.0;
            }
        }
        verdict.active = Some(finding);
    }
    verdict.notes = search.notes(verdict.active.as_ref(), verdict.floor);
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(bad: u32, total: u32) -> Counts {
        Counts { total, bad }
    }

    fn place(chain: &[Counts], leaves: &[Counts]) -> Place {
        let roles = [Role::Router, Role::Provider];
        let far = [Role::Internet, Role::Internet, Role::Game];
        let posterior = explain(chain, leaves, 0.005, WATCHING);
        locate(&posterior, &roles[..chain.len()], &far[..leaves.len()])
    }

    #[test]
    fn a_clean_line_is_healthy() {
        assert!(place(&[c(0, 30), c(0, 30)], &[c(0, 30), c(0, 30)]).p_fault < 0.01);
    }

    #[test]
    fn total_loss_after_the_router_is_certain_within_seconds() {
        let p = place(&[c(0, 6), c(6, 6)], &[c(6, 6), c(6, 6)]);
        assert_eq!(p.segments, vec![Segment::RouterProvider]);
        assert!(p.p_here > 0.99, "{}", p.p_here);
    }

    #[test]
    fn a_silent_device_widens_the_place_instead_of_moving_it() {
        let p = place(&[c(0, 60), c(0, 0)], &[c(20, 60), c(22, 60)]);
        assert_eq!(p.segments, vec![Segment::RouterProvider, Segment::Provider]);
        assert!(p.p_fault > 0.99);
    }

    #[test]
    fn a_lone_far_target_is_never_blamed_on_the_provider_with_confidence() {
        let p = place(&[c(0, 60), c(0, 60)], &[c(30, 60)]);
        assert!(p.p_fault < SURE_FAULT, "{}", p.p_fault);
    }

    #[test]
    fn two_of_three_far_targets_point_beyond_the_provider() {
        let p = place(&[c(0, 60), c(0, 60)], &[c(30, 60), c(28, 60), c(0, 60)]);
        assert_eq!(p.segments, vec![Segment::Provider]);
        assert_eq!(p.leaf_mask, 0b011);
    }

    #[test]
    fn an_unknown_provider_device_is_admitted() {
        let posterior = explain(&[c(0, 30)], &[c(30, 30), c(30, 30)], 0.005, WATCHING);
        let p = locate(
            &posterior,
            &[Role::Router],
            &[Role::Internet, Role::Internet],
        );
        assert_eq!(p.segments, vec![Segment::RouterProvider, Segment::Provider]);
    }
}
