//! Listens to the optional service that times the game's packets, for as long as the game runs.

use lagsight_core::log;
use lagsight_core::pc::Measured;
use lagsight_core::runner::{Events, Listening, Report};
use lagsight_core::stream::Packet;
use lagsight_traffic::client::{self, Line};
use lagsight_traffic::message::Message;
use lagsight_traffic::win::{ticks, ticks_per_second, Event, Result};
use lagsight_traffic::VERSION;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows_sys::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_INVALID_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY,
    ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_MARKED_FOR_DELETE,
};

/// How often it is tried again. The user may install the service in the middle of a game.
const AGAIN_MS: u32 = 3_000;
/// How long the service may take to answer after it was started, and how often that is checked.
const TRIES: u32 = 100;
const BETWEEN_TRIES_MS: u32 = 50;
/// It reports ten times per second. If it says nothing for so long, something is wrong with it.
const SILENT_MS: u32 = 5_000;
/// It says what the programs have moved once per second, never more often.
const USAGE_EVERY_MS: i64 = 1_000;

/// Listens while a game runs.
#[derive(Debug, Default)]
pub struct Listener {
    stop: Mutex<Option<Arc<Event>>>,
}

impl Listener {
    pub fn listen(&self, events: &Events, on: bool) {
        let mut stop = self.stop.lock().unwrap();
        if !on {
            if let Some(stop) = stop.take() {
                stop.set();
            }
        } else if stop.is_none() {
            let Ok(event) = Event::new().map(Arc::new) else {
                return;
            };
            *stop = Some(event.clone());
            let events = events.clone();
            let run = move || follow(&events, &event);
            let thread = std::thread::Builder::new().name("traffic".to_owned());
            thread.spawn(run).expect("a thread can be started");
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.get_mut().unwrap().take() {
            stop.set();
        }
    }
}

/// Whatever goes wrong with the service, it is tried again until the game is over.
fn follow(events: &Events, stop: &Event) {
    while let Err(why) = hear(events, stop) {
        events.listening(match why {
            Why::Outdated => Listening::Outdated,
            Why::Error(ERROR_SERVICE_DOES_NOT_EXIST | ERROR_SERVICE_MARKED_FOR_DELETE) => {
                Listening::Missing
            }
            Why::Error(error) => Listening::Fails { error },
        });
        if stop.wait(AGAIN_MS) {
            return;
        }
    }
}

/// Why nothing comes from the service.
#[derive(Debug, PartialEq)]
enum Why {
    Outdated,
    Error(u32),
}

impl From<u32> for Why {
    fn from(error: u32) -> Why {
        Why::Error(error)
    }
}

/// Starts the service and passes on what it says. Returns when nobody wants to know any more.
fn hear(events: &Events, stop: &Event) -> std::result::Result<(), Why> {
    let Some(mut line) = connect(stop)? else {
        return Ok(());
    };
    let mut hearing = Hearing::new(Clock::of(events));
    let mut buffer = vec![0; 16 << 10];
    let mut waiting = Vec::new();
    loop {
        let read = match line.read(&mut buffer, stop, SILENT_MS) {
            Err(ERROR_OPERATION_ABORTED) if stop.wait(0) => return Ok(()),
            read => read?,
        };
        waiting.extend(&buffer[..read]);
        let mut rest = &waiting[..];
        while let Some(message) = Message::take(&mut rest).map_err(|_| ERROR_INVALID_DATA)? {
            match hearing.take(message)? {
                Said::Nothing => {}
                Said::Refused(error) => events.listening(Listening::Fails { error }),
                Said::Report(report) => {
                    events.listening(Listening::Works);
                    if !events.report(report) {
                        return Ok(());
                    }
                }
            }
        }
        let taken = waiting.len() - rest.len();
        waiting.drain(..taken);
    }
}

/// `None` if `stop` happens first.
fn connect(stop: &Event) -> Result<Option<Line>> {
    let mut last = ERROR_FILE_NOT_FOUND;
    for _ in 0..TRIES {
        // It may have ended just now, because nobody listened.
        client::start()?;
        match Line::open() {
            Ok(line) => return Ok(Some(line)),
            Err(error @ (ERROR_FILE_NOT_FOUND | ERROR_PIPE_BUSY)) => last = error,
            Err(error) => return Err(error),
        }
        if stop.wait(BETWEEN_TRIES_MS) {
            return Ok(None);
        }
    }
    Err(last)
}

/// Turns the counter of Windows into the time of the app. Both go by the same clock.
#[derive(Debug, Clone, Copy)]
struct Clock {
    /// One moment, by both of them.
    ticks: u64,
    us: i64,
    per_second: u64,
}

impl Clock {
    fn of(events: &Events) -> Clock {
        let look = |_| {
            let before = ticks();
            let us = events.at(Instant::now());
            let clock = Clock {
                ticks: before,
                us,
                per_second: ticks_per_second(),
            };
            (ticks() - before, clock)
        };
        // Where another program came between the two looks, they do not belong together.
        let best = (0..5).map(look).min_by_key(|(took, _)| *took);
        best.expect("there were some").1
    }

    /// In microseconds.
    fn at(&self, ticks: u64) -> i64 {
        let passed = i128::from(ticks) - i128::from(self.ticks);
        let us = passed * 1_000_000 / i128::from(self.per_second.max(1));
        self.us.saturating_add(us as i64)
    }
}

/// What to pass on.
#[derive(Debug)]
enum Said {
    Nothing,
    Refused(u32),
    Report(Report),
}

/// Collects what the service says until it is a report.
#[derive(Debug)]
struct Hearing {
    clock: Clock,
    packets: Vec<Packet>,
    /// Bytes received and sent, by program id.
    programs: Vec<(u32, u64, u64)>,
    /// When the programs were last mentioned.
    counted: Option<i64>,
    /// How many notes Windows has dropped, or nothing if there was no report yet.
    dropped: Option<u32>,
}

impl Hearing {
    fn new(clock: Clock) -> Hearing {
        Hearing {
            clock,
            packets: Vec::new(),
            programs: Vec::new(),
            counted: None,
            dropped: None,
        }
    }

    fn take(&mut self, message: Message) -> std::result::Result<Said, Why> {
        match message {
            Message::Hello { version } if version != VERSION => {
                log!("the service speaks version {version}, and the app {VERSION}");
                return Err(Why::Outdated);
            }
            Message::Hello { .. } => {}
            Message::Refused { error } => {
                // What happens until it is allowed to listen is not noted.
                self.dropped = None;
                return Ok(Said::Refused(error));
            }
            Message::Packet(packet) => self.packets.push(Packet {
                at: self.clock.at(packet.ticks),
                incoming: packet.incoming,
                size: packet.size,
                remote: packet.remote,
            }),
            Message::Usage(usage) => {
                self.programs
                    .push((usage.program, usage.received, usage.sent));
            }
            Message::Until { ticks, dropped } => {
                let until = self.clock.at(ticks);
                return Ok(Said::Report(Report {
                    packets: std::mem::take(&mut self.packets),
                    until,
                    missed: self.dropped.replace(dropped) != Some(dropped),
                    measured: self.measured(until / 1_000),
                }));
            }
        }
        Ok(Said::Nothing)
    }

    /// How much the programs have moved, if they were just mentioned.
    fn measured(&mut self, now: i64) -> Option<Measured> {
        if self.programs.is_empty() {
            return None;
        }
        let before = self.counted.replace(now);
        let programs = std::mem::take(&mut self.programs);
        // What was moved before it began to count would be too much for the time.
        before.map(|before| Measured {
            passed_ms: (now - before).max(USAGE_EVERY_MS),
            programs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lagsight_traffic::message::{self, Usage};
    use std::net::{Ipv4Addr, SocketAddrV4};

    const SERVER: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), 26_503);
    /// Ten million ticks per second, like on most PCs. The app began a second ago.
    const CLOCK: Clock = Clock {
        ticks: 50_000_000,
        us: 1_000_000,
        per_second: 10_000_000,
    };

    fn packet(ticks: u64) -> Message {
        Message::Packet(message::Packet {
            ticks,
            incoming: true,
            size: 380,
            remote: SERVER,
        })
    }

    #[track_caller]
    fn report(hearing: &mut Hearing, ticks: u64, dropped: u32) -> Report {
        match hearing.take(Message::Until { ticks, dropped }) {
            Ok(Said::Report(report)) => report,
            other => panic!("{other:?} is no report"),
        }
    }

    #[test]
    fn both_clocks_agree() {
        assert_eq!(CLOCK.at(50_000_000), 1_000_000);
        assert_eq!(CLOCK.at(50_160_005), 1_016_000);
        assert_eq!(CLOCK.at(49_990_000), 999_000);
        // Whatever comes in, nothing breaks.
        let _ = (CLOCK.at(0), CLOCK.at(u64::MAX));
    }

    #[test]
    fn packets_are_passed_on_with_their_times() {
        let mut hearing = Hearing::new(CLOCK);
        hearing.take(Message::Hello { version: VERSION }).unwrap();
        hearing.take(packet(50_100_000)).unwrap();
        hearing.take(packet(50_260_000)).unwrap();
        let first = report(&mut hearing, 50_260_000, 0);
        let times: Vec<i64> = first.packets.iter().map(|p| p.at).collect();
        assert_eq!(times, [1_010_000, 1_026_000]);
        assert_eq!(first.packets[0].remote, SERVER);
        assert_eq!(first.until, 1_026_000);
        // Nobody knows what happened before.
        assert!(first.missed);
        let second = report(&mut hearing, 51_260_000, 0);
        assert_eq!((second.packets.len(), second.missed), (0, false));
    }

    #[test]
    fn it_is_told_when_notes_are_missing() {
        let mut hearing = Hearing::new(CLOCK);
        let missed = [0, 0, 3, 3].map(|dropped| report(&mut hearing, 1, dropped).missed);
        assert_eq!(missed, [true, false, true, false]);
        // It was not allowed to listen for a while.
        let refused = hearing.take(Message::Refused { error: 5 });
        assert!(matches!(refused, Ok(Said::Refused(5))));
        assert!(report(&mut hearing, 1, 3).missed);
    }

    #[test]
    fn a_service_of_another_version_is_not_understood() {
        let mut hearing = Hearing::new(CLOCK);
        let hello = Message::Hello {
            version: VERSION + 1,
        };
        assert_eq!(hearing.take(hello).unwrap_err(), Why::Outdated);
    }

    #[test]
    fn what_programs_move_belongs_to_a_time() {
        let mut hearing = Hearing::new(CLOCK);
        let mut second = |ticks| {
            let usage = Usage {
                program: 7,
                received: 1_250_000,
                sent: 10,
            };
            hearing.take(Message::Usage(usage)).unwrap();
            report(&mut hearing, ticks, 0).measured
        };
        assert_eq!(second(60_000_000), None);
        let measured = second(71_000_000).unwrap();
        assert_eq!(measured.passed_ms, 1_100);
        assert_eq!(measured.programs, [(7, 1_250_000, 10)]);
        // The last note was old, because hardly anything moved.
        assert_eq!(second(71_100_000).unwrap().passed_ms, USAGE_EVERY_MS);
        assert_eq!(report(&mut hearing, 80_000_000, 0).measured, None);
    }
}
