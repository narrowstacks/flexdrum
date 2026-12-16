//! White balance as a temperature (kelvin) and a tint, for the Print and Flat engines: another
//! way to read and set their per-channel balance, the way raw converters show it.
//!
//! A temperature is the color of the light the picture was taken in, as the film saw it. The
//! film's own balance, [`REFERENCE_KELVIN`] (daylight), is neutral. Setting a lower temperature
//! says the light was warmer (tungsten is about 3200 K), so the picture is made cooler to
//! correct it; a higher one makes it warmer. The tint is the distance of the light from the
//! blackbody locus: a positive tint says the light was green (fluorescent tubes) and adds
//! magenta, a negative one adds green.
//!
//! The correction is the ratio of the reference light to the given light in linear sRGB, one
//! gain per channel (a von Kries adaptation in the engines' own RGB, as the balance already
//! works). Green keeps its gain, so the balance's third degree of freedom (how bright green is)
//! stays where the fit or the user put it. The engines turn gains into their own balance units:
//! see `NegativeParams::balance_log_gains` and `SlideParams::balance_log_gains`.
//!
//! The fits already balance each channel's range, so a fitted picture reads about
//! [`REFERENCE_KELVIN`] whatever the light was: the numbers are a correction from the fit, not a
//! measurement of the scene.

use crate::cie;

/// The temperature that leaves the fit's balance as it is: daylight, which color films are made
/// for.
pub const REFERENCE_KELVIN: f32 = 5500.0;

/// The temperature range of the slider, in kelvin.
pub const KELVIN_RANGE: (f32, f32) = (2500.0, 12000.0);

/// The tint range of the slider.
pub const TINT_RANGE: (f32, f32) = (-100.0, 100.0);

/// Tint units per unit of Duv (distance from the blackbody locus in CIE 1960 uv): 100 is a
/// Duv of about 0.033, a strong fluorescent cast.
const TINT_PER_DUV: f64 = 3000.0;

/// A white balance as temperature and tint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TempTint {
    pub kelvin: f32,
    pub tint: f32,
}

impl TempTint {
    /// The fit's own balance.
    pub const NEUTRAL: TempTint = TempTint {
        kelvin: REFERENCE_KELVIN,
        tint: 0.0,
    };
}

/// Linear sRGB of a light, Y = 1.
fn light_rgb(kelvin: f64, tint: f64) -> [f64; 3] {
    cie::xyz_to_linear_srgb(cie::uv_to_xyz(cie::light_uv(kelvin, tint / TINT_PER_DUV)))
}

/// Red and blue correction for a light, as log2 gains relative to green, in f64.
fn ratios(kelvin: f64, tint: f64) -> [f64; 2] {
    let reference = light_rgb(f64::from(REFERENCE_KELVIN), 0.0);
    let light = light_rgb(kelvin, tint);
    let gain = |c: usize| (reference[c] / light[c].max(1e-9)).max(1e-9);
    let g = gain(1);
    [(gain(0) / g).log2(), (gain(2) / g).log2()]
}

/// The correction for `wb`: a log2 gain per channel, green 0.
pub fn log_gains(wb: TempTint) -> [f32; 3] {
    let [r, b] = ratios(f64::from(wb.kelvin), f64::from(wb.tint));
    [r as f32, 0.0, b as f32]
}

/// The temperature and tint whose correction is closest to `gains` (log2 per channel; only red
/// and blue against green count), kept within [`KELVIN_RANGE`] and [`TINT_RANGE`].
pub fn from_log_gains(gains: [f32; 3]) -> TempTint {
    let target = [
        f64::from(gains[0] - gains[1]),
        f64::from(gains[2] - gains[1]),
    ];
    // Newton's method in mireds (where equal steps look about equally strong) and tint, free
    // within the locus approximation's range; the result is kept within the sliders' ranges
    // after, so a correction past them stops at their ends.
    let (lo, hi) = (1e6 / 15000.0, 1e6 / 1000.0);
    let (tlo, thi) = (
        -4.0 * f64::from(TINT_RANGE.1),
        4.0 * f64::from(TINT_RANGE.1),
    );
    let f = |m: f64, t: f64| {
        let r = ratios(1e6 / m, t);
        [r[0] - target[0], r[1] - target[1]]
    };
    let size = |e: [f64; 2]| e[0].abs().max(e[1].abs());
    // Started from the best of a coarse grid over the sliders' ranges: from far away the
    // iteration can walk off to the locus's warm or cool end.
    let (mut m, mut t, mut e) = (1e6 / f64::from(REFERENCE_KELVIN), 0.0, [f64::MAX; 2]);
    let (glo, ghi) = (
        1e6 / f64::from(KELVIN_RANGE.1),
        1e6 / f64::from(KELVIN_RANGE.0),
    );
    for i in 0..=16 {
        let gm = glo + (ghi - glo) * f64::from(i) / 16.0;
        for k in -8..=8 {
            let gt = f64::from(TINT_RANGE.1) * f64::from(k) / 8.0;
            let ge = f(gm, gt);
            if size(ge) < size(e) {
                (m, t, e) = (gm, gt, ge);
            }
        }
    }
    for _ in 0..60 {
        if size(e) < 1e-10 {
            break;
        }
        let (hm, ht) = (1e-3, 1e-3);
        let em = f(m + hm, t);
        let et = f(m, t + ht);
        let j = [
            [(em[0] - e[0]) / hm, (et[0] - e[0]) / ht],
            [(em[1] - e[1]) / hm, (et[1] - e[1]) / ht],
        ];
        let det = j[0][0] * j[1][1] - j[0][1] * j[1][0];
        if det.abs() < 1e-15 {
            break;
        }
        let dm = (j[1][1] * e[0] - j[0][1] * e[1]) / det;
        let dt = (j[0][0] * e[1] - j[1][0] * e[0]) / det;
        // Damped: the step is halved until it brings the correction closer.
        let mut step = 1.0;
        let next = loop {
            let nm = (m - step * dm).clamp(lo, hi);
            let nt = (t - step * dt).clamp(tlo, thi);
            let ne = f(nm, nt);
            if size(ne) < size(e) || step < 1e-4 {
                break (nm, nt, ne);
            }
            step /= 2.0;
        };
        if (next.0, next.1) == (m, t) {
            break;
        }
        (m, t, e) = next;
    }
    // Rounded past what the stored balance can tell apart (its f32 rounding moves the reading
    // by about 0.001 K at the warm end), so a value set reads back as it was set.
    let kelvin = (1e6 / m).clamp(f64::from(KELVIN_RANGE.0), f64::from(KELVIN_RANGE.1));
    TempTint {
        kelvin: ((kelvin * 100.0).round() / 100.0) as f32,
        tint: ((t.clamp(f64::from(TINT_RANGE.0), f64::from(TINT_RANGE.1)) * 1000.0).round()
            / 1000.0) as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reference_light_needs_no_correction() {
        let g = log_gains(TempTint::NEUTRAL);
        assert!(g.iter().all(|v| v.abs() < 1e-6), "{g:?}");
        let back = from_log_gains([0.0; 3]);
        assert!((back.kelvin - REFERENCE_KELVIN).abs() < 0.01, "{back:?}");
        assert!(back.tint.abs() < 1e-4, "{back:?}");
    }

    #[test]
    fn warm_light_is_corrected_toward_blue_and_green_light_toward_magenta() {
        // Tungsten: less red, more blue.
        let [r, _, b] = log_gains(TempTint {
            kelvin: 3200.0,
            tint: 0.0,
        });
        assert!(r < -0.5 && b > 1.0, "{r} {b}");
        // Shade (cool light): more red, less blue.
        let [r, _, b] = log_gains(TempTint {
            kelvin: 8000.0,
            tint: 0.0,
        });
        assert!(r > 0.2 && b < -0.3, "{r} {b}");
        // A positive tint (green light) lifts red and blue against green: magenta.
        let [r, _, b] = log_gains(TempTint {
            kelvin: REFERENCE_KELVIN,
            tint: 50.0,
        });
        assert!(r > 0.3 && b > 0.3, "{r} {b}");
    }

    #[test]
    fn gains_turn_back_into_the_same_temperature_and_tint() {
        for kelvin in [2500.0, 3200.0, 4300.0, 5500.0, 6500.0, 9000.0, 12000.0] {
            for tint in [-100.0, -30.0, 0.0, 12.0, 100.0] {
                let wb = TempTint { kelvin, tint };
                let back = from_log_gains(log_gains(wb));
                assert!(
                    (back.kelvin - kelvin).abs() < 0.05 && (back.tint - tint).abs() < 1e-3,
                    "{wb:?} came back as {back:?}"
                );
            }
        }
    }

    #[test]
    fn green_and_overall_level_do_not_count() {
        let wb = TempTint {
            kelvin: 4000.0,
            tint: -20.0,
        };
        let g = log_gains(wb).map(|v| v + 0.4);
        let back = from_log_gains(g);
        assert!((back.kelvin - 4000.0).abs() < 0.05, "{back:?}");
        assert!((back.tint + 20.0).abs() < 1e-3, "{back:?}");
    }

    #[test]
    fn corrections_past_the_range_stop_at_its_ends() {
        let back = from_log_gains([-6.0, 0.0, 9.0]);
        assert_eq!(back.kelvin, KELVIN_RANGE.0);
    }
}
