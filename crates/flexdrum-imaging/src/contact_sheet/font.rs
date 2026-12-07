//! The sheet's one font: Inter Regular (SIL Open Font License 1.1, `data/fonts/Inter-OFL.txt`),
//! cut down to the Windows-1252 (WinAnsi) characters. The PDF embeds it as a TrueType font with
//! WinAnsiEncoding; JPEG pages draw its outlines. Text is first reduced to what both can print.

use std::sync::OnceLock;

use ttf_parser::{Face, GlyphId, OutlineBuilder};

pub(super) static DATA: &[u8] = include_bytes!("../../data/fonts/Inter-Regular-WinAnsi.ttf");

/// The PDF name of the embedded subset (a tag, `+`, then the PostScript name).
pub(super) const PDF_NAME: &str = "FDRMSH+Inter-Regular";

pub(super) struct Font {
    face: Face<'static>,
    pub upem: f32,
}

pub(super) fn font() -> &'static Font {
    static FONT: OnceLock<Font> = OnceLock::new();
    FONT.get_or_init(|| {
        let face = Face::parse(DATA, 0).expect("the built-in font parses");
        let upem = f32::from(face.units_per_em());
        Font { face, upem }
    })
}

/// Windows-1252 codes 0x80 to 0x9F (0 where the code is unused).
const WIN_ANSI_80: [u16; 32] = [
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC,
    0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
];

/// The WinAnsi byte of a character, if it has one.
pub(super) fn win_ansi(c: char) -> Option<u8> {
    let u = c as u32;
    match u {
        0x20..=0x7E | 0xA0..=0xFF => Some(u as u8),
        _ => WIN_ANSI_80
            .iter()
            .position(|&v| v != 0 && u32::from(v) == u)
            .map(|i| 0x80 + i as u8),
    }
}

/// The character of a WinAnsi byte (32 to 255).
pub(super) fn from_win_ansi(b: u8) -> Option<char> {
    match b {
        0x20..=0x7E | 0xA0..=0xFF => Some(char::from(b)),
        0x80..=0x9F => char::from_u32(u32::from(WIN_ANSI_80[usize::from(b - 0x80)]))
            .filter(|_| WIN_ANSI_80[usize::from(b - 0x80)] != 0),
        _ => None,
    }
}

impl Font {
    fn glyph(&self, c: char) -> Option<GlyphId> {
        self.face.glyph_index(c)
    }

    /// Advance of a character in font units.
    pub fn advance(&self, c: char) -> f32 {
        let g = self.glyph(c).unwrap_or(GlyphId(0));
        f32::from(self.face.glyph_hor_advance(g).unwrap_or(0))
    }

    /// Width of `s` at `size` points.
    pub fn width(&self, s: &str, size: f32) -> f32 {
        s.chars().map(|c| self.advance(c)).sum::<f32>() * size / self.upem
    }

    /// Ascent, descent (negative) and cap height in font units, and the bounding box.
    pub fn metrics(&self) -> (i16, i16, i16, [i16; 4]) {
        let f = &self.face;
        let b = f.global_bounding_box();
        (
            f.ascender(),
            f.descender(),
            f.capital_height().unwrap_or(f.ascender()),
            [b.x_min, b.y_min, b.x_max, b.y_max],
        )
    }

    /// Adds the outlines of `s` to `b`, in font units with y up, from the origin.
    pub fn outline(&self, s: &str, b: &mut dyn OutlineBuilder) {
        let mut pen = 0.0;
        for c in s.chars() {
            if let Some(g) = self.glyph(c) {
                let mut shifted = Shifted { inner: b, dx: pen };
                self.face.outline_glyph(g, &mut shifted);
            }
            pen += self.advance(c);
        }
    }
}

struct Shifted<'a> {
    inner: &'a mut dyn OutlineBuilder,
    dx: f32,
}

impl OutlineBuilder for Shifted<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.inner.move_to(x + self.dx, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.inner.line_to(x + self.dx, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.inner.quad_to(x1 + self.dx, y1, x + self.dx, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.inner
            .curve_to(x1 + self.dx, y1, x2 + self.dx, y2, x + self.dx, y);
    }
    fn close(&mut self) {
        self.inner.close();
    }
}

/// `s` with what the sheet cannot print replaced: line breaks and tabs become spaces, other
/// characters without a WinAnsi code or a glyph become `?`.
pub(super) fn printable(s: &str) -> String {
    let f = font();
    s.chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            c if win_ansi(c).is_some() && f.glyph(c).is_some() => c,
            _ => '?',
        })
        .collect()
}

/// `s` (already printable) cut to fit `max` points at `size`, ending in an ellipsis when cut.
pub(super) fn fit(s: &str, size: f32, max: f32) -> String {
    let f = font();
    if f.width(s, size) <= max {
        return s.to_string();
    }
    let ell = '\u{2026}';
    let room = max - f.width(&ell.to_string(), size);
    let mut out = String::new();
    let mut w = 0.0;
    for c in s.chars() {
        let cw = f.advance(c) * size / f.upem;
        if w + cw > room {
            break;
        }
        w += cw;
        out.push(c);
    }
    let trimmed = out.trim_end().to_string();
    if trimmed.is_empty() {
        String::new()
    } else {
        trimmed + &ell.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win_ansi_round_trips_and_the_font_covers_it() {
        let f = font();
        for b in 0x20u8..=0xFF {
            if let Some(c) = from_win_ansi(b) {
                assert_eq!(win_ansi(c), Some(b), "{c:?}");
                // Every WinAnsi character but the soft hyphen has a glyph.
                if c != '\u{ad}' {
                    assert!(f.glyph(c).is_some(), "no glyph for {c:?} (0x{b:02X})");
                }
            }
        }
        assert_eq!(win_ansi('\u{2013}'), Some(0x96));
        assert_eq!(win_ansi('\u{4E00}'), None);
    }

    #[test]
    fn text_is_made_printable_and_cut_to_fit() {
        assert_eq!(printable("Portra\t400\u{4E00}"), "Portra 400?");
        let f = font();
        let long = "A very long caption that will not fit in a small cell";
        let cut = fit(long, 7.0, 60.0);
        assert!(cut.ends_with('\u{2026}'), "{cut}");
        assert!(f.width(&cut, 7.0) <= 60.0);
        assert_eq!(fit("12", 7.0, 60.0), "12");
        assert!(f.width("WWW", 10.0) > f.width("iii", 10.0));
    }
}
