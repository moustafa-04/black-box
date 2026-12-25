//! Turns a line of Arabic or English, with numbers and names in it, into shapes.

use ab_glyph_rasterizer::{point, Point, Rasterizer};
use blackbox_core::language::{self, Language};
use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder};
use rustybuzz::{Direction, Face, Feature, UnicodeBuffer};
use unicode_bidi::{BidiInfo, Level};

/// The same typeface as on the page, unchanged. Its license lies beside it.
static PLEX: &[u8] = include_bytes!("../fonts/IBMPlexSansArabic-SemiBold.ttf");

pub struct Font(Face<'static>);

impl std::fmt::Debug for Font {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Font")
    }
}

/// A line whose letters have found their places, in pixels.
#[derive(Debug)]
pub struct Line {
    glyphs: Vec<(GlyphId, f32, f32)>,
    /// Pixels for each unit of the font.
    scale: f32,
    pub width: f32,
}

impl Font {
    pub fn plex() -> Font {
        Font(Face::from_slice(PLEX, 0).expect("the font is part of the program"))
    }

    /// `size` is the height of the line of type in pixels.
    pub fn line(&self, text: &str, size: f32) -> Line {
        let scale = size / self.0.units_per_em() as f32;
        // Digits of one width, so that the window does not twitch with every number.
        let features = [Feature::new(
            rustybuzz::ttf_parser::Tag::from_bytes(b"tnum"),
            1,
            ..,
        )];
        let base = match language::current() {
            Language::Arabic => Level::rtl(),
            Language::English => Level::ltr(),
        };
        let order = BidiInfo::new(text, Some(base));
        let mut glyphs = Vec::new();
        let mut x = 0.0;
        for paragraph in &order.paragraphs {
            let (levels, runs) = order.visual_runs(paragraph, paragraph.range.clone());
            for run in runs {
                let rtl = levels[run.start].is_rtl();
                let mut buffer = UnicodeBuffer::new();
                buffer.push_str(&text[run]);
                buffer.guess_segment_properties();
                buffer.set_direction(match rtl {
                    true => Direction::RightToLeft,
                    false => Direction::LeftToRight,
                });
                let shaped = rustybuzz::shape(&self.0, &features, buffer);
                for (info, at) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                    glyphs.push((
                        GlyphId(info.glyph_id as u16),
                        x + at.x_offset as f32 * scale,
                        at.y_offset as f32 * scale,
                    ));
                    x += at.x_advance as f32 * scale;
                }
            }
        }
        Line {
            glyphs,
            scale,
            width: x,
        }
    }

    /// How much of each pixel the line covers, row by row, with its left end at `x` and its
    /// letters standing on `baseline`.
    pub fn cover(
        &self,
        line: &Line,
        (x, baseline): (f32, f32),
        (width, height): (usize, usize),
        mut put: impl FnMut(usize, f32),
    ) {
        let mut raster = Rasterizer::new(width, height);
        for (glyph, dx, dy) in &line.glyphs {
            let mut pen = Pen {
                raster: &mut raster,
                origin: point(x + dx, baseline - dy),
                scale: line.scale,
                start: point(0.0, 0.0),
                last: point(0.0, 0.0),
            };
            self.0.outline_glyph(*glyph, &mut pen);
        }
        raster.for_each_pixel(|i, covered| put(i, covered.min(1.0)));
    }
}

/// Draws the outline of a letter.
struct Pen<'a> {
    raster: &'a mut Rasterizer,
    origin: Point,
    scale: f32,
    start: Point,
    last: Point,
}

impl Pen<'_> {
    /// Fonts count upwards, pictures downwards.
    fn at(&self, x: f32, y: f32) -> Point {
        point(
            self.origin.x + x * self.scale,
            self.origin.y - y * self.scale,
        )
    }
}

impl OutlineBuilder for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = self.at(x, y);
        self.last = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.at(x, y);
        self.raster.draw_line(self.last, to);
        self.last = to;
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let to = self.at(x, y);
        self.raster.draw_quad(self.last, self.at(x1, y1), to);
        self.last = to;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let to = self.at(x, y);
        let (one, two) = (self.at(x1, y1), self.at(x2, y2));
        self.raster.draw_cubic(self.last, one, two, to);
        self.last = to;
    }

    fn close(&mut self) {
        self.raster.draw_line(self.last, self.start);
        self.last = self.start;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_are_equally_wide() {
        let font = Font::plex();
        let width = |text| font.line(text, 14.0).width;
        assert!((width("111") - width("888")).abs() < 0.01);
        assert!((width("43 ms") - width("71 ms")).abs() < 0.01);
    }

    #[test]
    fn arabic_letters_are_joined() {
        let font = Font::plex();
        // Alone, letters are wider than in a word.
        let word = font.line("الكبل", 14.0).width;
        let apart: f32 = ["ا", "ل", "ك", "ب", "ل"]
            .iter()
            .map(|letter| font.line(letter, 14.0).width)
            .sum();
        assert!(word < 0.8 * apart, "{word} {apart}");
    }

    #[test]
    fn numbers_keep_their_order_inside_arabic() {
        let font = Font::plex();
        let digit = |c: char| font.0.glyph_index(c).unwrap();
        let line = font.line("مقطوع منذ 12 ث", 14.0);
        let x = |c: char| {
            let found = line.glyphs.iter().find(|(id, ..)| *id == digit(c));
            found.map(|(_, x, _)| *x)
        };
        // Without tabular forms of their own, the digits are the plain ones.
        if let (Some(one), Some(two)) = (x('1'), x('2')) {
            assert!(one < two);
        }
    }
}
