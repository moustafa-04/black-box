//! Draws the icon beside the clock. Every state has a shape of its own, so that it can be told
//! without seeing the color.

use blackbox_core::text_ar::Tone;

type Color = [u8; 3];

const GREEN: Color = [47, 191, 113];
const YELLOW: Color = [245, 192, 44];
const RED: Color = [240, 68, 58];
const GRAY: Color = [138, 151, 163];
const DARK: Color = [13, 16, 19];
const WHITE: Color = [255, 255, 255];

/// Samples per pixel in each direction, for smooth edges.
const FINE: u32 = 6;

/// A point in an icon that is 1 wide and 1 high.
#[derive(Clone, Copy)]
struct Point(f32, f32);

/// The pixels of the icon, as RGBA. A hollow one stands for the simulation.
pub fn draw(tone: Tone, hollow: bool, size: u32) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    let step = 1.0 / (size * FINE) as f32;
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 3];
            let mut covered = 0;
            for i in 0..FINE * FINE {
                let fine_x = (x * FINE + i % FINE) as f32 + 0.5;
                let fine_y = (y * FINE + i / FINE) as f32 + 0.5;
                if let Some(color) = color_at(tone, hollow, Point(fine_x * step, fine_y * step)) {
                    covered += 1;
                    for (sum, part) in sum.iter_mut().zip(color) {
                        *sum += u32::from(part);
                    }
                }
            }
            pixels.extend(sum.map(|s| (s / covered.max(1)) as u8));
            pixels.push((covered * 255 / (FINE * FINE)) as u8);
        }
    }
    pixels
}

fn color_at(tone: Tone, hollow: bool, p: Point) -> Option<Color> {
    let (color, ink) = match tone {
        Tone::Good => (GREEN, DARK),
        Tone::Doubt => (YELLOW, DARK),
        Tone::Bad => (RED, WHITE),
        Tone::Waiting => return dashed_ring(p).then_some(GRAY),
    };
    // How deep inside the shape the point is.
    let depth = match tone {
        Tone::Good => 0.48 - distance(p, Point(0.5, 0.5)),
        Tone::Doubt => triangle(p),
        _ => octagon(p),
    };
    let sign = match tone {
        Tone::Good => check(p),
        Tone::Doubt => exclamation(p),
        _ => cross(p),
    };
    match (depth >= 0.0, hollow) {
        (false, _) => None,
        (true, false) => Some(if sign { ink } else { color }),
        (true, true) => (sign || depth < 0.1).then_some(color),
    }
}

fn dashed_ring(p: Point) -> bool {
    let angle = (p.1 - 0.5).atan2(p.0 - 0.5) / std::f32::consts::TAU + 1.0;
    let ring = (0.33..=0.47).contains(&distance(p, Point(0.5, 0.5)));
    ring && (angle * 6.0).fract() < 0.62
}

fn triangle(Point(x, y): Point) -> f32 {
    // The distances from the lower side and from the two others.
    let side = (y - 0.02) * 0.47 - (x - 0.5).abs() * 0.883;
    side.min(0.95 - y)
}

fn octagon(Point(x, y): Point) -> f32 {
    let (dx, dy) = ((x - 0.5).abs(), (y - 0.5).abs());
    0.48 - dx.max(dy).max((dx + dy) * std::f32::consts::FRAC_1_SQRT_2)
}

fn check(p: Point) -> bool {
    let (low, high) = (Point(0.44, 0.67), Point(0.72, 0.35));
    stroke(p, Point(0.28, 0.52), low) || stroke(p, low, high)
}

fn exclamation(p: Point) -> bool {
    stroke(p, Point(0.5, 0.38), Point(0.5, 0.58)) || distance(p, Point(0.5, 0.79)) < 0.075
}

fn cross(p: Point) -> bool {
    stroke(p, Point(0.33, 0.33), Point(0.67, 0.67))
        || stroke(p, Point(0.67, 0.33), Point(0.33, 0.67))
}

/// Whether a thick line between two points covers this one.
fn stroke(p: Point, a: Point, b: Point) -> bool {
    let along = Point(b.0 - a.0, b.1 - a.1);
    let t = ((p.0 - a.0) * along.0 + (p.1 - a.1) * along.1) / (along.0.powi(2) + along.1.powi(2));
    let t = t.clamp(0.0, 1.0);
    distance(p, Point(a.0 + t * along.0, a.1 + t * along.1)) < 0.068
}

fn distance(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TONES: [Tone; 4] = [Tone::Good, Tone::Doubt, Tone::Bad, Tone::Waiting];

    const DARK_TASKBAR: f32 = 32.0;
    const LIGHT_TASKBAR: f32 = 243.0;

    /// All that is left of the smallest icon for somebody who sees no colors.
    fn brightness(tone: Tone, hollow: bool, behind: f32) -> Vec<f32> {
        let pixels = draw(tone, hollow, 16);
        assert_eq!(pixels.len(), 16 * 16 * 4);
        let shade = |p: &[u8]| {
            let [r, g, b, alpha] = [p[0], p[1], p[2], p[3]].map(f32::from);
            let light = 0.299 * r + 0.587 * g + 0.114 * b;
            behind + (light - behind) * alpha / 255.0
        };
        pixels.chunks(4).map(shade).collect()
    }

    #[test]
    fn every_state_can_be_told_without_its_color() {
        for (hollow, behind) in [
            (false, DARK_TASKBAR),
            (false, LIGHT_TASKBAR),
            (true, DARK_TASKBAR),
            (true, LIGHT_TASKBAR),
        ] {
            for (i, one) in TONES.iter().enumerate() {
                for other in &TONES[i + 1..] {
                    let a = brightness(*one, hollow, behind);
                    let b = brightness(*other, hollow, behind);
                    let different = a.iter().zip(&b).filter(|(a, b)| (*a - *b).abs() > 40.0);
                    let different = different.count();
                    assert!(
                        different >= 20,
                        "{one:?} {other:?} {hollow} {behind}: {different}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_simulation_cannot_be_mistaken_for_the_real_thing() {
        for tone in [Tone::Good, Tone::Doubt, Tone::Bad] {
            let filled = |hollow| {
                let pixels = draw(tone, hollow, 16);
                pixels.chunks(4).filter(|p| p[3] > 127).count()
            };
            assert!(filled(true) * 10 < filled(false) * 8, "{tone:?}");
        }
    }

    /// Writes the icons for looking at them: `ICONS=folder cargo test -p blackbox icon`.
    #[test]
    fn they_can_be_looked_at() {
        let Some(folder) = std::env::var_os("ICONS") else {
            return;
        };
        for size in [16, 20, 24, 32, 256] {
            for tone in TONES {
                for hollow in [false, true] {
                    let name = format!("{tone:?}-{hollow}-{size}.rgba");
                    let path = std::path::Path::new(&folder).join(name);
                    std::fs::write(path, draw(tone, hollow, size)).unwrap();
                }
            }
        }
    }
}
