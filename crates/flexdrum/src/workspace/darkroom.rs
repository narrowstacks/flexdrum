//! Darkroom live effects: the area a scan has yet to reach becomes a piece of the darkroom.
//!
//! * **Tray**: a developer tray under a red safelight. Caustic filaments crawl over the liquid,
//!   the newest rows' colors seep out of the scan line as a silver image first and color later,
//!   every band that lands sends an agitation ripple rolling out, and the line bleeds red
//!   halation.
//! * **Grain**: silver halide. The colors of the arriving rows develop out of boiling film grain
//!   that thins with distance from the line; each landed band blooms a wave of grains.
//! * **Strip**: a backlit film strip with sprocket holes chasing toward the line, DX edge
//!   bars, frame lines and a red LED timer with a progress bar, like a darkroom timer.
//!
//! Tray and Grain are computed per pixel on the CPU into a small image that the viewer stretches
//! over the rows to come (bilinear upscaling gives the soft look), accumulating light in f32 and
//! tone mapping before the 8-bit, dithered upload. Strip is plain quads.
//!
//! Like `fx`, everything here is a pure function of time and the arriving rows, so a frozen time
//! is a still picture and the motion can be tested. Scanner space: `u` runs along the scan line
//! (0..1) and `y` is a fraction of the scan, growing in the direction the scan advances.

use std::f32::consts::{PI, TAU};

use super::fx::{self, BURST_LIFE, Burst, Fill, Glow};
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
    /// Fraction of the rows received so far.
    pub done: f32,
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

/// The film base the strip shows, from the film in the scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    /// Color negative: the orange mask.
    Orange,
    /// B&W negative: a gray base.
    Gray,
    /// A positive (slide): black.
    Black,
}

impl Base {
    pub fn color(self) -> [f32; 3] {
        match self {
            Base::Orange => [0.20, 0.085, 0.03],
            Base::Gray => [0.085, 0.085, 0.09],
            Base::Black => [0.02, 0.02, 0.024],
        }
    }
}

/// Width of one sprocket rail as a fraction of the scan's width.
pub fn rail_width(along: f32) -> f32 {
    (along * 0.09).clamp(16.0, 44.0) / along.max(1.0)
}

/// Frame length along the scan, points.
fn frame_pitch(along: f32) -> f32 {
    (along * 0.85).max(60.0)
}

/// Sprocket holes, edge bars and frame lines of the strip, as flat glows in scanner space
/// (only the rows still to come, the viewer clips the rest). Holes light up in a chase running
/// toward the line, and glow brighter near it. Roughly 1 quad a 7 points of strip.
pub fn strip(s: &Scene) -> Vec<Glow> {
    let (along, down) = (s.along, s.down);
    if along <= 0.0 || down <= 0.0 || s.f >= 1.0 {
        return Vec::new();
    }
    let rail = rail_width(along);
    let rail_pt = rail * along;
    let hole_w = rail_pt * 0.5;
    let hole_h = hole_w * 0.72;
    let pitch = hole_h * 1.9;
    let (pu, py) = (1.0 / along, 1.0 / down);
    let start = ((s.f * down / pitch).floor() as i32).max(0);
    let end = ((down / pitch).ceil() as i32).min(start + 220);
    let lamp = [1.0, 0.82, 0.52];
    let ink = [0.95, 0.62, 0.16];
    let mut out = Vec::with_capacity(2 * (end - start).max(0) as usize + 64);
    for k in start..end {
        let y = (k as f32 + 0.5) * pitch * py;
        let d = (y - s.f) * down;
        let near = 0.45 + 0.55 * (-d / 260.0).exp();
        let phase = (k as f32 * 0.12 + s.t * 0.9).rem_euclid(1.0);
        let chase = (1.0 - phase).powi(4);
        let a = (near * (0.30 + 0.70 * chase) + 0.25 * s.boost * near).min(1.0);
        for side in 0..2 {
            let cu = if side == 0 { rail * 0.5 } else { 1.0 - rail * 0.5 };
            out.push(Glow {
                u: cu - hole_w * 0.5 * pu,
                y: y - hole_h * 0.5 * py,
                w: hole_w * pu,
                h: hole_h * py,
                blur: 0.0,
                spread: 0.0,
                color: lamp,
                alpha: a,
                fill: Fill::Flat,
            });
        }
    }
    // Frame lines and a DX-style bar code at the start of each frame, on each side of the image.
    let fp = frame_pitch(along);
    let f0 = ((s.f * down / fp).floor() as i32).max(0);
    let f1 = ((down / fp).ceil() as i32).min(f0 + 40);
    for n in f0..=f1 {
        let y = n as f32 * fp * py;
        if y > 1.0 {
            break;
        }
        out.push(Glow {
            u: rail,
            y: y - 0.5 * py,
            w: 1.0 - 2.0 * rail,
            h: 1.0 * py,
            blur: 0.0,
            spread: 0.0,
            color: [0.9, 0.8, 0.6],
            alpha: 0.16,
            fill: Fill::Flat,
        });
        for side in 0..2u32 {
            let x0 = if side == 0 {
                rail + 3.0 * pu
            } else {
                1.0 - rail - 3.0 * pu - 22.0 * pu
            };
            for bar in 0..11u32 {
                let hsh = hash(n as u32, side, bar);
                if unit(hsh) < 0.35 {
                    continue;
                }
                let wide = if unit(hash(hsh, 3, 4)) < 0.3 { 2.0 } else { 1.0 };
                out.push(Glow {
                    u: x0 + bar as f32 * 2.0 * pu,
                    y: y + 5.0 * py,
                    w: wide * pu,
                    h: 12.0 * py,
                    blur: 0.0,
                    spread: 0.0,
                    color: ink,
                    alpha: 0.55,
                    fill: Fill::Flat,
                });
            }
        }
    }
    out
}

/// Segments (a..g, bit 0..6) lit for each digit of a seven-segment display.
const SEGMENTS: [u8; 10] = [
    0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07, 0x7F, 0x6F,
];

/// `elapsed` seconds as the digits of "MM:SS" (minutes capped at 99).
pub fn clock_digits(elapsed: f32) -> [u8; 4] {
    let total = elapsed.max(0.0) as u32;
    let (m, s) = ((total / 60).min(99), total % 60);
    [(m / 10) as u8, (m % 10) as u8, (s / 10) as u8, (s % 10) as u8]
}

/// Number of lit segments a digit uses.
#[cfg(test)]
fn lit_segments(digit: u8) -> u32 {
    SEGMENTS[digit as usize % 10].count_ones()
}

/// The darkroom timer: red LED digits counting the scan's minutes and seconds, a blinking
/// colon, ghosts of the unlit segments and a progress bar underneath. Laid out over `rest`
/// (the rows to come, normalized to an `aw` x `ah` points area) and returned in that area's
/// normalized coordinates (unrotated: the timer always reads upright). Empty when there is
/// no room. `halo` adds a blurred glow to lit segments.
pub fn timer(s: &Scene, rest: (f32, f32, f32, f32), area: (f32, f32), halo: bool) -> Vec<Glow> {
    let (rx, ry, rw, rh) = (rest.0 * area.0, rest.1 * area.1, rest.2 * area.0, rest.3 * area.1);
    let hgt = (rh * 0.26).min(rw * 0.17).min(84.0);
    if hgt < 18.0 {
        return Vec::new();
    }
    let wid = hgt * 0.56;
    let th = hgt * 0.12;
    let gap = hgt * 0.2;
    let colon_w = hgt * 0.22;
    let total = 4.0 * wid + 3.0 * gap + colon_w + 2.0 * gap;
    let x0 = rx + (rw - total) / 2.0;
    let y0 = ry + rh * 0.5 - hgt * 0.6;
    let digits = clock_digits(s.t);
    let on = [1.0, 0.13, 0.07];
    let mut out = Vec::with_capacity(80);
    let (nu, nv) = (1.0 / area.0, 1.0 / area.1);
    let mut seg = |x: f32, y: f32, w: f32, h: f32, lit: bool| {
        out.push(Glow {
            u: x * nu,
            y: y * nv,
            w: w * nu,
            h: h * nv,
            blur: if lit && halo { 7.0 } else { 0.0 },
            spread: 0.0,
            color: on,
            alpha: if lit { 0.95 } else { 0.07 },
            fill: Fill::Flat,
        });
    };
    let half = hgt / 2.0;
    let mut x = x0;
    for (n, &dg) in digits.iter().enumerate() {
        if n == 2 {
            x += gap;
            // The colon blinks once a second (steady with reduced motion, where t is 0).
            let lit = s.t == 0.0 || s.t.fract() < 0.6;
            let cx = x + colon_w / 2.0 - th / 2.0;
            seg(cx, y0 + hgt * 0.3, th, th, lit);
            seg(cx, y0 + hgt * 0.7 - th, th, th, lit);
            x += colon_w + gap;
        }
        let mask = SEGMENTS[dg as usize % 10];
        let parts = [
            (th, 0.0, wid - 2.0 * th, th),                       // a
            (wid - th, th * 0.8, th, half - th),                 // b
            (wid - th, half, th, half - th),                     // c
            (th, hgt - th, wid - 2.0 * th, th),                  // d
            (0.0, half, th, half - th),                          // e
            (0.0, th * 0.8, th, half - th),                      // f
            (th, half - th * 0.5, wid - 2.0 * th, th),           // g
        ];
        for (bit, (sx, sy, sw, sh)) in parts.into_iter().enumerate() {
            seg(x + sx, y0 + sy, sw, sh, mask >> bit & 1 == 1);
        }
        x += wid + gap;
    }
    // Progress: a thin track filling as the rows arrive.
    let by = y0 + hgt + hgt * 0.32;
    let bh = (hgt * 0.07).max(2.0);
    seg(x0, by, total, bh, false);
    let fill = total * s.done.clamp(0.0, 1.0);
    if fill > bh {
        seg(x0, by, fill, bh, true);
    }
    out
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
            done: 0.3,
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

    #[test]
    fn strip_holes_sit_in_the_rails_and_chase_toward_the_line() {
        let s = scene(0.0, &[], &TINT);
        let rail = rail_width(s.along);
        let g = strip(&s);
        assert!(!g.is_empty() && g.len() < 600, "{}", g.len());
        let holes: Vec<&Glow> = g.iter().filter(|g| g.color == [1.0, 0.82, 0.52]).collect();
        assert!(holes.len() > 20);
        for h in &holes {
            let mid = h.u + h.w / 2.0;
            assert!(mid < rail || mid > 1.0 - rail, "{mid}");
            // At most one hole pitch behind the line (the viewer clips it).
            assert!(h.y >= s.f - 0.06);
        }
        // The chase moves: the same strip a moment later has different hole brightness.
        let later = strip(&scene(0.3, &[], &TINT));
        assert_ne!(g, later);
        // Nothing is left to draw once the scan is done.
        assert!(strip(&Scene { f: 1.0, ..s }).is_empty());
    }

    #[test]
    fn timer_counts_minutes_and_seconds() {
        assert_eq!(clock_digits(0.0), [0, 0, 0, 0]);
        assert_eq!(clock_digits(75.9), [0, 1, 1, 5]);
        assert_eq!(clock_digits(9999.0), [9, 9, 3, 9]);
        assert_eq!(lit_segments(1), 2);
        assert_eq!(lit_segments(8), 7);
        // Digit 7 shows exactly three segments and 4 four.
        assert_eq!((lit_segments(7), lit_segments(4)), (3, 4));
    }

    #[test]
    fn timer_lights_the_digits_and_the_progress() {
        let s = Scene {
            t: 75.0,
            done: 0.5,
            ..scene(75.0, &[], &TINT)
        };
        let g = timer(&s, (0.0, 0.3, 1.0, 0.7), (800.0, 600.0), false);
        let lit = g.iter().filter(|g| g.alpha > 0.5).count();
        // "01:15": segments of 0, 1, 1, 5 plus two colon dots (75.0 is at a fresh second) and
        // the progress fill.
        assert_eq!(lit, (6 + 2 + 2 + 5 + 2 + 1) as usize);
        // No room, no timer.
        assert!(timer(&s, (0.0, 0.95, 1.0, 0.05), (800.0, 600.0), false).is_empty());
        // With a halo only the lit parts glow.
        let h = timer(&s, (0.0, 0.3, 1.0, 0.7), (800.0, 600.0), true);
        assert_eq!(h.iter().filter(|g| g.blur > 0.0).count(), lit);
        // A blinking colon is dark in the second half of a second.
        let off = timer(&Scene { t: 75.8, ..s }, (0.0, 0.3, 1.0, 0.7), (800.0, 600.0), false);
        assert_eq!(off.iter().filter(|g| g.alpha > 0.5).count(), lit - 2);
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
        let n = 2000;
        let t0 = Instant::now();
        let mut count = 0;
        for k in 0..n {
            let s = Scene { t: k as f32 * 0.016, ..s };
            count += strip(&s).len() + timer(&s, (0.0, 0.3, 1.0, 0.7), (380.0, 680.0), true).len();
        }
        println!(
            "strip + timer: {:.4} ms a frame, {} quads",
            t0.elapsed().as_secs_f64() * 1000.0 / n as f64,
            count / n
        );
    }
}
