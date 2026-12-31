//! Fine rotation (deskew): turning a scan by a small angle and cutting the upright picture out.
//!
//! A skewed picture is scanned through its axis-aligned bounding box, so the raw scan stays
//! untouched (FlexColor's 3F keys have quarter turns only, `docs/re/3f-format.md` §7.2). The skew
//! is Flexdrum state; development turns the box back by it and keeps the largest upright
//! rectangle the box holds at that angle, which is the picture (plus any kept film base).
//!
//! Angles are degrees, positive when the picture is turned clockwise as shown (y down).

use crate::helpers::round14;
use crate::image::Image;
use crate::pipeline::fill_rows;

/// Below this the skew is not worth a resample.
pub const MIN_SKEW_DEG: f32 = 0.05;
/// Larger skews are refused: past 45 degrees the box no longer pins the picture down.
pub const MAX_SKEW_DEG: f32 = 20.0;

/// Size of the upright picture that, turned by `deg`, has a bounding box `w` x `h`. At least 1 on
/// each side (a box too thin for the angle gives a sliver).
pub fn inner_size(w: f32, h: f32, deg: f32) -> (f32, f32) {
    let t = deg.abs().min(MAX_SKEW_DEG).to_radians();
    let (s, c) = t.sin_cos();
    let det = c * c - s * s;
    (
        ((w * c - h * s) / det).max(1.0),
        ((h * c - w * s) / det).max(1.0),
    )
}

/// Size of the bounding box of a `w` x `h` picture turned by `deg`.
pub fn outer_size(w: f32, h: f32, deg: f32) -> (f32, f32) {
    let (s, c) = deg.abs().to_radians().sin_cos();
    (w * c + h * s, w * s + h * c)
}

/// Whether a skew is large enough to resample for.
pub fn is_skewed(deg: f32) -> bool {
    deg.is_finite() && deg.abs() >= MIN_SKEW_DEG
}

/// Pixel size of [`straighten`]'s output for a `width` x `height` image.
pub fn straightened_size(width: usize, height: usize, deg: f32) -> (usize, usize) {
    if !is_skewed(deg) {
        return (width, height);
    }
    let (w, h) = inner_size(width as f32, height as f32, deg);
    (
        (w.round() as usize).clamp(1, width),
        (h.round() as usize).clamp(1, height),
    )
}

/// Turns `img` back by `deg` about its center and cuts out the upright picture (Catmull-Rom
/// bicubic). An unskewed image comes back as is.
pub fn straighten(img: &Image, deg: f32) -> Image {
    if !is_skewed(deg) || img.width < 2 || img.height < 2 {
        return img.clone();
    }
    let deg = deg.clamp(-MAX_SKEW_DEG, MAX_SKEW_DEG);
    let (ow, oh) = straightened_size(img.width, img.height, deg);
    let (s, c) = deg.to_radians().sin_cos();
    let (cx, cy) = (img.width as f32 / 2.0, img.height as f32 / 2.0);
    let (ocx, ocy) = (ow as f32 / 2.0, oh as f32 / 2.0);
    let mut out = Image::new(ow, oh);
    fill_rows(&mut out.data, ow * 3, |y, row| {
        let v = y as f32 + 0.5 - ocy;
        for (x, px) in row.chunks_mut(3).enumerate() {
            let u = x as f32 + 0.5 - ocx;
            // The upright point (u, v) sits turned by deg in the source.
            let sx = cx + u * c - v * s - 0.5;
            let sy = cy + u * s + v * c - 0.5;
            let v3 = bicubic(img, sx, sy, (0, 0), (img.width, img.height));
            px.copy_from_slice(&v3);
        }
    });
    out
}

/// Catmull-Rom weights for the four taps around a fractional position `t` (0..1).
fn weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

/// Pixels `rect` (x, y, w, h) of [`straighten`]'s output for a `full` (width, height) image,
/// from `part`: the pixels of that image starting at `origin`, covering every source pixel
/// [`source_rect`] names for `rect`. Equal to cutting `rect` out of the whole output.
pub fn straighten_part(
    part: &Image,
    origin: (usize, usize),
    full: (usize, usize),
    deg: f32,
    rect: (usize, usize, usize, usize),
) -> Image {
    let (x0, y0, w, h) = rect;
    let deg = deg.clamp(-MAX_SKEW_DEG, MAX_SKEW_DEG);
    let (ow, oh) = straightened_size(full.0, full.1, deg);
    let (s, c) = deg.to_radians().sin_cos();
    let (cx, cy) = (full.0 as f32 / 2.0, full.1 as f32 / 2.0);
    let (ocx, ocy) = (ow as f32 / 2.0, oh as f32 / 2.0);
    let mut out = Image::new(w, h);
    for y in 0..h {
        let v = (y0 + y) as f32 + 0.5 - ocy;
        for x in 0..w {
            let u = (x0 + x) as f32 + 0.5 - ocx;
            let sx = cx + u * c - v * s - 0.5;
            let sy = cy + u * s + v * c - 0.5;
            let i = (y * w + x) * 3;
            out.data[i..i + 3].copy_from_slice(&bicubic(part, sx, sy, origin, full));
        }
    }
    out
}

/// The source pixels (x, y, w, h) that output pixels `rect` of [`straighten`] on a `full`
/// image read: the bicubic taps around each one's position, within the image.
pub fn source_rect(
    full: (usize, usize),
    deg: f32,
    rect: (usize, usize, usize, usize),
) -> (usize, usize, usize, usize) {
    let (x0, y0, w, h) = rect;
    let deg = deg.clamp(-MAX_SKEW_DEG, MAX_SKEW_DEG);
    let (ow, oh) = straightened_size(full.0, full.1, deg);
    let (s, c) = deg.to_radians().sin_cos();
    let (cx, cy) = (full.0 as f32 / 2.0, full.1 as f32 / 2.0);
    let (ocx, ocy) = (ow as f32 / 2.0, oh as f32 / 2.0);
    let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
    for (px, py) in [(x0, y0), (x0 + w, y0), (x0, y0 + h), (x0 + w, y0 + h)] {
        // Corners of the pixel centers' span (the last center is half a pixel in).
        let u = px as f32 + if px == x0 { 0.5 } else { -0.5 } - ocx;
        let v = py as f32 + if py == y0 { 0.5 } else { -0.5 } - ocy;
        let (sx, sy) = (cx + u * c - v * s - 0.5, cy + u * s + v * c - 0.5);
        lo = (lo.0.min(sx), lo.1.min(sy));
        hi = (hi.0.max(sx), hi.1.max(sy));
    }
    // Taps run from floor - 1 to floor + 2; one more each way absorbs rounding.
    let clamp = |v: f32, n: usize| (v.max(0.0) as usize).min(n.saturating_sub(1));
    let (l, t) = (
        clamp(lo.0.floor() - 2.0, full.0),
        clamp(lo.1.floor() - 2.0, full.1),
    );
    let (r, b) = (
        clamp(hi.0.floor() + 3.0, full.0),
        clamp(hi.1.floor() + 3.0, full.1),
    );
    (l, t, r - l + 1, b - t + 1)
}

/// A `full`-size image at a fractional pixel position (pixel centers at integers), edges
/// repeated, read from `img`: the part of it starting at `origin`.
#[inline]
fn bicubic(img: &Image, x: f32, y: f32, origin: (usize, usize), full: (usize, usize)) -> [u16; 3] {
    // Prototype: four lanes a tap (the fourth is dropped), the same sums in the same order.
    if x >= 1.0 && y >= 1.0 && x + 4.0 < full.0 as f32 && y + 4.0 < full.1 as f32 {
        let (xi, yi) = (x as i32, y as i32);
        let (wx, wy) = (weights(x - xi as f32), weights(y - yi as f32));
        let (x0, y0) = (xi as usize - 1 - origin.0, yi as usize - 1 - origin.1);
        if x0 + 5 <= img.width {
            let mut acc = [0f32; 4];
            for (j, wyj) in wy.iter().enumerate() {
                let at = ((y0 + j) * img.width + x0) * 3;
                let t: &[u16; 13] = img.data[at..at + 13].try_into().unwrap();
                for (i, wxi) in wx.iter().enumerate() {
                    let k = wyj * wxi;
                    let p = [t[i * 3], t[i * 3 + 1], t[i * 3 + 2], t[i * 3 + 3]].map(f32::from);
                    for c in 0..4 {
                        acc[c] += k * p[c];
                    }
                }
            }
            return [round14(acc[0]), round14(acc[1]), round14(acc[2])];
        }
    }
    let (xf, yf) = (x.floor(), y.floor());
    let (wx, wy) = (weights(x - xf), weights(y - yf));
    let (x0, y0) = (xf as i64 - 1, yf as i64 - 1);
    let (w, h) = (full.0 as i64, full.1 as i64);
    let mut acc = [0f32; 3];
    // Away from the edges the taps are four whole pixels of four rows, with nothing to clamp.
    if x0 >= 0 && y0 >= 0 && x0 + 4 <= w && y0 + 4 <= h {
        let (x0, y0) = (x0 as usize - origin.0, y0 as usize - origin.1);
        for (j, wyj) in wy.iter().enumerate() {
            let at = ((y0 + j) * img.width + x0) * 3;
            let taps = img.data[at..at + 12].as_chunks::<3>().0;
            for (wxi, px) in wx.iter().zip(taps) {
                let k = wyj * wxi;
                for c in 0..3 {
                    acc[c] += k * f32::from(px[c]);
                }
            }
        }
        return acc.map(round14);
    }
    for (j, wyj) in wy.iter().enumerate() {
        let yy = (y0 + j as i64).clamp(0, h - 1) as usize - origin.1;
        let row = img.row(yy);
        for (i, wxi) in wx.iter().enumerate() {
            let xx = (x0 + i as i64).clamp(0, w - 1) as usize - origin.0;
            let k = wyj * wxi;
            for c in 0..3 {
                acc[c] += k * f32::from(row[xx * 3 + c]);
            }
        }
    }
    acc.map(round14)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_and_outer_sizes_invert() {
        for deg in [-7.0f32, -1.3, 0.0, 0.4, 3.0, 12.0] {
            let (w, h) = (360.0, 240.0);
            let (bw, bh) = outer_size(w, h, deg);
            let (iw, ih) = inner_size(bw, bh, deg);
            assert!(
                (iw - w).abs() < 1e-2 && (ih - h).abs() < 1e-2,
                "{deg}: {iw} {ih}"
            );
        }
        assert_eq!(straightened_size(100, 50, 0.01), (100, 50));
    }

    /// A bright upright rectangle turned by a known angle comes back upright and filling the
    /// output, with dark corners gone.
    #[test]
    fn straightens_a_turned_rectangle() {
        let deg = 4.0f32;
        let (pw, ph) = (300.0f32, 200.0f32);
        let (bw, bh) = outer_size(pw, ph, deg);
        let (w, h) = (bw.ceil() as usize, bh.ceil() as usize);
        let mut img = Image::new(w, h);
        let (s, c) = deg.to_radians().sin_cos();
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                // Back to the picture's own axes.
                let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
                if u.abs() < pw / 2.0 && v.abs() < ph / 2.0 {
                    let i = (y * w + x) * 3;
                    // Left half brighter than the right, to check the direction.
                    let val = if u < 0.0 { 12000 } else { 8000 };
                    img.data[i..i + 3].fill(val);
                }
            }
        }
        let out = straighten(&img, deg);
        assert!((out.width as f32 - pw).abs() <= 2.0, "{}", out.width);
        assert!((out.height as f32 - ph).abs() <= 2.0, "{}", out.height);
        // Inside a 2-pixel border every pixel is picture; the halves are where they belong.
        for y in 2..out.height - 2 {
            for x in 2..out.width - 2 {
                let v = out.pixel(x, y)[0];
                assert!(v > 7000, "({x},{y}) = {v}");
            }
        }
        assert!(out.pixel(10, out.height / 2)[0] > 11000);
        assert!(out.pixel(out.width - 10, out.height / 2)[0] < 9000);
    }
}
