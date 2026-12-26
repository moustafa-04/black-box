//! Draws the small window. It is a dark pill that holds the state and the reply time, and grows to
//! the left when there is more to say.

use crate::icon;
use crate::text::{Font, Line};
use lagsight_core::glance::Glance;
use lagsight_core::language::{self, Language};
use lagsight_core::text::Tone;
use lagsight_core::tr;

type Color = [u8; 3];

const GROUND: Color = [13, 16, 19];
const TEXT: Color = [237, 241, 244];
const MUTED: Color = [166, 177, 187];
const EDGE: Color = [92, 104, 115];
const DOUBT: Color = [245, 192, 44];
const BAD: Color = [255, 98, 82];

/// All of these are in units of the screen's scale.
const HEIGHT: f32 = 27.0;
/// Room for the soft shadow.
const AROUND: f32 = 6.0;
const PADDING: f32 = 10.0;
const ICON: f32 = 15.0;
const NEAR: f32 = 6.0;
const APART: f32 = 10.0;

const PING: f32 = 14.0;
const UNIT: f32 = 10.5;
const WORDS: f32 = 13.0;

/// What the small window has to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub glance: Glance,
    /// It is only a simulation, and says so.
    pub simulated: bool,
    /// It waits to be dragged to another place.
    pub loose: bool,
}

/// Pixels with their colors already multiplied by their opacity, as blue, green, red and opacity.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug)]
pub struct Painter {
    font: Font,
}

impl Default for Painter {
    fn default() -> Self {
        Painter { font: Font::plex() }
    }
}

struct Canvas {
    width: usize,
    height: usize,
    /// Red, green, blue and opacity, multiplied.
    pixels: Vec<[f32; 4]>,
}

/// Something in the pill, from right to left in Arabic, and the other way round in English.
enum Part {
    Gap(f32),
    Icon,
    Rule,
    Text(Line, Color),
}

impl Painter {
    pub fn paint(&self, face: &Face, scale: f32) -> Picture {
        let parts = self.parts(face, scale);
        let inner: f32 = parts.iter().map(|p| p.width(scale)).sum();
        let width = (inner + 2.0 * AROUND * scale).ceil();
        let height = ((HEIGHT + 2.0 * AROUND) * scale).round();
        let mut canvas = Canvas {
            width: width as usize,
            height: height as usize,
            pixels: vec![[0.0; 4]; width as usize * height as usize],
        };
        canvas.pill(face, scale);

        let middle = height / 2.0;
        let arabic = language::current() == Language::Arabic;
        let mut next = if arabic {
            width - AROUND * scale
        } else {
            AROUND * scale
        };
        for part in &parts {
            let wide = part.width(scale);
            let x = if arabic { next - wide } else { next };
            next = if arabic { x } else { next + wide };
            match part {
                Part::Gap(_) => {}
                Part::Icon => {
                    let size = (ICON * scale).round();
                    let (tone, hollow) = (face.glance.tone, face.simulated);
                    let icon = icon::draw(tone, hollow, size as u32);
                    canvas.stamp(
                        &icon,
                        size as usize,
                        x.round(),
                        (middle - size / 2.0).round(),
                    );
                }
                Part::Rule => {
                    let half = (HEIGHT * 0.24 * scale).round();
                    canvas.rule(x.round(), middle - half, middle + half, scale);
                }
                Part::Text(line, color) => {
                    // Half the height of a digit below the middle.
                    let baseline = (middle + 0.35 * PING * scale).round();
                    let size = (canvas.width, canvas.height);
                    self.font.cover(line, (x, baseline), size, |i, covered| {
                        // Light letters on a dark ground look thinner than they are.
                        canvas.blend(i, *color, covered.powf(0.86));
                    });
                }
            }
        }
        canvas.finish()
    }

    fn parts(&self, face: &Face, scale: f32) -> Vec<Part> {
        let text =
            |text: &str, size: f32, color| Part::Text(self.font.line(text, size * scale), color);
        let glance = &face.glance;
        let mut parts = vec![Part::Gap(PADDING - 2.0), Part::Icon];
        if let Some(ping) = &glance.ping {
            // The unit stands to the right of the number in both languages.
            let mut time = [
                text("ms", UNIT, MUTED),
                Part::Gap(3.0),
                text(ping, PING, TEXT),
            ];
            if language::current() == Language::English {
                time.reverse();
            }
            parts.push(Part::Gap(NEAR));
            parts.extend(time);
        }
        let mut words = Vec::new();
        if face.loose {
            words.push(text(
                tr!("اسحبني إلى المكان المناسب", "Drag me where you want me"),
                WORDS,
                TEXT,
            ));
        } else {
            words.extend(glance.place.as_ref().map(|p| text(p, WORDS, TEXT)));
            words.extend(glance.damage.as_ref().map(|d| text(d, WORDS, MUTED)));
        }
        if face.simulated {
            words.push(text(tr!("محاكاة", "simulation"), UNIT, MUTED));
        }
        for (i, word) in words.into_iter().enumerate() {
            parts.extend(match i {
                0 if glance.ping.is_some() => {
                    vec![Part::Gap(APART), Part::Rule, Part::Gap(APART)]
                }
                0 => vec![Part::Gap(NEAR)],
                _ => vec![Part::Gap(NEAR + 1.0)],
            });
            parts.push(word);
        }
        parts.push(Part::Gap(PADDING));
        parts
    }
}

impl Part {
    fn width(&self, scale: f32) -> f32 {
        match self {
            Part::Gap(width) => width * scale,
            Part::Icon => (ICON * scale).round(),
            Part::Rule => scale.round().max(1.0),
            Part::Text(line, _) => line.width,
        }
    }
}

impl Canvas {
    fn blend(&mut self, i: usize, color: Color, opacity: f32) {
        let pixel = &mut self.pixels[i];
        for (below, part) in pixel
            .iter_mut()
            .zip(color.map(f32::from).into_iter().chain([255.0]))
        {
            *below = *below * (1.0 - opacity) + part * opacity;
        }
    }

    /// The ground that everything lies on, with an edge that says how things are.
    fn pill(&mut self, face: &Face, scale: f32) {
        let tone = face.glance.tone;
        let quiet = matches!(tone, Tone::Good | Tone::Waiting) && !face.loose;
        let opacity = if quiet { 0.72 } else { 0.9 };
        let (edge, edge_opacity) = match tone {
            _ if face.loose => (TEXT, 0.9),
            Tone::Bad => (BAD, 0.95),
            Tone::Doubt => (DOUBT, 0.8),
            _ => (EDGE, 0.55),
        };
        let thick = (if quiet { 1.0 } else { 1.5 } * scale).max(1.0);
        let around = AROUND * scale;
        let half = (
            self.width as f32 / 2.0 - around,
            self.height as f32 / 2.0 - around,
        );
        for i in 0..self.pixels.len() {
            let x = (i % self.width) as f32 + 0.5 - self.width as f32 / 2.0;
            let y = (i / self.width) as f32 + 0.5 - self.height as f32 / 2.0;
            // The distance from the edge of a pill, less than nothing inside.
            let distance = |y: f32| {
                let beyond = (x.abs() - (half.0 - half.1)).max(0.0);
                beyond.hypot(y) - half.1
            };
            let shadow = (1.0 - distance(y - scale).max(0.0) / around).clamp(0.0, 1.0);
            self.blend(i, [0, 0, 0], 0.32 * shadow * shadow);
            let inside = (0.5 - distance(y)).clamp(0.0, 1.0);
            self.blend(i, GROUND, opacity * inside);
            let deep = (0.5 - (distance(y) + thick)).clamp(0.0, 1.0);
            let dashed = face.loose && (x / (5.0 * scale)).rem_euclid(2.0) >= 1.2;
            if !dashed {
                self.blend(i, edge, edge_opacity * (inside - deep));
            }
        }
    }

    fn rule(&mut self, x: f32, top: f32, bottom: f32, scale: f32) {
        let width = scale.round().max(1.0) as usize;
        for y in top as usize..bottom as usize {
            for x in x as usize..x as usize + width {
                self.blend(y * self.width + x, EDGE, 0.8);
            }
        }
    }

    /// Lays a square picture with plain colors on top.
    fn stamp(&mut self, picture: &[u8], size: usize, x: f32, y: f32) {
        for (i, pixel) in picture.chunks(4).enumerate() {
            let at = (y as usize + i / size) * self.width + x as usize + i % size;
            let color = [pixel[0], pixel[1], pixel[2]];
            self.blend(at, color, f32::from(pixel[3]) / 255.0);
        }
    }

    fn finish(self) -> Picture {
        let bytes = |[red, green, blue, opacity]: [f32; 4]| {
            [blue, green, red, opacity].map(|part| part.round().clamp(0.0, 255.0) as u8)
        };
        Picture {
            width: self.width as u32,
            height: self.height as u32,
            pixels: self.pixels.into_iter().flat_map(bytes).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(tone: Tone, ping: Option<&str>, place: Option<&str>, damage: Option<&str>) -> Face {
        Face {
            glance: Glance {
                tone,
                ping: ping.map(str::to_owned),
                place: place.map(str::to_owned),
                damage: damage.map(str::to_owned),
            },
            simulated: false,
            loose: false,
        }
    }

    fn all() -> Vec<Face> {
        let added = "\u{2066}+85 ms\u{2069}";
        let share = "ضياع \u{2066}12%\u{2069}";
        vec![
            face(Tone::Good, Some("43"), None, None),
            face(Tone::Good, Some("104"), None, None),
            face(Tone::Bad, None, Some("الكبل"), Some("مقطوع منذ 14 ث")),
            face(Tone::Bad, Some("128"), Some("المزوّد"), Some(added)),
            face(Tone::Bad, Some("44"), Some("الخادم"), Some(share)),
            face(
                Tone::Bad,
                Some("190"),
                Some("تنزيل على جهازك"),
                Some("steam.exe"),
            ),
            face(
                Tone::Doubt,
                Some("51"),
                Some("ربما المزوّد"),
                Some("ضياع \u{2066}5.2%\u{2069}"),
            ),
            face(
                Tone::Doubt,
                Some("47"),
                Some("جهازك"),
                Some("المعالج \u{2066}98%\u{2069}"),
            ),
            face(Tone::Good, Some("43"), Some("سُجّلت اللحظة"), None),
            face(Tone::Good, Some("43"), Some("الأرجح: المزوّد"), None),
            face(Tone::Waiting, None, Some("نقيس الآن"), None),
            Face {
                simulated: true,
                ..face(Tone::Bad, Some("44"), Some("الكبل"), Some("يتقطع"))
            },
            Face {
                loose: true,
                ..face(Tone::Good, Some("43"), None, None)
            },
        ]
    }

    #[test]
    fn everything_fits_at_every_scale() {
        let painter = Painter::default();
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            for face in all() {
                let picture = painter.paint(&face, scale);
                let (width, height) = (picture.width as usize, picture.height as usize);
                assert_eq!(picture.pixels.len(), width * height * 4);
                assert_eq!(height, (39.0 * scale).round() as usize);
                assert!(width as f32 <= 340.0 * scale, "{face:?} {width}");
                for pixel in picture.pixels.chunks(4) {
                    let opacity = pixel[3];
                    assert!(pixel.iter().all(|part| *part <= opacity), "{pixel:?}");
                }
            }
        }
    }

    #[test]
    fn it_is_small_while_all_is_well() {
        let picture = Painter::default().paint(&all()[0], 1.0);
        assert!(picture.width < 90, "{}", picture.width);
    }

    #[test]
    fn a_new_number_does_not_change_its_size() {
        let painter = Painter::default();
        let width = |ping| {
            let face = face(Tone::Good, Some(ping), None, None);
            painter.paint(&face, 1.0).width
        };
        assert_eq!(width("41"), width("88"));
    }

    /// Writes the pictures for looking at them: `PICTURES=folder cargo test -p lagsight-overlay`.
    #[test]
    fn they_can_be_looked_at() {
        let Some(folder) = std::env::var_os("PICTURES") else {
            return;
        };
        let painter = Painter::default();
        for scale in [1.0, 1.5, 2.0] {
            for (i, face) in all().iter().enumerate() {
                let picture = painter.paint(face, scale);
                let name = format!("{scale}-{i:02}-{}x{}.bgra", picture.width, picture.height);
                let path = std::path::Path::new(&folder).join(name);
                std::fs::write(path, picture.pixels).unwrap();
            }
        }
    }
}
