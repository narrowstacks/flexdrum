//! The live scan's richer effects: pure functions of time and the arriving rows that place soft
//! glows, which the viewer paints as blurred GPU shadows. Deterministic, so a frozen time is a
//! still picture and the motion can be tested.
//!
//! Positions are in scanner space: `u` runs along the scan line (0..1), `y` is a fraction of the
//! scan, growing in the direction the scan advances.

use std::f32::consts::TAU;

/// How a glow's own rectangle is filled; its blurred halo always has its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Flat,
    /// Solid at the scan line's side (its start), fading out in the direction of the scan.
    FadeAhead,
    /// Solid at its end, fading out back toward rows already scanned.
    FadeBack,
    /// Only the halo. GPUI cuts a drop shadow out under its element, so a halo-only glow keeps
    /// its rectangle thin and grows by `spread` instead.
    Halo,
}

/// A soft rectangle of light in scanner space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glow {
    pub u: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Halo blur radius and spread, in points.
    pub blur: f32,
    pub spread: f32,
    pub color: [f32; 3],
    pub alpha: f32,
    pub fill: Fill,
}

/// A band of rows arriving on screen: when (seconds since the scan began), where the line was
/// and how far it jumped (fraction of the scan).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burst {
    pub t: f32,
    pub at: f32,
    pub jump: f32,
}

/// Bursts older than this have no sparks left.
pub const BURST_LIFE: f32 = 1.6;
/// Most sparks drawn at once.
pub const MAX_SPARKS: usize = 420;

fn hash(a: u32, b: u32, c: u32) -> u32 {
    super::live::hash(a, b, c)
}

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// The newest row's color at `u`, or `fallback` before any row is developed.
pub fn tint_at(tint: &[[f32; 3]], u: f32, fallback: [f32; 3]) -> [f32; 3] {
    if tint.is_empty() {
        return fallback;
    }
    let i = ((u.clamp(0.0, 1.0) * tint.len() as f32) as usize).min(tint.len() - 1);
    tint[i]
}

/// A color pushed to full brightness, keeping its hue (dark film still glows).
pub fn vivid(c: [f32; 3]) -> [f32; 3] {
    let m = c[0].max(c[1]).max(c[2]).max(0.15);
    c.map(|v| (v / m).min(1.0))
}

/// A glow color for a scanned color: its hue at full brightness, leaning toward the accent as
/// it grays out, so neutral scans still glow in color rather than white.
pub fn glow_color(c: [f32; 3], accent: [f32; 3]) -> [f32; 3] {
    let v = vivid(c);
    let sat = 1.0 - v[0].min(v[1]).min(v[2]);
    let k = ((0.4 - sat) / 0.4).clamp(0.0, 1.0) * 0.8;
    mix(v, vivid(accent), k)
}

/// `c` lifted toward white by `k` (0..1).
pub fn whiten(c: [f32; 3], k: f32) -> [f32; 3] {
    c.map(|v| v + (1.0 - v) * k.clamp(0.0, 1.0))
}

fn mix(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k)
}

/// Hue turned by `deg` degrees, saturation and brightness kept.
pub fn hue_turn(c: [f32; 3], deg: f32) -> [f32; 3] {
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let d = max - min;
    if d <= 1e-6 {
        return c;
    }
    let h = if max == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    let h = (h + deg / 60.0).rem_euclid(6.0);
    let x = d * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (d, x, 0.0),
        1 => (x, d, 0.0),
        2 => (0.0, d, x),
        3 => (0.0, x, d),
        4 => (x, 0.0, d),
        _ => (d, 0.0, x),
    };
    [r + min, g + min, b + min]
}

/// The mean of the newest row's colors.
pub fn average(tint: &[[f32; 3]]) -> Option<[f32; 3]> {
    if tint.is_empty() {
        return None;
    }
    let n = tint.len() as f32;
    Some([0, 1, 2].map(|c| tint.iter().map(|p| p[c]).sum::<f32>() / n))
}

/// Distance between two places on the line, wrapping around its ends.
fn wrapped(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(1.0);
    d.min(1.0 - d)
}

/// How bright the aurora's curtain is at `u` (0..1): three folds of light sliding along the
/// line at their own speeds over a faint veil.
pub fn curtain(u: f32, t: f32) -> f32 {
    let mut e = 0.12;
    for j in 0..3u32 {
        let h = hash(j, 0xF0, 0x1D);
        let speed = (0.025 + 0.05 * unit(hash(h, 1, 0))) * if j % 2 == 0 { 1.0 } else { -1.0 };
        let center = unit(h) + speed * t;
        let width = 0.1 + 0.12 * unit(hash(h, 2, 0));
        let amp = 0.6
            + 0.4
                * (t * (0.4 + 0.3 * unit(hash(h, 3, 0))) + TAU * unit(h))
                    .sin()
                    .abs();
        e += amp * (-(wrapped(u, center) / width).powi(2)).exp();
    }
    e.min(1.0)
}

/// Highest the hem rises, in points.
pub const HEM_MAX: f32 = 16.0;

/// How high the curtain's hem rises at `u`, in points (0..HEM_MAX): a slow swell with a quicker
/// ripple running along it.
pub fn hem(u: f32, t: f32) -> f32 {
    4.0 + 4.0 * (1.0 + (TAU * (u * 2.3 + t * 0.15)).sin()) + 4.0 * (TAU * (u * 5.1 - t * 0.4)).sin()
}

/// Aurora: a curtain of light rays rising from the scan line into the rows still to come.
/// Bright folds slide along it, its hem ripples, each ray flickers on its own, and every band of
/// rows that lands sends a pulse of light rolling out ahead. The rays take the arriving rows'
/// colors at their base and shift hue toward their tips.
///
/// `f` is where the line is, `along` and `down` the scan's size in points along and across the
/// line, `boost` 0..1 (just after rows arrive).
#[allow(clippy::too_many_arguments)]
pub fn aurora(
    t: f32,
    boost: f32,
    bursts: &[Burst],
    f: f32,
    along: f32,
    down: f32,
    tint: &[[f32; 3]],
    accent: [f32; 3],
) -> Vec<Glow> {
    const RAYS: u32 = 64;
    const BASE: u32 = 8;
    let room = 1.0 - f;
    if room <= 0.0 || along <= 0.0 || down <= 0.0 {
        return Vec::new();
    }
    let boost = boost.clamp(0.0, 1.0);
    let reach = (down * 0.55).min(420.0);
    let (pt_u, pt_y) = (1.0 / along, 1.0 / down);
    let mut out = Vec::with_capacity((3 * RAYS + BASE + 8) as usize);

    // A broad glow hugging the line, in the colors of the rows under it.
    for k in 0..BASE {
        let u = (k as f32 + 0.5) / BASE as f32;
        let half = 0.5 / BASE as f32;
        out.push(Glow {
            u: u - half * 0.8,
            y: f + 6.0 * pt_y,
            w: half * 1.6,
            h: pt_y,
            blur: 44.0,
            spread: 16.0,
            color: glow_color(tint_at(tint, u, accent), accent),
            alpha: (0.35 + 0.35 * boost) * (0.5 + 0.5 * curtain(u, t)),
            fill: Fill::Halo,
        });
    }

    // Pulses rolling out ahead as rows land.
    let avg = glow_color(average(tint).unwrap_or(accent), accent);
    for b in bursts.iter().rev().take(6) {
        let age = t - b.t;
        const LIFE: f32 = 1.1;
        if !(0.0..LIFE).contains(&age) {
            continue;
        }
        let d = 12.0 + age * 340.0;
        if d > reach || d * pt_y > room {
            continue;
        }
        let strength = (b.jump * 60.0 + 0.35).min(1.0);
        out.push(Glow {
            u: 0.0,
            y: f + d * pt_y,
            w: 1.0,
            h: pt_y,
            blur: 16.0 + 30.0 * age,
            spread: 3.0,
            color: whiten(hue_turn(avg, 35.0 * age), 0.3),
            alpha: (1.0 - age / LIFE).powi(2) * 0.45 * strength,
            fill: Fill::Halo,
        });
    }

    // The rays.
    let ray_w = along / RAYS as f32;
    for i in 0..RAYS {
        let h = hash(i, 0xA0, 0x7A);
        let (r1, r2, r3, r4) = (
            unit(h),
            unit(hash(h, 1, 0)),
            unit(hash(h, 2, 0)),
            unit(hash(h, 3, 0)),
        );
        let u = (i as f32 + 0.5 + 0.8 * (r1 - 0.5)) / RAYS as f32
            + 0.012 * (t * (0.25 + 0.3 * r2) + TAU * r3).sin();
        let env = curtain(u, t);
        let ripple = 0.5 + 0.5 * (TAU * (u * 9.0 - t * 0.8)).sin();
        let flicker = 0.5 + 0.5 * (t * (3.0 + 4.0 * r4) + TAU * r2).sin();
        let bright = (env * (0.5 + 0.35 * ripple + 0.15 * flicker) * (0.75 + 0.5 * boost)).min(1.0);
        if bright < 0.08 {
            continue;
        }
        let len =
            (reach * (0.2 + 0.8 * env) * (0.8 + 0.4 * r3) * (1.0 + 0.35 * boost)).min(room * down);
        if len < 8.0 {
            continue;
        }
        // The rippling hem sits behind the scan line, where the clip hides it: its peaks and
        // troughs never show, only the slight shimmer it gives the cores' fade.
        let behind = (HEM_MAX - hem(u, t)) * pt_y;
        let base = glow_color(tint_at(tint, u, accent), accent);
        // Tips lean around the color wheel and toward the accent, like an aurora's red tops.
        let tip = mix(hue_turn(base, 55.0 + 40.0 * r1), accent, 0.25);
        let spread = ray_w * (0.6 + 0.5 * r4);
        // The halos start at the line itself so no dark gap opens under it.
        let halo = |from: f32, to: f32, color: [f32; 3], alpha: f32, blur: f32| Glow {
            u: u - pt_u / 2.0,
            y: f + (from * len + spread) * pt_y,
            w: pt_u,
            h: ((to - from) * len - 2.0 * spread).max(0.0) * pt_y,
            blur,
            spread,
            color,
            alpha,
            fill: Fill::Halo,
        };
        out.push(halo(0.0, 0.55, base, bright * 0.75, ray_w * 2.0 + 10.0));
        out.push(halo(0.3, 1.0, tip, bright * 0.45, ray_w * 3.0 + 16.0));
        out.push(Glow {
            u: u - 0.75 * pt_u,
            y: f - behind,
            w: 1.5 * pt_u,
            h: len * 0.8 * pt_y + behind,
            blur: 0.0,
            spread: 0.0,
            color: whiten(base, 0.45),
            alpha: bright * 0.65,
            fill: Fill::FadeAhead,
        });
    }
    out
}

/// One spark's place at age `a` seconds, or None once it has burned out. `seed` picks its
/// launch; `at` is where the line was at its birth and `power` speeds it up.
fn spark(
    seed: u32,
    a: f32,
    at: f32,
    power: f32,
    along: f32,
    down: f32,
) -> Option<(f32, f32, f32, f32, f32)> {
    let h = hash(seed, 0x5A, 0xC3);
    let life = 0.45 + 0.85 * unit(hash(h, 1, 1));
    if !(0.0..life).contains(&a) {
        return None;
    }
    let u0 = unit(h);
    // Thrown ahead of the line, slowing down; drifting sideways with a little wobble.
    let v0 = (70.0 + 190.0 * unit(hash(h, 2, 2))) * power;
    let k = 2.4;
    let ahead = v0 * (1.0 - (-k * a).exp()) / k;
    let vx = (unit(hash(h, 3, 3)) - 0.5) * 90.0;
    let wobble = 5.0 * (a * (7.0 + 6.0 * unit(hash(h, 4, 4))) + TAU * unit(hash(h, 5, 5))).sin();
    let u = u0 + (vx * a + wobble) / along;
    let y = at + ahead / down;
    let size = 1.4 + 2.4 * unit(hash(h, 6, 6));
    Some((u, y, size, a / life, u0))
}

/// Embers: sparks thrown off the scan line, a burst for each band of rows that lands and a
/// steady trickle between, starting white-hot and cooling to the color of the row they left.
pub fn embers(
    t: f32,
    bursts: &[Burst],
    f: f32,
    along: f32,
    down: f32,
    tint: &[[f32; 3]],
    accent: [f32; 3],
) -> Vec<Glow> {
    if along <= 0.0 || down <= 0.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut push = |s: Option<(f32, f32, f32, f32, f32)>, age: f32| {
        let Some((u, y, size, life, u0)) = s else {
            return;
        };
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&y) {
            return;
        }
        let heat = (-age / 0.12).exp();
        let color = whiten(glow_color(tint_at(tint, u0, accent), accent), 0.85 * heat);
        let alpha = (1.0 - life).powf(1.4) * 0.95;
        out.push(Glow {
            u: u - size / 2.0 / along,
            y: y - size / 2.0 / down,
            w: size / along,
            h: size / down,
            blur: size * 2.5 + 3.0,
            spread: 0.0,
            color,
            alpha,
            fill: Fill::Flat,
        });
    };
    // Newest bursts first, so the cap trims the oldest sparks.
    for (bi, b) in bursts.iter().enumerate().rev() {
        let age = t - b.t;
        if !(0.0..BURST_LIFE).contains(&age) {
            continue;
        }
        // More sparks, thrown harder, for a bigger jump of the line.
        let jump = (b.jump * 40.0).clamp(0.3, 1.0);
        let n = (10.0 + 26.0 * jump) as u32;
        for j in 0..n {
            let seed = hash(bi as u32, j, b.t.to_bits());
            push(spark(seed, age, b.at, 1.0 + 0.6 * jump, along, down), age);
        }
    }
    // The trickle: one spark per slot, born at the line's current place.
    const SLOT: f32 = 1.0 / 30.0;
    let now = (t / SLOT).floor() as i64;
    for k in 0..(BURST_LIFE / SLOT) as i64 {
        let slot = now - k;
        if slot < 0 {
            break;
        }
        let age = t - slot as f32 * SLOT;
        push(
            spark(hash(slot as u32, 0x77, 0x11), age, f, 0.7, along, down),
            age,
        );
    }
    out.truncate(MAX_SPARKS);
    out
}

/// The reactive scan line: `n` segments along it, each glowing with the color of the row
/// beneath it, brighter where a read head sweeps by and when rows land. (u0, u1, color, alpha).
pub fn line_segments(
    t: f32,
    boost: f32,
    n: usize,
    tint: &[[f32; 3]],
    accent: [f32; 3],
) -> Vec<(f32, f32, [f32; 3], f32)> {
    let head = 0.5 + 0.47 * (t * 1.35).sin();
    (0..n)
        .map(|s| {
            let (u0, u1) = (s as f32 / n as f32, (s + 1) as f32 / n as f32);
            let mid = (u0 + u1) / 2.0;
            let near = (-((mid - head) / 0.07).powi(2)).exp();
            let color = whiten(
                mix(glow_color(tint_at(tint, mid, accent), accent), accent, 0.3),
                0.5 * near,
            );
            let alpha = (0.32 + 0.4 * boost + 0.55 * near).min(1.0);
            (u0, u1, color, alpha)
        })
        .collect()
}

/// Seconds a ridge takes to roll out and fade.
pub const RIDGE_LIFE: f32 = 5.2;

/// One ridge. They are drawn from the scan line outward, so a near one hides those behind it.
pub struct Ridge {
    /// Where the crest is at evenly spaced places along the line (fraction of the scan).
    pub crest: Vec<f32>,
    pub colors: Vec<[f32; 3]>,
    pub body: [f32; 3],
    pub alpha: f32,
    pub width: f32,
}

/// Ridgelines: every 0.26 s the newest row leaves the scan line as a curve, high where the row
/// is bright. The scan line is the horizon: the curves roll out from it, growing and spreading
/// apart as they come closer, like flying over hills.
pub fn ridgelines(
    t: f32,
    boost: f32,
    history: &[(f32, Vec<[f32; 3]>)],
    f: f32,
    down: f32,
    accent: [f32; 3],
) -> Vec<Ridge> {
    const SLOT: f32 = 0.26;
    const POINTS: usize = 60;
    let Some(first) = history.first() else {
        return Vec::new();
    };
    if down <= 0.0 {
        return Vec::new();
    }
    let reach = (down * 0.75).min(480.0);
    // The row as it was at a moment, eased from one band to the next.
    let row = |at: f32| -> Vec<[f32; 3]> {
        let i = history.partition_point(|(b, _)| *b <= at);
        let new = &history[i.saturating_sub(1)];
        let old = &history[i.saturating_sub(2)];
        let k = ((at - new.0) / 0.35).clamp(0.0, 1.0);
        (0..=POINTS)
            .map(|p| {
                // Averaged over its neighbors, so grain and dust do not make spikes.
                let u = p as f32 / POINTS as f32;
                let mut c = [0.0; 3];
                for (j, w) in [(-2.0, 0.1), (-1.0, 0.2), (0.0, 0.4), (1.0, 0.2), (2.0, 0.1)] {
                    let v = u + j / 80.0;
                    let m = mix(tint_at(&old.1, v, accent), tint_at(&new.1, v, accent), k);
                    for q in 0..3 {
                        c[q] += w * m[q];
                    }
                }
                c
            })
            .collect()
    };
    let now = (t / SLOT).floor() as i64;
    let mut out = Vec::new();
    for s in now - (RIDGE_LIFE / SLOT) as i64..=now {
        let born = s as f32 * SLOT;
        let age = t - born;
        if born < first.0 || !(0.0..RIDGE_LIFE).contains(&age) {
            continue;
        }
        let life = age / RIDGE_LIFE;
        // Slow at the horizon, faster as it comes closer.
        let far = 0.35 * life + 0.65 * life.powf(1.9);
        let amp = (14.0 + 92.0 * far) * (age / 0.9).min(1.0) * (1.0 + 0.1 * boost * (1.0 - life));
        let colors = row(born);
        let luma = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
        let (lo, hi) = colors
            .iter()
            .map(|&c| luma(c))
            .fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        // Flat rows stay low hills; contrast is stretched up to a limit.
        let gain = 1.0 / (hi - lo).max(0.25);
        let crest = colors
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let u = i as f32 / POINTS as f32;
                let sway = 0.05 * (TAU * (u * 2.0 + t * 0.12 + s as f32 * 0.07)).sin();
                let edge = (u.min(1.0 - u) / 0.08).min(1.0);
                let h = ((luma(c) - lo) * gain + 0.06 + sway) * (0.8 + 0.2 * edge);
                f + (far * reach + amp * 0.35 - h * amp) / down
            })
            .collect();
        let fade = ((1.0 - life) / 0.45).min(1.0) * (age / 0.5).min(1.0);
        out.push(Ridge {
            crest,
            body: glow_color(average(&colors).unwrap_or(accent), accent),
            colors: colors
                .iter()
                .map(|&c| {
                    let l = ((luma(c) - lo) * gain).clamp(0.0, 1.0);
                    let g = mix(vivid(c), vivid(accent), 0.15);
                    whiten(g.map(|v| v * (0.55 + 0.45 * l)), 0.25 * l * (1.0 - life))
                })
                .collect(),
            alpha: fade,
            width: 0.9 + 1.5 * far,
        });
    }
    out.reverse();
    out
}

/// Strength of the glow behind the line, on the rows just developed (0..1).
pub fn develop_flash(boost: f32) -> f32 {
    0.05 + 0.15 * boost.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AMBER: [f32; 3] = [1.0, 0.7, 0.2];

    #[test]
    fn aurora_rises_ahead_of_the_line_and_moves() {
        let tint = vec![[0.2, 0.9, 0.4]; 80];
        let at = |t: f32, boost: f32, bursts: &[Burst]| {
            aurora(t, boost, bursts, 0.3, 800.0, 600.0, &tint, AMBER)
        };
        let a = at(1.0, 0.0, &[]);
        assert!(a.len() > 100, "{}", a.len());
        assert_ne!(a, at(1.5, 0.0, &[]));
        for g in &a {
            // Only the ray cores reach back behind the line (the hem, clipped away).
            let reach_back = if g.fill == Fill::FadeAhead {
                HEM_MAX / 600.0
            } else {
                0.0
            };
            assert!(g.y >= 0.3 - reach_back - 1e-6, "behind the line: {g:?}");
            assert!(g.h >= 0.0 && g.y + g.h <= 1.0 + 1e-6);
            assert!((0.0..=1.0).contains(&g.alpha));
        }
        // Arriving rows make the curtain brighter and send out a pulse.
        let sum = |v: &[Glow]| v.iter().map(|g| g.alpha).sum::<f32>();
        let burst = Burst {
            t: 0.9,
            at: 0.3,
            jump: 0.02,
        };
        let c = at(1.0, 1.0, &[burst]);
        assert!(sum(&c) > sum(&a) * 1.2);
        assert!(c.iter().any(|g| g.w == 1.0 && g.y > 0.3 + 0.03));
        // Nothing to draw once the scan is complete.
        assert!(aurora(1.0, 0.0, &[], 1.0, 800.0, 600.0, &tint, AMBER).is_empty());
    }

    #[test]
    fn curtain_folds_slide_along_the_line() {
        let row = |t: f32| {
            (0..100)
                .map(|i| curtain(i as f32 / 100.0, t))
                .collect::<Vec<_>>()
        };
        let (a, b) = (row(0.0), row(4.0));
        assert!(a.iter().all(|v| (0.0..=1.0).contains(v)));
        let peak = |v: &[f32]| {
            v.iter()
                .enumerate()
                .max_by(|x, y| x.1.total_cmp(y.1))
                .unwrap()
                .0
        };
        assert_ne!(peak(&a), peak(&b));
        // Bright folds and dim gaps.
        let (lo, hi) = a
            .iter()
            .fold((1.0f32, 0.0f32), |(l, h), &v| (l.min(v), h.max(v)));
        assert!(hi - lo > 0.4, "{lo} {hi}");
        for i in 0..50 {
            let h = hem(i as f32 / 50.0, i as f32 * 0.1);
            assert!((0.0..=HEM_MAX).contains(&h));
        }
    }

    #[test]
    fn gray_scans_glow_in_the_accent_and_colorful_ones_in_their_own_hue() {
        let gray = glow_color([0.5, 0.5, 0.5], AMBER);
        assert!(gray[0] > gray[2] + 0.4, "{gray:?}");
        let blue = glow_color([0.1, 0.2, 0.8], AMBER);
        assert!(blue[2] > blue[0], "{blue:?}");
    }

    #[test]
    fn hue_turn_goes_around_the_wheel() {
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        assert!(close(hue_turn([1.0, 0.0, 0.0], 120.0), [0.0, 1.0, 0.0]));
        assert!(close(hue_turn([0.0, 1.0, 0.0], 120.0), [0.0, 0.0, 1.0]));
        assert!(close(hue_turn([0.5, 0.5, 0.5], 90.0), [0.5, 0.5, 0.5]));
        assert!(close(hue_turn([0.2, 0.9, 0.4], 360.0), [0.2, 0.9, 0.4]));
    }

    #[test]
    fn embers_burst_when_rows_land_and_cool_down() {
        let quiet = embers(2.0, &[], 0.4, 800.0, 600.0, &[], AMBER);
        let burst = Burst {
            t: 1.95,
            at: 0.4,
            jump: 0.05,
        };
        let loud = embers(2.0, &[burst], 0.4, 800.0, 600.0, &[], AMBER);
        assert!(
            loud.len() > quiet.len() + 20,
            "{} vs {}",
            loud.len(),
            quiet.len()
        );
        assert!(loud.len() <= MAX_SPARKS);
        for g in &loud {
            assert!((0.0..=1.0).contains(&g.alpha));
        }
        // Sparks fly ahead of the line, never behind it.
        assert!(loud.iter().all(|g| g.y + g.h >= 0.4 - 0.01));
        // Old bursts are spent.
        let later = embers(2.0 + BURST_LIFE, &[burst], 0.4, 800.0, 600.0, &[], AMBER);
        assert!(later.len() < loud.len());
        // Deterministic.
        assert_eq!(loud, embers(2.0, &[burst], 0.4, 800.0, 600.0, &[], AMBER));
    }

    #[test]
    fn a_new_spark_is_whiter_than_an_old_one() {
        let born = spark(9, 0.01, 0.5, 1.0, 800.0, 600.0).unwrap();
        let old = spark(9, 0.3, 0.5, 1.0, 800.0, 600.0).unwrap();
        assert!(old.1 > born.1, "it travels ahead");
        let tint = [[0.1, 0.2, 0.9]];
        let hot = whiten(
            vivid(tint_at(&tint, 0.0, AMBER)),
            0.85 * (-0.01f32 / 0.12).exp(),
        );
        let cool = whiten(
            vivid(tint_at(&tint, 0.0, AMBER)),
            0.85 * (-0.3f32 / 0.12).exp(),
        );
        assert!(hot[0] > cool[0]);
    }

    #[test]
    fn the_line_is_brighter_under_the_read_head_and_when_rows_land() {
        let calm = line_segments(0.0, 0.0, 24, &[], AMBER);
        assert_eq!(calm.len(), 24);
        assert_eq!(calm[0].0, 0.0);
        assert_eq!(calm[23].1, 1.0);
        // At t = 0 the head sits in the middle.
        assert!(calm[12].3 > calm[0].3);
        let busy = line_segments(0.0, 1.0, 24, &[], AMBER);
        assert!(busy[0].3 > calm[0].3);
        assert!(develop_flash(1.0) > develop_flash(0.0));
    }
}
