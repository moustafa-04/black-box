//! How the internet gets into this home. No measurement can tell, so the user says it. It decides
//! what a fault of the line is called, what one should look at first, and how much loss is a habit
//! of such a line. Like the language, there is one for the whole program.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Line {
    /// Nobody has said it.
    #[default]
    Unknown,
    Fiber,
    Dsl,
    /// The network of a cable television company.
    Coax,
    /// 4G or 5G.
    Mobile,
    Satellite,
    /// An antenna on the roof that looks at one of the provider.
    Radio,
    /// A network cable that leads to the provider, as in many buildings.
    Cable,
}

impl Line {
    pub const ALL: [Line; 8] = [
        Line::Unknown,
        Line::Fiber,
        Line::Dsl,
        Line::Coax,
        Line::Mobile,
        Line::Satellite,
        Line::Radio,
        Line::Cable,
    ];

    /// Other people share it, and it goes over the air.
    pub fn is_wireless(self) -> bool {
        matches!(self, Line::Mobile | Line::Satellite | Line::Radio)
    }

    /// The most packets, as a share, that a healthy line of this kind loses all the time.
    pub fn stray_loss(self) -> f64 {
        match self {
            Line::Satellite => 0.015,
            Line::Mobile | Line::Radio => 0.01,
            _ => 0.005,
        }
    }
}

/// Where it is stored.
pub const SETTING: &str = "line";

/// The app reads what is stored when it starts. Whatever only pretends keeps the cable.
static CURRENT: AtomicU8 = AtomicU8::new(7);
/// The PC has a SIM card and uses it.
static MOBILE: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// Tests run side by side, so each one has its own.
    static HERE: std::cell::Cell<Option<Line>> = const { std::cell::Cell::new(None) };
}

pub fn set(line: Line) {
    let index = Line::ALL.iter().position(|l| *l == line).unwrap_or(0);
    CURRENT.store(index as u8, Ordering::Relaxed);
}

pub fn current() -> Line {
    #[cfg(test)]
    if let Some(line) = HERE.get() {
        return line;
    }
    match chosen() {
        Line::Unknown if MOBILE.load(Ordering::Relaxed) => Line::Mobile,
        chosen => chosen,
    }
}

/// Windows says it when the PC itself is on the mobile network.
pub fn set_mobile(on: bool) {
    MOBILE.store(on, Ordering::Relaxed);
}

/// What the user has said.
pub fn chosen() -> Line {
    Line::ALL[usize::from(CURRENT.load(Ordering::Relaxed)) % Line::ALL.len()]
}

#[cfg(test)]
pub(crate) fn within<T>(line: Line, work: impl FnOnce() -> T) -> T {
    let before = HERE.replace(Some(line));
    let result = work();
    HERE.set(before);
    result
}

pub fn parse(stored: &str) -> Line {
    serde_json::from_str(stored).unwrap_or_default()
}

pub fn in_words(line: Line) -> String {
    serde_json::to_string(&line).expect("it is a plain value")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_survives_being_stored() {
        for line in Line::ALL {
            assert_eq!(parse(&in_words(line)), line);
        }
        assert_eq!(parse("\"something of a later version\""), Line::Unknown);
        assert_eq!(current(), Line::Cable);
    }
}
