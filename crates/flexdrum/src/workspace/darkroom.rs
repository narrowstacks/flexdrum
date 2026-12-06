//! Darkroom live effects: the area a scan has yet to reach becomes a piece of the darkroom.
//!
//! * **Tray**: a developer tray under a red safelight. Caustic filaments crawl over the liquid,
//!   the newest rows' colors seep out of the scan line as a silver image first and color later,
//!   every band that lands sends an agitation ripple rolling out, and the line bleeds red
//!   halation.
//! * **Grain**: silver halide. The colors of the arriving rows develop out of boiling film grain
//!   that thins with distance from the line; each landed band blooms a wave of grains.
//!
//! Both are computed per pixel on the CPU into a small image that the viewer stretches
//! over the rows to come (bilinear upscaling gives the soft look), accumulating light in f32 and
//! tone mapping before the 8-bit, dithered upload.
//!
//! Like `fx`, everything here is a pure function of time and the arriving rows, so a frozen time
//! is a still picture and the motion can be tested. Scanner space: `u` runs along the scan line
//! (0..1) and `y` is a fraction of the scan, growing in the direction the scan advances.

use std::f32::consts::{PI, TAU};

use super::fx::{self, BURST_LIFE, Burst};
use super::live::hash;

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// A fast sine (parabolic approximation, error under 1%): the per-pixel fields call it a few
/// dozen times a pixel, and nobody can tell.
fn fsin(x: f32) -> f32 {
    let w = x - TAU * ((x + PI) / TAU).floor();
    let a = 1.273_239_5 * w - 0.405_284_73 * w * w.abs();
    0.225 * (a * a.abs() - a) + a
}

fn mix(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k)
}

fn luma(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// The red of a darkroom safelight.
const SAFELIGHT: [f32; 3] = [0.62, 0.075, 0.025];
/// Halation: highlight light bleeding red through the film base.
const HALATION: [f32; 3] = [1.0, 0.24, 0.07];
/// How fast an agitation ripple travels, points a second.
const RIPPLE_SPEED: f32 = 260.0;
/// Grain boils at this many frames a second, like a projected 8 mm film.
const GRAIN_FPS: f32 = 12.0;

/// What the effects need to know about the scan right now.
#[derive(Clone, Copy)]
pub struct Scene<'a> {
    /// Seconds since the scan began (0 with reduced motion).
    pub t: f32,
    /// 0..1, just after rows arrive.
    pub boost: f32,
    /// Where the scan line is (fraction of the scan shown).
    pub f: f32,
    /// The scan's size in points along and across the line.
    pub along: f32,
    pub down: f32,
    pub bursts: &'a [Burst],
    /// The newest row's colors along the line (0..1).
    pub tint: &'a [[f32; 3]],
    pub accent: [f32; 3],
    /// B&W film: the image is silver, not dye.
    pub mono: bool,
    /// The placeholder color the rows to come would show.
    pub base: [f32; 3],
}

impl Scene<'_> {
    /// Points ahead of the scan line at scan position `y`.
    fn ahead(&self, y: f32) -> f32 {
        (y - self.f).max(0.0) * self.down
    }

    /// The image color the arriving rows give at `u`, lifted so dark film still shows.
    fn emulsion(&self, u: f32) -> [f32; 3] {
        let c = fx::tint_at(self.tint, u, self.accent);
        if self.mono {
            let v = (luma(c) * 1.5 + 0.12).min(1.0);
            [v * 0.97, v * 0.98, v]
        } else {
            let lifted = c.map(|v| (v * 1.5 + 0.06).min(1.0));
            mix(lifted, fx::glow_color(c, self.accent), 0.4)
        }
    }
}

/// How strongly agitation ripples pass `d` points ahead of the line (0..about 1.5): rings
/// rolling out from where each band landed, widening and fading as they go.
pub fn ripple(s: &Scene, d: f32) -> f32 {
    s.bursts
        .iter()
        .map(|b| {
            let age = s.t - b.t;
            if !(0.0..BURST_LIFE).contains(&age) {
                return 0.0;
            }
            let origin = (b.at - s.f) * s.down;
            let r = origin + age * RIPPLE_SPEED;
            let w = 10.0 + 28.0 * age;
            let k = (d - r) / w;
            let fade = 1.0 - age / BURST_LIFE;
            (-k * k).exp() * fade * fade * (0.45 + (b.jump * 30.0).min(0.55))
        })
        .sum::<f32>()
        .min(1.5)
}

/// A net of bright caustic filaments (0..about 1): three warped sine ridges, the way light
/// wrinkles through moving water.
fn caustics(x: f32, y: f32, t: f32) -> f32 {
    let wx = x + 1.3 * fsin(y * 0.9 + t * 0.7) + 0.8 * fsin(y * 2.1 - t * 0.5);
    let wy = y + 1.3 * fsin(x * 0.8 - t * 0.6) + 0.8 * fsin(x * 1.9 + t * 0.4);
    let ridge = |v: f32| {
        let q = 1.0 - v.abs();
        q * q * q
    };
    let a = ridge(fsin(wx + wy * 0.5));
    let b = ridge(fsin(wy - wx * 0.5 + 1.7));
    let c = ridge(fsin((wx + wy) * 0.7 + t * 0.3));
    (0.5 * a + 0.5 * b + 0.4 * c).min(1.2)
}

/// Light added on top of `base`, tone mapped so overlapping light saturates toward white
/// instead of clipping.
fn expose(base: [f32; 3], add: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| base[i] + (1.0 - base[i]) * (1.0 - (-add[i]).exp()))
}

/// The tray at (`u`, `y`): linear display color 0..1.
pub fn tray(s: &Scene, u: f32, y: f32) -> [f32; 3] {
    let d = s.ahead(y);
    let reach = (s.down * 0.40).clamp(100.0, 420.0);
    let wide = (-d / (reach * (1.0 + 0.5 * s.boost))).exp();
    let near = (-d / (reach * 0.4)).exp();
    let rip = ripple(s, d);

    let k = TAU / 190.0;
    let (px, py) = (u * s.along * k, y * s.down * k);
    let tt = s.t * 0.55;
    let cau = caustics(px + rip * 1.2, py - rip * 0.8, tt);
    let cloud = 0.5 + 0.5 * fsin(px * 0.9 + fsin(py * 0.7 + tt * 0.4) * 1.5 + tt * 0.3);

    let mut add = [0.0f32; 3];
    // The safelight pools toward the line; filaments catch it.
    let pool = 0.12 + 0.55 * wide;
    let lit = pool * (0.22 + 0.9 * cau + 0.35 * cloud * wide);
    for c in 0..3 {
        add[c] += SAFELIGHT[c] * lit;
    }
    // The image coming up: silver first (gray), the dyes a little later (closer to the line).
    let img = s.emulsion(u);
    let sat = near.powf(0.6);
    let gray = luma(img);
    let col = mix([gray; 3], img, sat);
    let dev = near * (0.40 + 0.60 * cloud) + 0.30 * wide * cloud;
    for c in 0..3 {
        add[c] += col[c] * dev * 0.7;
    }
    // Ripples catch the light.
    let crest = mix(fx::whiten(img, 0.5), [1.0, 0.5, 0.3], 0.4);
    for c in 0..3 {
        add[c] += crest[c] * rip * 0.55;
    }
    // Halation hugs the line.
    let h = (-d / 9.0).exp() * (0.18 + 0.35 * s.boost);
    for c in 0..3 {
        add[c] += HALATION[c] * h;
    }
    expose(s.base, add)
}

/// Smooth value noise over the pixel grid (cells of about three pixels): round grain clumps
/// rather than single-pixel static.
fn clump(i: u32, j: u32, frame: u32) -> f32 {
    let (x, y) = (i as f32 / 3.0, j as f32 / 3.0);
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (x - xi, y - yi);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let at = |dx: u32, dy: u32| unit(hash(xi as u32 + dx, yi as u32 + dy, frame ^ 0x55));
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * sx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * sx;
    top + (bottom - top) * sy
}

/// Grain at buffer pixel (`i`, `j`), standing for (`u`, `y`): linear display color 0..1.
pub fn grain(s: &Scene, i: u32, j: u32, u: f32, y: f32) -> [f32; 3] {
    let d = s.ahead(y);
    let frame = (s.t * GRAIN_FPS) as u32;
    let reach = (s.down * 0.36).clamp(90.0, 380.0);
    let rip = ripple(s, d);
    let cov = ((-1.2 * d / (reach * (1.0 + 0.6 * s.boost))).exp() * 1.15 + rip * 0.6).min(1.0);
    // Clumped grain: a fine hash blended with a coarser one that spans two pixels.
    let g = 0.55 * unit(hash(i, j, frame)) + 0.45 * clump(i, j, frame);
    let a = ((cov * 0.95 - g) * 6.0).clamp(0.0, 1.0);
    let size = 0.5 + 0.5 * unit(hash(i, j, frame ^ 0x77));
    let fog = 0.75 + 0.5 * unit(hash(i, j, frame ^ 0x09));
    let col = s.emulsion(u);
    let mut out = [0, 1, 2].map(|c| s.base[c] * fog * (1.0 - a) + col[c] * size * a);
    // Rare silver glints, strongest next to the line.
    let glint = unit(hash(i, j, frame.wrapping_mul(7).wrapping_add(3)));
    if glint > 0.9975 {
        let k = 0.25 + 0.75 * (-d / (reach * 0.5)).exp();
        out = [0, 1, 2].map(|c| out[c] + (1.0 - out[c]) * k);
    }
    out
}

/// Which per-pixel effect to render.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Tray,
    Grain,
}

impl Field {
    /// Pixels in the effect image: about 1/12 of a 1000 x 700 viewer at full quality, a
    /// third of that for light.
    pub fn pixels(self, full: bool) -> usize {
        match (self, full) {
            (Field::Tray, true) => 16_000,
            (Field::Tray, false) => 5_000,
            (Field::Grain, true) => 48_000,
            (Field::Grain, false) => 9_000,
        }
    }
}

/// Image size for a `w` x `h` points area holding about `pixels` pixels.
pub fn buffer_size(w: f32, h: f32, pixels: usize) -> (usize, usize) {
    let aspect = (w / h.max(1.0)).clamp(0.05, 20.0);
    let bw = ((pixels as f32 * aspect).sqrt().round() as usize).clamp(8, 400);
    let bh = ((bw as f32 / aspect).round() as usize).clamp(8, 400);
    (bw, bh)
}

/// 0..1 to a byte, with `noise` (about -1..1) dithering the rounding so faint gradients do not
/// band.
fn byte(v: f32, noise: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + noise * 0.9 + 0.5).clamp(0.0, 255.0) as u8
}

/// Renders `field` into `out` as `w` x `h` opaque BGRA (the order GPUI images take). `map`
/// turns a position in the image (0..1 each way) into scanner space (`u`, `y`).
pub fn render(
    field: Field,
    s: &Scene,
    w: usize,
    h: usize,
    map: &dyn Fn(f32, f32) -> (f32, f32),
    out: &mut Vec<u8>,
) {
    out.clear();
    out.reserve(w * h * 4);
    for j in 0..h {
        for i in 0..w {
            let (u, y) = map((i as f32 + 0.5) / w as f32, (j as f32 + 0.5) / h as f32);
            let c = match field {
                Field::Tray => tray(s, u, y),
                Field::Grain => grain(s, i as u32, j as u32, u, y),
            };
            let n = unit(hash(i as u32, j as u32, 0xD17)) + unit(hash(j as u32, i as u32, 0xD18))
                - 1.0;
            out.extend_from_slice(&[byte(c[2], n), byte(c[1], n), byte(c[0], n), 255]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::Orient;

    const TINT: [[f32; 3]; 4] = [
        [0.8, 0.3, 0.1],
        [0.2, 0.6, 0.3],
        [0.1, 0.2, 0.7],
        [0.7, 0.7, 0.2],
    ];

    fn scene<'a>(t: f32, bursts: &'a [Burst], tint: &'a [[f32; 3]]) -> Scene<'a> {
        Scene {
            t,
            boost: 0.0,
            f: 0.3,
            along: 800.0,
            down: 600.0,
            bursts,
            tint,
            accent: [1.0, 0.7, 0.2],
            mono: false,
            base: [0.04, 0.03, 0.03],
        }
    }

    fn sum(c: [f32; 3]) -> f32 {
        c[0] + c[1] + c[2]
    }

    #[test]
    fn tray_is_brightest_at_the_line_and_moves() {
        let s = scene(1.0, &[], &TINT);
        let near = sum(tray(&s, 0.4, 0.31));
        let far = sum(tray(&s, 0.4, 0.95));
        assert!(near > far * 1.5, "{near} {far}");
        let later = scene(2.3, &[], &TINT);
        assert_ne!(tray(&s, 0.4, 0.5), tray(&later, 0.4, 0.5));
        assert_eq!(tray(&s, 0.4, 0.5), tray(&s, 0.4, 0.5));
        for c in tray(&s, 0.2, 0.31) {
            assert!((0.0..=1.0).contains(&c));
        }
    }

    #[test]
    fn tray_ripple_rolls_out_after_a_burst() {
        let b = [Burst {
            t: 1.0,
            at: 0.3,
            jump: 0.02,
        }];
        let s = scene(1.5, &b, &TINT);
        // After 0.5 s the ring sits about 130 points ahead of the line.
        let y_ring = 0.3 + 130.0 / 600.0;
        let on = ripple(&s, 130.0);
        let off = ripple(&s, 400.0);
        assert!(on > 0.3 && off < 0.05, "{on} {off}");
        assert!(sum(tray(&s, 0.4, y_ring)) > sum(tray(&scene(1.5, &[], &TINT), 0.4, y_ring)));
        // Spent bursts leave nothing.
        assert_eq!(ripple(&scene(9.0, &b, &TINT), 130.0), 0.0);
    }

    #[test]
    fn tray_tints_toward_the_arriving_row_and_goes_silver_for_mono() {
        let s = scene(0.0, &[], &TINT);
        let c = tray(&s, 0.1, 0.305);
        // The first sample is red-dominant.
        assert!(c[0] > c[2], "{c:?}");
        let mono = Scene { mono: true, ..s };
        let m = tray(&mono, 0.1, 0.305);
        // Silver is near neutral compared with the safelight's red.
        assert!((m[0] - m[2]).abs() < (c[0] - c[2]).abs(), "{m:?} {c:?}");
    }

    #[test]
    fn grain_thins_with_distance_and_boils() {
        let near_lit = |s: &Scene| {
            (0..40u32)
                .flat_map(|i| (0..8u32).map(move |j| (i, j)))
                .map(|(i, j)| sum(grain(s, i, j, i as f32 / 40.0, 0.31 + j as f32 * 0.001)))
                .sum::<f32>()
        };
        let far_lit = |s: &Scene| {
            (0..40u32)
                .flat_map(|i| (0..8u32).map(move |j| (i, j)))
                .map(|(i, j)| sum(grain(s, i, j, i as f32 / 40.0, 0.95 + j as f32 * 0.001)))
                .sum::<f32>()
        };
        let s = scene(0.0, &[], &TINT);
        assert!(near_lit(&s) > far_lit(&s) * 2.0);
        // The pattern changes from one grain frame to the next, and holds within one.
        let next = scene(1.0 / GRAIN_FPS + 0.001, &[], &TINT);
        let hold = scene(0.02, &[], &TINT);
        assert_ne!(near_lit(&s), near_lit(&next));
        assert_eq!(near_lit(&s), near_lit(&hold));
    }

    #[test]
    fn render_fills_an_opaque_deterministic_image() {
        let s = scene(0.7, &[], &TINT);
        let identity = |x: f32, y: f32| (x, 0.3 + 0.7 * y);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for field in [Field::Tray, Field::Grain] {
            render(field, &s, 32, 20, &identity, &mut a);
            render(field, &s, 32, 20, &identity, &mut b);
            assert_eq!(a.len(), 32 * 20 * 4);
            assert_eq!(a, b);
            assert!(a.chunks(4).all(|p| p[3] == 255));
            assert!(a.iter().any(|&v| v > 40));
        }
    }

    #[test]
    fn buffer_sizes_follow_the_aspect_and_stay_small() {
        let (w, h) = buffer_size(1000.0, 700.0, Field::Tray.pixels(true));
        assert!((w * h) as f32 / 16_000.0 > 0.9 && ((w * h) as f32 / 16_000.0) < 1.1);
        assert!(w > h);
        let (lw, lh) = buffer_size(1000.0, 700.0, Field::Tray.pixels(false));
        assert!(lw * lh < w * h / 2);
        // A sliver of rows still to come stays valid.
        let (sw, sh) = buffer_size(1000.0, 2.0, 16_000);
        assert!(sw >= 8 && sh >= 8 && sw <= 400);
    }

    #[test]
    fn the_inverse_orientation_maps_view_back_to_scanner() {
        for turns in 0..4 {
            for mirror in [false, true] {
                let o = Orient { turns, mirror };
                let p = (0.2, 0.7);
                let back = o.inverse().point(o.point(p));
                assert!((back.0 - p.0).abs() < 1e-5 && (back.1 - p.1).abs() < 1e-5, "{o:?}");
            }
        }
    }

    /// Cost of one frame of each effect on this machine (main thread, release build):
    /// `cargo test --release -p flexdrum --features "ui-test gpui-fast" darkroom::tests::cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn cost() {
        use std::time::Instant;
        let tint: Vec<[f32; 3]> = (0..80).map(|i| TINT[i / 20]).collect();
        let bursts = [Burst { t: 1.0, at: 0.3, jump: 0.02 }, Burst { t: 1.4, at: 0.32, jump: 0.02 }];
        let s = scene(1.6, &bursts, &tint);
        let map = |x: f32, y: f32| (x, 0.3 + 0.7 * y);
        let mut buf = Vec::new();
        for (name, field) in [("tray", Field::Tray), ("grain", Field::Grain)] {
            for full in [true, false] {
                let (w, h) = buffer_size(380.0, 680.0, field.pixels(full));
                let n = 200;
                let t0 = Instant::now();
                for k in 0..n {
                    let s = Scene { t: 1.6 + k as f32 * 0.016, ..s };
                    render(field, &s, w, h, &map, &mut buf);
                }
                let ms = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
                println!("{name} {} {w}x{h}: {ms:.3} ms a frame", if full { "full" } else { "light" });
            }
        }
    }
}
