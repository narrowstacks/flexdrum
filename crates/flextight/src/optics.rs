//! Resolution and motor-position math for the 848 (docs/re/scan-flow.md §5,
//! docs/re/scanner-lifecycle.md §3.5).

use crate::model::{Model, f848};
use crate::pages::FocusPoint;

/// dpi at which the whole 7992-pixel line spans `width_cm` (`TakeOneDpi` 0x3995d6).
pub fn take_one_dpi(width_cm: f32) -> f32 {
    (f848::CCD_PIXELS as f32 * 2.54 / width_cm).round()
}

/// Resolution at take 1 of a `width_cm` wide frame on `model`, within what its lens can do.
pub fn native_dpi(model: Model, width_cm: f32) -> f32 {
    (model.ccd().pixels as f32 * 2.54 / clamp_field_width(model, width_cm)).round()
}

/// Narrowest field the optics can zoom to (`MinimalWidth`): 2.537 cm on the 848, 8000 dpi.
pub fn min_field_width_cm(model: Model) -> f32 {
    model.ccd().pixels as f32 * 2.54 / (model.max_dpi() + 0.4)
}

/// Widest field: 21.38 cm on the 848, 950 dpi.
pub fn max_field_width_cm(model: Model) -> f32 {
    model.ccd().pixels as f32 * 2.54 / (model.min_dpi() - 0.4)
}

/// Field width clamped to what the lens can do.
pub fn clamp_field_width(model: Model, width_cm: f32) -> f32 {
    width_cm.clamp(min_field_width_cm(model), max_field_width_cm(model))
}

/// Coarsest take whose resolution still reaches `target_dpi / limit` (`FindTakeValue` 0x3940bc).
/// `limit` is the allowed upsampling (1.0 = never upsample).
pub fn choose_take(takes: &[u8], take_one_dpi: f32, target_dpi: f32, limit: f32) -> u8 {
    takes
        .iter()
        .rev()
        .copied()
        .find(|&t| take_one_dpi / f32::from(t) >= target_dpi / limit - 0.5)
        .unwrap_or(1)
}

/// The four fitted constants of the zoom/focus model (`CalcOpticalConstants` 0x395802).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpticalConstants(pub [f32; 4]);

/// A scanner's optics: its model, and its factory calibration points in FlexColor's slot order
/// {3, 16, 7, 18}. Everything that plans a scan takes one, so the plan is the model's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    pub model: Model,
    /// (ccd, optic) for slots 3, 16, 7, 18.
    pub points: [(u32, u32); 4],
    /// Optical center pixel at take 1 (CCD page X center, slot 15).
    pub x_center: u32,
    /// Drum position of the first scan line for film (slot 1 value).
    pub drum_start: u32,
    /// The same for the Photo's long 60x180 holder (slot 0 value); others do not use it.
    pub drum_start_long: u32,
}

impl Calibration {
    /// FlexColor's fallback table (`gDefaultMotorPos` rows for the 848). Real units differ.
    pub const DEFAULT: Calibration = Calibration {
        model: Model::F848,
        points: [
            (289000, 980000),
            (458000, 816000),
            (309000, 514000),
            (51000, 203000),
        ],
        x_center: 4000,
        drum_start: 15500,
        drum_start_long: 15500,
    };

    /// What a `model` is planned with until its own calibration is read.
    pub fn for_model(model: Model) -> Calibration {
        // `gDefaultMotorPos`, FlexColor 4.0.3 704dfef8.
        let (points, x_center, drum_start) = match model {
            // Its firmware does not read the carriage positions.
            Model::Photo => ([(0, 0); 4], 4000, 23000),
            Model::Precision => (
                [
                    (242250, 1009850),
                    (460600, 869750),
                    (359350, 589000),
                    (13950, 167800),
                ],
                3000,
                25800,
            ),
            Model::Precision2 | Model::Precision3 => (
                [
                    (299500, 1000000),
                    (466000, 834000),
                    (316000, 530000),
                    (60000, 218000),
                ],
                4000,
                25800,
            ),
            Model::Progression | Model::Progression3 => (
                [
                    (131500, 713624),
                    (302000, 552500),
                    (236400, 375200),
                    (154200, 252600),
                ],
                4000,
                67000,
            ),
            _ => {
                return Calibration {
                    model,
                    ..Calibration::DEFAULT
                };
            }
        };
        Calibration {
            model,
            points,
            x_center,
            drum_start,
            drum_start_long: if model == Model::Photo {
                14000
            } else {
                drum_start
            },
        }
    }

    /// The dpi x 100 the scanner's flash gives with each of the default `points`, for the models
    /// that keep them there (`gDefaultMotorPos`, FlexColor 4.0.3 704dfef8).
    pub(crate) fn flash_dpi(model: Model) -> [u32; 4] {
        match model {
            Model::Precision => [480000, 240000, 120000, 68700],
            Model::Progression | Model::Progression3 => [576000, 280000, 180000, 144000],
            _ => [576000, 280000, 144000, 96000],
        }
    }

    /// Builds from the Focus page (4 entries, written in slot order 3, 16, 7, 18).
    pub fn from_focus_page(points: &[FocusPoint], x_center: u16) -> Option<Calibration> {
        if points.len() != 4 {
            return None;
        }
        let mut c = Calibration::DEFAULT;
        for (i, p) in points.iter().enumerate() {
            c.points[i] = (p.ccd_pos, p.optic_pos);
        }
        if x_center != 0 {
            c.x_center = u32::from(x_center);
        }
        Some(c)
    }

    /// Reproduces `ValidatePositions` (0x391290): every point within 10 % of the default.
    pub fn plausible(&self) -> bool {
        self.points
            .iter()
            .zip(Calibration::for_model(self.model).points.iter())
            .all(|(&(c, o), &(dc, dop))| {
                let ok = |v: u32, d: u32| (i64::from(v) - i64::from(d)).abs() * 10 <= i64::from(d);
                ok(c, dc) && ok(o, dop)
            })
    }

    /// Port of `CalcOpticalConstants`, kept in f32 to match the original's rounding.
    pub fn constants(&self) -> OpticalConstants {
        let [(c0, o0), (c1, o1), (c2, o2), (c3, o3)] =
            self.points.map(|(c, o)| (c as f32, o as f32));
        // Names follow the decompile: p1 = slot 16 (index 1), p0 = slot 3, p2 = slot 7, p3 = slot 18.
        let (f5, f16) = (o1, c1);
        let (f6a, f9a) = (o0, c0);
        let mut f12 = f16 - f9a;
        let f2 = (f5 - f6a) / f12;
        let f3 = f5 * f5;
        let f4 = f5 * f16;
        let mut f14 = (f3 - f6a * f6a) / f12;
        f12 = (f4 - f6a * f9a) / f12;
        let (f6, f9) = (o3, c3);
        let f7 = f16 - f9;
        let f10 = (f5 - f6) / f7;
        let (f8, f11a) = (o2, c2);
        let f13 = f16 - f11a;
        let mut f15 = (f5 - f8) - f2 * f13;
        let f11 = ((f4 - f8 * f11a) - f13 * f12) / f15;
        f15 = ((f3 - f8 * f8) - f14 * f13) / f15;
        f14 -= f2 * f15;
        let f12b = f12 - f2 * f11;
        let f3b =
            (((f4 - f6 * f9) / f7 - f10 * f11) - f12b) / (((f3 - f6 * f6) / f7 - f10 * f15) - f14);
        let f6b = f14 * f3b - f12b;
        let k = 1.0
            / ((((f5 * (f15 - f11 / f3b) - f5 * f5)
                + f16 * (f14 - f12b / f3b)
                + f4 / f3b
                + f6b * f6b
                + f15 * f3b * f14)
                - f14 * f11)
                - f15 * f12b
                + (f11 * f12b) / f3b)
                .sqrt();
        OpticalConstants([
            2.0 - k * ((f6b + f6b + f15) - f11 / f3b),
            1.0 - f6b * k,
            k / f3b,
            k,
        ])
    }
}

fn to_steps(v: f32) -> u32 {
    if v.is_nan() || v <= 0.0 {
        0
    } else if v >= u32::MAX as f32 {
        u32::MAX
    } else {
        v as u32
    }
}

impl OpticalConstants {
    /// Lens carriage position for an optical setting (`CalcOpticPosP4` 0x395bd4).
    pub fn optic_pos(&self, dpi: f32) -> u32 {
        let c = self.0;
        to_steps(((c[1] - 2.54 / (f848::PIXEL_PITCH_CM * dpi)) - 1.0) / c[3])
    }

    /// CCD carriage position (`CalcCCDPosP4` 0x395c9e).
    pub fn ccd_pos(&self, dpi: f32) -> u32 {
        let c = self.0;
        let p = f848::PIXEL_PITCH_CM;
        to_steps(((-2.54 / (p * dpi) + c[0] + (p * dpi) / -2.54) - 2.0) / c[2])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_frame_dpi() {
        assert_eq!(take_one_dpi(3.222), 6300.0);
        assert_eq!(take_one_dpi(6.344), 3200.0);
        assert!((take_one_dpi(2.5374) - 8000.0).abs() <= 1.0);
        assert!((min_field_width_cm(Model::F848) - 2.537).abs() < 0.001);
    }

    #[test]
    fn take_selection_never_upsamples_at_limit_one() {
        assert_eq!(choose_take(&f848::TAKES, 6300.0, 6300.0, 1.0), 1);
        assert_eq!(choose_take(&f848::TAKES, 6300.0, 3150.0, 1.0), 2);
        assert_eq!(choose_take(&f848::TAKES, 6300.0, 1500.0, 1.0), 4);
        assert_eq!(choose_take(&f848::TAKES, 6300.0, 2000.0, 1.0), 3);
    }

    #[test]
    fn optics_model_reproduces_default_points() {
        // The fitted model must send the carriages back near the calibration points they came from.
        let cal = Calibration::DEFAULT;
        let k = cal.constants();
        for (&(ccd, optic), &dpi) in cal
            .points
            .iter()
            .zip([5760.0f32, 2800.0, 1440.0, 960.0].iter())
        {
            let (pc, po) = (k.ccd_pos(dpi), k.optic_pos(dpi));
            let err = |a: u32, b: u32| (a as f64 - b as f64).abs() / b as f64;
            assert!(err(po, optic) < 0.05, "optic {po} vs {optic} at {dpi}");
            assert!(
                err(pc, ccd) < 0.10 || (pc as i64 - ccd as i64).abs() < 15000,
                "ccd {pc} vs {ccd} at {dpi}"
            );
        }
    }
}
