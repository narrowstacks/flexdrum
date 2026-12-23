//! The crop inside a stored scan: `CropLeft`, `CropTop`, `CropRight` and `CropBottom` of a
//! setting's image description, in centimeters from the top-left corner of the stored image
//! (docs/re/3f-format.md §7.2). A centimeter is `Resolution / 2.54` pixels, with the description's
//! own `Resolution`. FlexColor exports only that part of a saved 3F. All four at 0, or no width or
//! height, mean the whole image.
//!
//! The one place these keys become pixels and back. The edges round as FlexColor's
//! `CalcCropRect` rounds them, so a file cropped in either program gives the same pixels in both.

use crate::settings::{ImageDescription, ImageSetting};

/// The size in pixels and the resolution of a stored scan, which a crop in cm needs to become
/// pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScanSize {
    pub width: usize,
    pub height: usize,
    /// 0 when it is not known. Used where a setting has no `Resolution` of its own.
    pub dpi: f64,
}

/// x, y, width, height in pixels.
pub type PixelCrop = (usize, usize, usize, usize);

/// The crop in cm (left, top, right, bottom), None when the setting asks for the whole image.
fn crop_cm(s: &ImageSetting) -> Option<[f64; 4]> {
    let d = s.description.as_ref()?;
    let c = [d.crop_left, d.crop_top, d.crop_right, d.crop_bottom].map(|v| v.unwrap_or(0.0));
    (c.iter().all(|v| v.is_finite()) && c[2] > c[0] && c[3] > c[1]).then_some(c)
}

/// The crop as stored, with the resolution it is measured in, to compare settings: None when the
/// whole image is kept.
pub fn crop_key(s: &ImageSetting) -> Option<([u64; 4], i64)> {
    crop_cm(s).map(|c| (c.map(f64::to_bits), resolution(s).unwrap_or(0)))
}

/// The resolution that the setting's crop is measured in.
fn resolution(s: &ImageSetting) -> Option<i64> {
    s.description
        .as_ref()?
        .resolution
        .filter(|r| (1..=MAX_RESOLUTION).contains(r))
}

/// The binary settings hold the resolution as an i16.
const MAX_RESOLUTION: i64 = i16::MAX as i64;

/// Takes the crop off: the four keys go to 0, FlexColor's "whole image". A setting that has none
/// of them stays as it is.
pub fn clear_crop(s: &mut ImageSetting) {
    if let Some(d) = &mut s.description {
        for v in crop_keys(d) {
            if v.is_some() {
                *v = Some(0.0);
            }
        }
    }
}

/// `to`'s crop becomes `from`'s, or none. Both are settings of one scan.
pub fn copy_crop(from: &ImageSetting, to: &mut ImageSetting) {
    match crop_cm(from) {
        Some(c) => {
            let d = to.description.get_or_insert_default();
            d.resolution = from.description.as_ref().and_then(|d| d.resolution);
            for (k, v) in crop_keys(d).into_iter().zip(c) {
                *k = Some(v);
            }
        }
        None => clear_crop(to),
    }
}

/// Left, top, right, bottom.
fn crop_keys(d: &mut ImageDescription) -> [&mut Option<f64>; 4] {
    [
        &mut d.crop_left,
        &mut d.crop_top,
        &mut d.crop_right,
        &mut d.crop_bottom,
    ]
}

impl ScanSize {
    pub fn new(width: usize, height: usize, dpi: f64) -> ScanSize {
        ScanSize { width, height, dpi }
    }

    /// The scan's own resolution as the `Resolution` key holds it.
    fn resolution(&self) -> Option<i64> {
        let r = self.dpi.round();
        (r >= 1.0 && r <= MAX_RESOLUTION as f64).then_some(r as i64)
    }

    /// Whether a crop can be stored in `s`: a crop is in cm, so it needs a resolution.
    pub fn can_crop(&self, s: &ImageSetting) -> bool {
        self.resolution().or(resolution(s)).is_some()
    }

    /// The part of the scan that `s` keeps, None when that is all of it. The left and top edges
    /// round to the nearest pixel, and the right and bottom ones to the pixel after (`+1` when
    /// inside the image), as FlexColor's do. FlexColor ignores a crop that covers 90 % of the
    /// image or more; this does not, so that an export is what the app shows.
    pub fn crop(&self, s: &ImageSetting) -> Option<PixelCrop> {
        let k = resolution(s).or(self.resolution())? as f64 / 2.54;
        let c = crop_cm(s)?;
        let span = |lo: f64, hi: f64, n: usize| {
            let px = |v: f64| ((v * k).round().max(0.0) as usize).min(n);
            let (a, b) = (px(lo), px(hi));
            (a, if b < n { b + 1 } else { b })
        };
        let (l, r) = span(c[0], c[2], self.width);
        let (t, b) = span(c[1], c[3], self.height);
        // A crop outside the image keeps nothing: it is not for this image.
        if l >= self.width || t >= self.height {
            return None;
        }
        let r = (l, t, r - l, b - t);
        (r != (0, 0, self.width, self.height)).then_some(r)
    }

    /// [`ScanSize::crop`] in a copy of the scan resized to `width` x `height`: the nearest whole
    /// pixels, at least one.
    pub fn crop_resized(&self, s: &ImageSetting, width: usize, height: usize) -> Option<PixelCrop> {
        let (x, y, w, h) = self.crop(s)?;
        let span = |a: usize, len: usize, full: usize, n: usize| {
            let at = |v: usize| (v as f64 * n as f64 / full as f64).round() as usize;
            let lo = at(a).min(n.saturating_sub(1));
            (lo, at(a + len).clamp(lo + 1, n.max(1)) - lo)
        };
        let (x, w) = span(x, w, self.width, width);
        let (y, h) = span(y, h, self.height, height);
        Some((x, y, w, h))
    }

    /// Makes the crop of `s`, a setting of this scan, the same part of `copy`, a resized copy of
    /// the scan.
    pub fn move_crop(&self, s: &mut ImageSetting, copy: ScanSize) {
        match self.crop_resized(s, copy.width, copy.height) {
            Some(r) => {
                copy.set_crop(s, r);
            }
            None => clear_crop(s),
        }
    }

    /// Size of what [`ScanSize::crop`] keeps.
    pub fn cropped(&self, s: &ImageSetting) -> (usize, usize) {
        self.crop(s)
            .map_or((self.width, self.height), |(_, _, w, h)| (w, h))
    }

    /// Stores pixels `(x, y, w, h)` of the scan as the crop, so that [`ScanSize::crop`] and
    /// FlexColor give back these pixels. The whole image, or less than 2 pixels a side (which the
    /// keys cannot hold), takes the crop off. `Resolution` becomes the scan's, because the crop is
    /// measured in it. False when the resolution is not known.
    pub fn set_crop(&self, s: &mut ImageSetting, (x, y, w, h): PixelCrop) -> bool {
        let Some(res) = self.resolution().or(resolution(s)) else {
            return false;
        };
        let (r, b) = ((x + w).min(self.width), (y + h).min(self.height));
        let whole = (x, y, r, b) == (0, 0, self.width, self.height);
        if whole || r < x + 2 || b < y + 2 {
            clear_crop(s);
            return true;
        }
        // The last pixel kept: the readers add one inside the image.
        let end = |v: usize, n: usize| if v < n { v - 1 } else { v };
        let px = [x, y, end(r, self.width), end(b, self.height)];
        let d = s.description.get_or_insert_default();
        d.resolution = Some(res);
        for (key, v) in crop_keys(d).into_iter().zip(px) {
            *key = Some(v as f64 * 2.54 / res as f64);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ImageCorrection;

    fn setting(cm: [f64; 4]) -> ImageSetting {
        let mut s = ImageSetting::new("s", ImageCorrection::positive());
        s.description = Some(ImageDescription {
            crop_left: Some(cm[0]),
            crop_top: Some(cm[1]),
            crop_right: Some(cm[2]),
            crop_bottom: Some(cm[3]),
            ..Default::default()
        });
        s
    }

    /// 2540 dpi: 1000 pixels a cm.
    const SCAN: ScanSize = ScanSize {
        width: 4000,
        height: 3000,
        dpi: 2540.0,
    };

    #[test]
    fn centimeters_from_the_top_left_of_the_stored_image() {
        let s = setting([1.0, 0.5, 3.0, 2.0]);
        assert_eq!(SCAN.crop(&s), Some((1000, 500, 2001, 1501)));
        // The right and bottom edges of the image have no pixel after them.
        let s = setting([1.0, 0.5, 4.0, 9.0]);
        assert_eq!(SCAN.crop(&s), Some((1000, 500, 3000, 2500)));
    }

    #[test]
    fn no_size_or_no_resolution_is_the_whole_image() {
        for cm in [
            [0.0; 4],
            [1.0, 1.0, 1.0, 2.0],
            [2.0, 1.0, 1.0, 2.0],
            [f64::NAN, 0.0, 1.0, 1.0],
            // All of it, and a crop that lies outside it.
            [0.0, 0.0, 4.0, 3.0],
            [5.0, 0.0, 6.0, 1.0],
        ] {
            assert_eq!(SCAN.crop(&setting(cm)), None, "{cm:?}");
        }
        let unknown = ScanSize { dpi: 0.0, ..SCAN };
        let mut s = setting([1.0, 1.0, 2.0, 2.0]);
        assert_eq!(unknown.crop(&s), None);
        assert!(!unknown.set_crop(&mut s, (0, 0, 10, 10)));
        let none = ImageSetting::new("s", ImageCorrection::positive());
        assert_eq!(SCAN.crop(&none), None);
    }

    #[test]
    fn the_crop_is_measured_in_the_settings_own_resolution() {
        let mut s = setting([1.0, 0.5, 3.0, 2.0]);
        s.description.as_mut().unwrap().resolution = Some(1270);
        assert_eq!(SCAN.crop(&s), Some((500, 250, 1001, 751)));
        // Writing a crop puts the scan's resolution there.
        assert!(SCAN.set_crop(&mut s, (500, 250, 1001, 751)));
        assert_eq!(s.description.as_ref().unwrap().resolution, Some(2540));
        assert_eq!(SCAN.crop(&s), Some((500, 250, 1001, 751)));
    }

    #[test]
    fn every_pixel_crop_comes_back_also_from_the_binary_floats() {
        for dpi in [2540.0, 3200.0, 7992.0, 1234.5] {
            let scan = ScanSize { dpi, ..SCAN };
            for r in [
                (0, 0, 2, 2),
                (1, 2, 3999, 2998),
                (0, 0, 3999, 3000),
                (17, 1031, 1777, 501),
                (3998, 2998, 2, 2),
            ] {
                let mut s = setting([0.0; 4]);
                assert!(scan.set_crop(&mut s, r));
                assert_eq!(scan.crop(&s), Some(r), "{dpi} {r:?}");
                for v in crop_keys(s.description.as_mut().unwrap()) {
                    *v = v.map(|v| f64::from(v as f32));
                }
                assert_eq!(scan.crop(&s), Some(r), "{dpi} {r:?} as f32");
            }
        }
    }

    #[test]
    fn the_whole_image_and_slivers_take_the_crop_off() {
        for r in [(0, 0, 4000, 3000), (5, 5, 1, 100)] {
            let mut s = setting([1.0, 1.0, 2.0, 2.0]);
            assert!(SCAN.set_crop(&mut s, r));
            assert_eq!(s, setting([0.0; 4]), "{r:?}");
        }
    }

    #[test]
    fn a_resized_copy_is_cut_at_the_same_place() {
        let s = setting([1.0, 0.5, 2.999, 1.999]);
        assert_eq!(SCAN.crop(&s), Some((1000, 500, 2000, 1500)));
        assert_eq!(SCAN.crop_resized(&s, 400, 300), Some((100, 50, 200, 150)));
        assert_eq!(SCAN.crop_resized(&s, 1, 1), Some((0, 0, 1, 1)));
        let copy = ScanSize::new(400, 300, 254.0);
        let mut moved = s.clone();
        SCAN.move_crop(&mut moved, copy);
        assert_eq!(copy.crop(&moved), Some((100, 50, 200, 150)));
        assert_eq!(SCAN.crop_resized(&setting([0.0; 4]), 400, 300), None);
    }
}
