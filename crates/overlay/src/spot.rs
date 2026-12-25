//! Where the small window lies on the screen.

use serde::{Deserialize, Serialize};

/// A place on whatever screen the game is on: 0 is the left or upper edge and 1 the right or lower
/// one. So it stays at its edge when it grows, and when the screen changes its size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub x: f32,
    pub y: f32,
}

/// In pixels. The lower right corner lies outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Default for Spot {
    /// At the right edge above the middle, where the game shows nothing of its own.
    fn default() -> Self {
        Spot { x: 1.0, y: 0.4 }
    }
}

impl Spot {
    /// The upper left corner of a window of this size.
    pub fn on(self, screen: Area, (width, height): (i32, i32)) -> (i32, i32) {
        let along = |part: f32, from: i32, to: i32, size: i32| {
            let room = (to - from - size).max(0) as f32;
            from + (part.clamp(0.0, 1.0) * room).round() as i32
        };
        (
            along(self.x, screen.left, screen.right, width),
            along(self.y, screen.top, screen.bottom, height),
        )
    }

    /// The spot that leads to where this window lies now.
    pub fn of(window: Area, screen: Area) -> Spot {
        let part = |at: i32, from: i32, to: i32, size: i32| match to - from - size {
            room @ 1.. => ((at - from) as f32 / room as f32).clamp(0.0, 1.0),
            _ => 0.0,
        };
        let (width, height) = (window.right - window.left, window.bottom - window.top);
        Spot {
            x: part(window.left, screen.left, screen.right, width),
            y: part(window.top, screen.top, screen.bottom, height),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area {
        left: 1920,
        top: -200,
        right: 1920 + 2560,
        bottom: -200 + 1440,
    };

    #[test]
    fn it_grows_away_from_its_edge() {
        let right = Spot { x: 1.0, y: 0.4 };
        let (small, large) = (right.on(SCREEN, (80, 40)), right.on(SCREEN, (240, 40)));
        assert_eq!(small.0 + 80, SCREEN.right);
        assert_eq!(large.0 + 240, SCREEN.right);
        assert_eq!(small.1, large.1);
        let left = Spot { x: 0.0, y: 1.0 };
        assert_eq!(left.on(SCREEN, (80, 40)), (1920, 1200));
        assert_eq!(left.on(SCREEN, (240, 40)), (1920, 1200));
    }

    #[test]
    fn it_is_found_again_where_it_was_left() {
        for (x, y) in [(1920, -200), (3000, 400), (4400, 1200)] {
            let window = Area {
                left: x,
                top: y,
                right: x + 80,
                bottom: y + 40,
            };
            let spot = Spot::of(window, SCREEN);
            assert_eq!(spot.on(SCREEN, (80, 40)), (x, y));
        }
    }

    #[test]
    fn it_never_leaves_the_screen() {
        let outside = Area {
            left: 9_000,
            top: -900,
            right: 9_080,
            bottom: -860,
        };
        assert_eq!(Spot::of(outside, SCREEN), Spot { x: 1.0, y: 0.0 });
        let odd = Spot {
            x: 7.0,
            y: f32::NAN,
        };
        let (x, y) = odd.on(SCREEN, (80, 40));
        assert_eq!(x + 80, SCREEN.right);
        assert_eq!(y, SCREEN.top);
    }
}
