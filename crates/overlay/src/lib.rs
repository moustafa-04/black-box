//! The small window over the game, and the key that marks a moment of lag.
//!
//! It is an ordinary Windows window that lies on top of the others and lets every click through.
//! Nothing here touches the game: no hook, no handle to its process, no look at its picture.

pub mod icon;
pub mod key;
pub mod picture;
pub mod spot;
mod text;
pub mod when;
#[cfg(windows)]
mod window;

use key::Key;
use picture::Face;
use spot::Spot;

/// What the small window and the key are for right now.
#[derive(Debug, Clone, PartialEq)]
pub struct Wishes {
    /// What to show, if anything.
    pub face: Option<Face>,
    pub spot: Spot,
    /// The process ids of the game. The window and the key are only there while it is played.
    /// Without a game they are always there.
    pub game: Vec<u32>,
    pub key: Option<Key>,
}

/// Whoever wants the small window. All of these are called on its thread.
pub trait Host {
    /// Asked several times a second. `None` ends it.
    fn wishes(&mut self) -> Option<Wishes>;
    /// The user felt lag.
    fn pressed(&mut self);
    /// The user has dragged the window to another place.
    fn moved(&mut self, spot: Spot);
    /// The user is back in the game, where nothing can be dragged.
    fn settled(&mut self);
}

/// Shows the small window until the host wants no more of it.
#[cfg(windows)]
pub use window::run;
