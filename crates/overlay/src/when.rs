//! Whether the small window is there.

use serde::{Deserialize, Serialize};

/// When the small window is there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    #[default]
    Always,
    /// Only while something is wrong. Then nothing lies over the game the rest of the time.
    Trouble,
    Never,
}

impl When {
    /// Hides the small window, or brings it back as it was. `before` is how it was there last.
    pub fn toggled(self, before: When) -> When {
        match (self, before) {
            (When::Never, When::Never) => When::Always,
            (When::Never, before) => before,
            _ => When::Never,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::When::*;

    #[test]
    fn it_comes_back_as_it_was() {
        for before in [Always, Trouble] {
            assert_eq!(before.toggled(before), Never);
            assert_eq!(Never.toggled(before), before);
        }
        // Hidden before anybody remembered how it was.
        assert_eq!(Never.toggled(Never), Always);
    }
}
