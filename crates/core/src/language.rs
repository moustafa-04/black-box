//! In which language the app speaks. There is one for the whole program, because everything that it
//! says is meant for the same person.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    Arabic,
    English,
}

static ENGLISH: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// Tests run side by side, so each one has its own.
    static HERE: std::cell::Cell<Option<Language>> = const { std::cell::Cell::new(None) };
}

pub fn set(language: Language) {
    ENGLISH.store(language == Language::English, Ordering::Relaxed);
}

pub fn current() -> Language {
    #[cfg(test)]
    if let Some(language) = HERE.get() {
        return language;
    }
    match ENGLISH.load(Ordering::Relaxed) {
        true => Language::English,
        false => Language::Arabic,
    }
}

#[cfg(test)]
pub(crate) fn within<T>(language: Language, work: impl FnOnce() -> T) -> T {
    let before = HERE.replace(Some(language));
    let result = work();
    HERE.set(before);
    result
}

/// One of two texts: the Arabic one, or the English one.
#[macro_export]
macro_rules! tr {
    ($arabic:expr, $english:expr $(,)?) => {
        match $crate::language::current() {
            $crate::language::Language::Arabic => $arabic,
            $crate::language::Language::English => $english,
        }
    };
}

/// The same with values in it, as in `format!`.
#[macro_export]
macro_rules! trf {
    ($arabic:literal, $english:literal $(, $value:expr)* $(,)?) => {
        match $crate::language::current() {
            $crate::language::Language::Arabic => format!($arabic $(, $value)*),
            $crate::language::Language::English => format!($english $(, $value)*),
        }
    };
}
