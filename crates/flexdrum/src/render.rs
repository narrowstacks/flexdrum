//! Turning documents into pixels on screen, off the UI thread.

use std::sync::Arc;

use flexdrum_imaging::develop;
use flexdrum_imaging::image::Image;
use flexdrum_imaging::repair::{Mask, state};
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

/// Counts of the rendered (display-encoded) image, in [`BINS`] bins: one channel for a gray
/// image (whose three channels are equal), R, G and B otherwise.
#[derive(Clone, Debug)]
pub struct Histogram {
    pub channels: Vec<[u32; BINS]>,
    pub gray: bool,
}

pub const BINS: usize = 128;

impl Histogram {
    pub fn of(img: &Image, gray: bool) -> Histogram {
        let n = if gray { 1 } else { 3 };
        let mut channels = vec![[0u32; BINS]; n];
        for px in img.data.chunks_exact(3) {
            for (c, bins) in channels.iter_mut().enumerate() {
                bins[(usize::from(px[c].min(16383)) * BINS) >> 14] += 1;
            }
        }
        Histogram { channels, gray }
    }

    /// Share of pixels at the very ends, per channel: (shadows, highlights).
    pub fn clipped(&self) -> (Vec<f32>, Vec<f32>) {
        self.channels
            .iter()
            .map(|c| {
                let total = c.iter().sum::<u32>().max(1) as f32;
                (c[0] as f32 / total, c[BINS - 1] as f32 / total)
            })
            .unzip()
    }
}

/// A rendered working copy: the picture, its histogram, and its clipping overlays, and the dust
/// mask overlay when the setting removes dust.
pub struct Rendered {
    pub image: Arc<RenderImage>,
    pub histogram: Arc<Histogram>,
    pub clipping: Clipping,
    pub dust: Option<DustOverlay>,
}

/// What the dust repair marked, drawn as FlexColor's `ShowDamage` did: dust green, scratches
/// yellow, transparent elsewhere. Marks are grown by a pixel so single-pixel specks show.
#[derive(Clone)]
pub struct DustOverlay {
    pub image: Arc<RenderImage>,
    /// Pixels the repair marked (before the growing).
    pub marked: usize,
}

const GREEN: [u8; 4] = [0x20, 0xff, 0x20, 0xff]; // BGRA
const YELLOW: [u8; 4] = [0x00, 0xe6, 0xff, 0xff];

pub fn dust_overlay(m: &Mask) -> DustOverlay {
    let (w, h) = (m.width, m.height);
    let mut buf = image::RgbaImage::new(w as u32, h as u32);
    {
        let raw: &mut [u8] = &mut buf;
        for y in 0..h {
            for x in 0..w {
                let mut color = None;
                for yy in y.saturating_sub(1)..(y + 2).min(h) {
                    for xx in x.saturating_sub(1)..(x + 2).min(w) {
                        match m.get(xx, yy) {
                            state::CLEAN => {}
                            state::DUST | state::GROWN => color = Some(GREEN),
                            _ => color = color.or(Some(YELLOW)),
                        }
                    }
                }
                if let Some(c) = color {
                    let i = (y * w + x) * 4;
                    raw[i..i + 4].copy_from_slice(&c);
                }
            }
        }
    }
    DustOverlay {
        image: Arc::new(RenderImage::new(vec![image::Frame::new(buf)])),
        marked: m.marked(),
    }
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

/// Develops the working copy with a setting, oriented as the setting asks. `dark_std_dev` is the
/// document's (`ScanDocument::dark_std_dev`), so the screen matches the export. `scale` is the
/// working copy's size over the full scan; it scales the sharpening radius as FlexColor's
/// on-screen preview does, and with the scan's `dpi` sizes the dust repair.
pub fn render_view(
    view: &Image,
    setting: &ImageSetting,
    dark_std_dev: f32,
    dpi: f64,
    scale: f32,
) -> Rendered {
    let d = develop::develop_scaled(view, setting, dark_std_dev, dpi, true, scale);
    let out = d.image;
    Rendered {
        image: to_render_image(&out),
        histogram: Arc::new(Histogram::of(&out, d.gray)),
        clipping: clipping_masks(&out),
        dust: d.dust.as_ref().map(dust_overlay),
    }
}

/// A small picture of part of a rendered image: `rect` (x, y, w, h in 0..1 of `src`) turned by
/// `o` (as a crop's scan comes out against the screen), at most `max_side` pixels on the long
/// side. Nearest-neighbor sampling: it is a thumbnail.
pub fn crop_thumbnail(
    src: &RenderImage,
    rect: (f32, f32, f32, f32),
    skew: f32,
    o: crate::batch::Orient,
    max_side: u32,
) -> Option<Arc<RenderImage>> {
    let bytes = src.as_bytes(0)?;
    let size = src.size(0);
    let (sw, sh) = (i32::from(size.width) as f32, i32::from(size.height) as f32);
    let (x, y, w, h) = rect;
    if sw < 1.0 || sh < 1.0 || w <= 0.0 || h <= 0.0 {
        return None;
    }
    // The picture: the whole box, or the straightened picture inside a skewed one.
    let (iw, ih) = if skew == 0.0 {
        (w * sw, h * sh)
    } else {
        flexdrum_imaging::straighten::inner_size(w * sw, h * sh, skew)
    };
    let (s, c) = skew.to_radians().sin_cos();
    let (cx0, cy0) = ((x + w / 2.0) * sw, (y + h / 2.0) * sh);
    // Output size: the picture's pixel size, turned, scaled to fit.
    let (cw, ch) = o.size((iw, ih));
    let k = (max_side as f32 / cw.max(ch)).min(1.0);
    let (ow, oh) = (
        ((cw * k).round() as u32).max(1),
        ((ch * k).round() as u32).max(1),
    );
    let back = o.inverse();
    let stride = sw as usize * 4;
    let mut buf = image::RgbaImage::new(ow, oh);
    for (ox, oy, px) in buf.enumerate_pixels_mut() {
        let (u, v) = back.point(((ox as f32 + 0.5) / ow as f32, (oy as f32 + 0.5) / oh as f32));
        let (du, dv) = ((u - 0.5) * iw, (v - 0.5) * ih);
        let sx = (cx0 + du * c - dv * s).clamp(0.0, sw - 1.0) as usize;
        let sy = (cy0 + du * s + dv * c).clamp(0.0, sh - 1.0) as usize;
        let at = sy * stride + sx * 4;
        px.0.copy_from_slice(&bytes[at..at + 4]);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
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
    fn dust_overlay_grows_marks_and_colors_scratches() {
        let mut m = Mask::new(5, 5);
        m.data[12] = state::DUST;
        m.data[0] = state::SCRATCH;
        let o = dust_overlay(&m);
        assert_eq!(o.marked, 2);
        let px = o.image.as_bytes(0).unwrap();
        let at = |x: usize, y: usize| &px[(y * 5 + x) * 4..(y * 5 + x) * 4 + 4];
        assert_eq!(
            (at(2, 2), at(1, 1), at(3, 3)),
            (&GREEN[..], &GREEN[..], &GREEN[..])
        );
        assert_eq!(at(0, 0), &YELLOW[..]);
        assert_eq!(at(4, 0)[3], 0);
    }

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

    #[test]
    fn crop_thumbnails_take_the_crop_and_turn_it() {
        use crate::batch::Orient;
        // 4 x 2: the left half is pixel value 10, the right half 200 (in every byte).
        let mut buf = image::RgbaImage::new(4, 2);
        for (x, _, px) in buf.enumerate_pixels_mut() {
            px.0 = [if x < 2 { 10 } else { 200 }; 4];
        }
        let src = RenderImage::new(vec![image::Frame::new(buf)]);
        let right = crop_thumbnail(&src, (0.5, 0.0, 0.5, 1.0), 0.0, Orient::IDENTITY, 64).unwrap();
        assert_eq!(i32::from(right.size(0).width), 2);
        assert!(right.as_bytes(0).unwrap().iter().all(|&b| b == 200));
        // The whole image turned a quarter: 2 wide, 4 tall, the left half now on top.
        let o = Orient {
            turns: 1,
            mirror: false,
        };
        let t = crop_thumbnail(&src, (0.0, 0.0, 1.0, 1.0), 0.0, o, 64).unwrap();
        let s = t.size(0);
        assert_eq!((i32::from(s.width), i32::from(s.height)), (2, 4));
        let b = t.as_bytes(0).unwrap();
        assert_eq!((b[0], b[b.len() - 1]), (10, 200));
        // Scaled down to fit.
        let small = crop_thumbnail(&src, (0.0, 0.0, 1.0, 1.0), 0.0, Orient::IDENTITY, 2).unwrap();
        assert_eq!(i32::from(small.size(0).width), 2);
    }

    #[test]
    fn gray_renders_have_one_histogram_channel_and_clip_on_gray() {
        use flexdrum_imaging::develop::Film;
        use flexdrum_imaging::workflow::default_setting;
        let mut view = Image::new(64, 4);
        for (i, v) in view.data.iter_mut().enumerate() {
            *v = ((i / 3 % 64) * 260) as u16;
        }
        let gray = render_view(&view, &default_setting(Film::BwPositive), 2.0, 0.0, 1.0);
        assert!(gray.histogram.gray);
        assert_eq!(gray.histogram.channels.len(), 1);
        let (lo, hi) = gray.histogram.clipped();
        assert_eq!((lo.len(), hi.len()), (1, 1));
        assert!(lo[0] > 0.0 && hi[0] > 0.0, "the ramp clips at both ends");
        let masks = |c: &Clipping| {
            let n = |img: &RenderImage| {
                img.as_bytes(0)
                    .unwrap()
                    .chunks(4)
                    .filter(|p| p[3] != 0)
                    .count()
            };
            (n(&c.shadows), n(&c.highlights))
        };
        let (shadows, highlights) = masks(&gray.clipping);
        assert!(shadows > 0 && highlights > 0);
        let color = render_view(&view, &default_setting(Film::Positive), 2.0, 0.0, 1.0);
        assert!(!color.histogram.gray);
        assert_eq!(color.histogram.channels.len(), 3);
    }
}
