//! JPEG pages: the marks drawn at the sheet's ppi on white, text from the font's outlines.

use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use super::font::{self, Font};
use super::{Mark, SheetFrame, SheetOptions, SheetPlan, rgb8};
use crate::{Error, Result};

/// Builds a tiny-skia path from font outlines.
struct Outline(PathBuilder);

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn paint(gray: f32) -> Paint<'static> {
    let v = (gray.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut p = Paint::default();
    p.set_color_rgba8(v, v, v, 255);
    p.anti_alias = true;
    p
}

fn draw_text(pm: &mut Pixmap, f: &Font, k: f32, (x, y): (f32, f32), size: f32, gray: f32, s: &str) {
    let mut b = Outline(PathBuilder::new());
    f.outline(s, &mut b);
    let Some(path) = b.0.finish() else { return };
    let scale = size * k / f.upem;
    let t = Transform::from_row(scale, 0.0, 0.0, -scale, x * k, y * k);
    pm.fill_path(&path, &paint(gray), FillRule::Winding, t, None);
}

/// Copies an 8-bit RGB image into the opaque page at `(x, y)` pixels, clipped to the page.
fn blit(pm: &mut Pixmap, rgb: &[u8], (w, h): (usize, usize), (x, y): (i64, i64)) {
    let (pw, ph) = (pm.width() as i64, pm.height() as i64);
    let data = pm.data_mut();
    for row in 0..h as i64 {
        let py = y + row;
        if !(0..ph).contains(&py) {
            continue;
        }
        for col in 0..w as i64 {
            let px = x + col;
            if !(0..pw).contains(&px) {
                continue;
            }
            let s = ((row * w as i64 + col) * 3) as usize;
            let d = ((py * pw + px) * 4) as usize;
            data[d..d + 3].copy_from_slice(&rgb[s..s + 3]);
            data[d + 3] = 255;
        }
    }
}

/// One page drawn as 8-bit RGB: (width, height, pixels).
pub(super) fn page_rgb(
    plan: &SheetPlan,
    marks: &[Mark],
    frames: &[SheetFrame],
    opts: &SheetOptions,
) -> Result<(usize, usize, Vec<u8>)> {
    let k = opts.ppi / 72.0;
    let (w, h) = (
        (plan.page.0 * k).round() as u32,
        (plan.page.1 * k).round() as u32,
    );
    let mut pm = Pixmap::new(w, h)
        .ok_or_else(|| Error::Format(format!("contact sheet: a {w} x {h} page is too large")))?;
    pm.fill(tiny_skia::Color::WHITE);
    let f = font::font();
    for m in marks {
        match m {
            Mark::Image { frame, rect } => {
                let img = &frames[*frame].image;
                let at = ((rect.x * k).round() as i64, (rect.y * k).round() as i64);
                blit(&mut pm, &rgb8(img), (img.width, img.height), at);
            }
            Mark::Text {
                x,
                y,
                size,
                gray,
                text,
            } => draw_text(&mut pm, f, k, (*x, *y), *size, *gray, text),
            Mark::Rule { rect, gray } => {
                // At least one pixel high, so a hairline shows at any ppi.
                let r = tiny_skia::Rect::from_xywh(
                    rect.x * k,
                    rect.y * k,
                    rect.w * k,
                    (rect.h * k).max(1.0),
                );
                if let Some(r) = r {
                    pm.fill_rect(r, &paint(*gray), Transform::identity(), None);
                }
            }
        }
    }
    let rgb = pm
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    Ok((w as usize, h as usize, rgb))
}

/// One page as a JPEG with the sheet's profile and ppi.
pub(super) fn jpeg(
    plan: &SheetPlan,
    marks: &[Mark],
    frames: &[SheetFrame],
    opts: &SheetOptions,
    icc: &[u8],
) -> Result<Vec<u8>> {
    use jpeg_encoder::{ColorType, Encoder, PixelDensity, SamplingFactor};
    let (w, h, rgb) = page_rgb(plan, marks, frames, opts)?;
    if w > 65535 || h > 65535 {
        return Err(Error::Format(format!(
            "contact sheet: a {w} x {h} page is too large for JPEG; lower the ppi"
        )));
    }
    let err = |e: jpeg_encoder::EncodingError| Error::Format(format!("contact sheet JPEG: {e}"));
    let mut out = Vec::new();
    let mut enc = Encoder::new(&mut out, opts.quality.clamp(1, 100));
    // Small text stays sharp with full color resolution.
    enc.set_sampling_factor(SamplingFactor::R_4_4_4);
    enc.set_optimized_huffman_tables(true);
    enc.set_density(PixelDensity::dpi(opts.ppi.round() as u16));
    enc.add_icc_profile(icc).map_err(err)?;
    enc.encode(&rgb, w as u16, h as u16, ColorType::Rgb)
        .map_err(err)?;
    Ok(out)
}
