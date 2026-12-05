//! Turning documents into pixels on screen, off the UI thread.

use std::sync::Arc;

use flexdrum_imaging::document::ScanDocument;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::pipeline;
use flexdrum_imaging::settings::{ImageSetting, ToPlist};
use gpui_kit::RenderImage;

/// Long side of the on-screen working copy. Big enough for a 5K display, small enough to render
/// every slider move.
pub const VIEW_SIDE: usize = 2400;

/// 14-bit RGB (gamma-encoded) to a GPUI BGRA image.
pub fn to_render_image(img: &Image) -> Arc<RenderImage> {
    let mut buf = image::RgbaImage::new(img.width as u32, img.height as u32);
    let raw: &mut [u8] = &mut buf;
    for (dst, src) in raw.chunks_exact_mut(4).zip(img.data.chunks_exact(3)) {
        dst[0] = (src[2].min(16383) >> 6) as u8;
        dst[1] = (src[1].min(16383) >> 6) as u8;
        dst[2] = (src[0].min(16383) >> 6) as u8;
        dst[3] = 255;
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
}

/// Per-channel counts of the rendered (display-encoded) image, in [`BINS`] bins.
#[derive(Clone, Debug)]
pub struct Histogram {
    pub rgb: [[u32; BINS]; 3],
}

pub const BINS: usize = 128;

impl Histogram {
    pub fn of(img: &Image) -> Histogram {
        let mut rgb = [[0u32; BINS]; 3];
        for px in img.data.chunks_exact(3) {
            for c in 0..3 {
                rgb[c][(usize::from(px[c].min(16383)) * BINS) >> 14] += 1;
            }
        }
        Histogram { rgb }
    }

    /// Share of pixels at the very ends, per channel: (shadows, highlights).
    pub fn clipped(&self) -> ([f32; 3], [f32; 3]) {
        let mut lo = [0.0; 3];
        let mut hi = [0.0; 3];
        for c in 0..3 {
            let total = self.rgb[c].iter().sum::<u32>().max(1) as f32;
            lo[c] = self.rgb[c][0] as f32 / total;
            hi[c] = self.rgb[c][BINS - 1] as f32 / total;
        }
        (lo, hi)
    }
}

/// A rendered working copy: the picture, its histogram, and its clipping overlays.
pub struct Rendered {
    pub image: Arc<RenderImage>,
    pub histogram: Arc<Histogram>,
    pub clipping: Clipping,
}

/// Lightroom-style clipping overlays, drawn independently: blue where every channel is at
/// black, red where any channel is blown, transparent elsewhere.
#[derive(Clone)]
pub struct Clipping {
    pub shadows: Arc<RenderImage>,
    pub highlights: Arc<RenderImage>,
}

/// Levels (of 16383) at or beyond which a channel counts as clipped.
const CLIP_LO: u16 = 48;
const CLIP_HI: u16 = 16383 - 48;

const RED: [u8; 4] = [0x30, 0x30, 0xff, 0xff]; // BGRA
const BLUE: [u8; 4] = [0xff, 0x70, 0x20, 0xff];

/// The clipping overlays of a rendered image.
pub fn clipping_masks(img: &Image) -> Clipping {
    let (w, h) = (img.width as u32, img.height as u32);
    let mut lo = image::RgbaImage::new(w, h);
    let mut hi = image::RgbaImage::new(w, h);
    {
        let (lo_raw, hi_raw): (&mut [u8], &mut [u8]) = (&mut lo, &mut hi);
        for ((l, hpx), src) in lo_raw
            .chunks_exact_mut(4)
            .zip(hi_raw.chunks_exact_mut(4))
            .zip(img.data.chunks_exact(3))
        {
            if src.iter().any(|&v| v >= CLIP_HI) {
                hpx.copy_from_slice(&RED);
            } else if src.iter().all(|&v| v <= CLIP_LO) {
                l.copy_from_slice(&BLUE);
            }
        }
    }
    let wrap = |b: image::RgbaImage| Arc::new(RenderImage::new(vec![image::Frame::new(b)]));
    Clipping {
        shadows: wrap(lo),
        highlights: wrap(hi),
    }
}

/// Renders the working copy with a setting, oriented as the setting asks.
pub fn render_view(view: &Image, setting: &ImageSetting, dark_std_dev: f32) -> Rendered {
    let choice = ScanDocument::engine_choice(setting);
    let engine = pipeline::engine(&choice, &setting.correction, dark_std_dev);
    let mut out = engine.render(view);
    let d = setting.description.clone().unwrap_or_default();
    if d.mirror.unwrap_or(false) {
        out = out.mirror();
    }
    out = out.rotate(d.rotation.unwrap_or(0).clamp(0, 3) as u32);
    Rendered {
        image: to_render_image(&out),
        histogram: Arc::new(Histogram::of(&out)),
        clipping: clipping_masks(&out),
    }
}

/// Cache key for a rendered setting: the setting's serialized form.
pub fn setting_key(setting: &ImageSetting) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut xml = Vec::new();
    let _ = setting.to_plist().to_writer_xml(&mut xml);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    xml.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipping_marks_blown_and_blocked_pixels() {
        let img = Image {
            width: 3,
            height: 1,
            data: vec![16383, 9000, 9000, 0, 10, 20, 8000, 8000, 8000],
        };
        let m = clipping_masks(&img);
        let (lo, hi) = (
            m.shadows.as_bytes(0).unwrap(),
            m.highlights.as_bytes(0).unwrap(),
        );
        assert_eq!(&hi[0..4], &RED);
        assert_eq!(&lo[4..8], &BLUE);
        assert_eq!((lo[3], hi[7], lo[11], hi[11]), (0, 0, 0, 0));
    }
}
