//! The keys that can mark a moment of lag: those that nobody needs while playing.

use std::fmt;

/// The code that the page and Windows know the key by.
const KEYS: [(&str, &str, u16); 19] = [
    ("F1", "F1", 0x70),
    ("F2", "F2", 0x71),
    ("F3", "F3", 0x72),
    ("F4", "F4", 0x73),
    ("F5", "F5", 0x74),
    ("F6", "F6", 0x75),
    ("F7", "F7", 0x76),
    ("F8", "F8", 0x77),
    ("F9", "F9", 0x78),
    ("F10", "F10", 0x79),
    // F12 belongs to the debuggers of Windows.
    ("F11", "F11", 0x7a),
    ("Insert", "Insert", 0x2d),
    ("Delete", "Delete", 0x2e),
    ("Home", "Home", 0x24),
    ("End", "End", 0x23),
    ("PageUp", "Page Up", 0x21),
    ("PageDown", "Page Down", 0x22),
    ("Pause", "Pause", 0x13),
    ("ScrollLock", "Scroll Lock", 0x91),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key(usize);

impl Default for Key {
    /// Overwatch uses it only for watching another player.
    fn default() -> Self {
        Key::from_code("F8").expect("it is in the list")
    }
}

impl Key {
    /// `code` is what a page calls the key in a `KeyboardEvent`.
    pub fn from_code(code: &str) -> Option<Key> {
        KEYS.iter().position(|(c, ..)| *c == code).map(Key)
    }

    pub fn code(self) -> &'static str {
        KEYS[self.0].0
    }

    /// What Windows calls it: a virtual key code.
    pub fn number(self) -> u16 {
        KEYS[self.0].2
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(KEYS[self.0].1)
    }
}

/// Finds out whether the key was pressed, by asking Windows for its state now and then.
///
/// That is only for a game that takes the hotkeys of all other programs away. As long as Windows
/// reports the key by itself, there is no reason to ask often.
#[derive(Debug, Default)]
pub struct Listener {
    down: bool,
    /// Windows does not report the key, so it has to be asked often.
    alone: bool,
}

impl Listener {
    /// Whether it is necessary to ask often.
    pub fn is_alone(&self) -> bool {
        self.alone
    }

    /// For another key, or the same one after a break.
    pub fn start_over(&mut self) {
        self.down = false;
    }

    /// The state of the key right now, and whether Windows has just reported it by itself.
    /// Returns whether this is a press that nobody has reported.
    pub fn look(&mut self, down: bool, since_last: bool, reported: bool) -> bool {
        let pressed = (down || since_last) && !self.down;
        self.down = down;
        if reported {
            self.alone = false;
            return false;
        }
        self.alone |= pressed;
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_known_by_its_code() {
        for (code, name, number) in KEYS {
            let key = Key::from_code(code).unwrap();
            assert_eq!((key.code(), key.number()), (code, number));
            assert_eq!(key.to_string(), name);
        }
        for code in ["F12", "KeyW", "Space", "", "f8"] {
            assert_eq!(Key::from_code(code), None, "{code}");
        }
        assert_eq!(Key::default().to_string(), "F8");
    }

    #[test]
    fn a_reported_press_counts_only_once() {
        let mut listener = Listener::default();
        assert!(!listener.look(false, false, false));
        assert!(!listener.look(true, true, true));
        assert!(!listener.look(true, false, false), "it is still held");
        assert!(!listener.is_alone());
        assert!(!listener.look(false, false, false));
    }

    #[test]
    fn a_press_that_windows_keeps_to_itself_is_noticed() {
        let mut listener = Listener::default();
        // Too short to be seen down.
        assert!(listener.look(false, true, false));
        assert!(listener.is_alone());
        assert!(listener.look(true, true, false));
        assert!(!listener.look(true, false, false));
        assert!(!listener.look(false, false, false));
        assert!(listener.look(true, true, false));
        // The next game leaves the hotkeys alone.
        listener.look(false, false, false);
        assert!(!listener.look(true, true, true));
        assert!(!listener.is_alone());
    }
}
