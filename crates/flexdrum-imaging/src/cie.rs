//! CIE colorimetry in one place: XYZ and Lab under D50 (the ICC profile connection space),
//! Delta E 1976 and CIEDE2000, and summaries of Delta E over a set of patches. Look here before
//! writing a Lab conversion or a color difference anywhere else.

/// D50 white (ICC PCS), Y = 1.
pub const D50_XYZ: [f64; 3] = [0.9642, 1.0, 0.8249];

/// CIE Lab of XYZ relative to `white` (Y of white is 1).
pub fn xyz_to_lab(xyz: [f64; 3], white: [f64; 3]) -> [f64; 3] {
    let f = |t: f64| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let [x, y, z] = std::array::from_fn(|i| f(xyz[i] / white[i]));
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

/// XYZ relative to `white` of CIE Lab.
pub fn lab_to_xyz(lab: [f64; 3], white: [f64; 3]) -> [f64; 3] {
    let fy = (lab[0] + 16.0) / 116.0;
    let fx = fy + lab[1] / 500.0;
    let fz = fy - lab[2] / 200.0;
    let inv = |f: f64| {
        if f.powi(3) > 216.0 / 24389.0 {
            f.powi(3)
        } else {
            (116.0 * f - 16.0) * 27.0 / 24389.0
        }
    };
    let y = if lab[0] > 8.0 {
        fy.powi(3)
    } else {
        lab[0] * 27.0 / 24389.0
    };
    [inv(fx) * white[0], y * white[1], inv(fz) * white[2]]
}

/// CIE76 Delta E: the distance in Lab.
pub fn delta_e76(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// CIEDE2000 Delta E with kL = kC = kH = 1 (Sharma, Wu and Dalal, 2005).
pub fn delta_e2000(lab1: [f64; 3], lab2: [f64; 3]) -> f64 {
    use std::f64::consts::PI;
    let [l1, a1, b1] = lab1;
    let [l2, a2, b2] = lab2;
    let c1 = a1.hypot(b1);
    let c2 = a2.hypot(b2);
    let cbar7 = ((c1 + c2) / 2.0).powi(7);
    let g = 0.5 * (1.0 - (cbar7 / (cbar7 + 25f64.powi(7))).sqrt());
    let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1p, c2p) = (a1p.hypot(b1), a2p.hypot(b2));
    let hue = |b: f64, a: f64| {
        if a == 0.0 && b == 0.0 {
            0.0
        } else {
            let h = b.atan2(a).to_degrees();
            if h < 0.0 { h + 360.0 } else { h }
        }
    };
    let (h1p, h2p) = (hue(b1, a1p), hue(b2, a2p));
    let dlp = l2 - l1;
    let dcp = c2p - c1p;
    let dhp = if c1p * c2p == 0.0 {
        0.0
    } else if (h2p - h1p).abs() <= 180.0 {
        h2p - h1p
    } else if h2p - h1p > 180.0 {
        h2p - h1p - 360.0
    } else {
        h2p - h1p + 360.0
    };
    let dhp_big = 2.0 * (c1p * c2p).sqrt() * (dhp.to_radians() / 2.0).sin();
    let lbarp = (l1 + l2) / 2.0;
    let cbarp = (c1p + c2p) / 2.0;
    let hbarp = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * (hbarp - 30.0).to_radians().cos()
        + 0.24 * (2.0 * hbarp).to_radians().cos()
        + 0.32 * (3.0 * hbarp + 6.0).to_radians().cos()
        - 0.20 * (4.0 * hbarp - 63.0).to_radians().cos();
    let dtheta = 30.0 * (-((hbarp - 275.0) / 25.0).powi(2)).exp();
    let cbarp7 = cbarp.powi(7);
    let rc = 2.0 * (cbarp7 / (cbarp7 + 25f64.powi(7))).sqrt();
    let sl = 1.0 + 0.015 * (lbarp - 50.0).powi(2) / (20.0 + (lbarp - 50.0).powi(2)).sqrt();
    let sc = 1.0 + 0.045 * cbarp;
    let sh = 1.0 + 0.015 * cbarp * t;
    let rt = -(2.0 * dtheta * PI / 180.0).sin() * rc;
    ((dlp / sl).powi(2)
        + (dcp / sc).powi(2)
        + (dhp_big / sh).powi(2)
        + rt * (dcp / sc) * (dhp_big / sh))
        .sqrt()
}

/// Mean, median, 95th percentile and largest of a set of Delta E values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeltaEStats {
    pub count: usize,
    pub mean: f64,
    pub median: f64,
    pub p95: f64,
    pub max: f64,
}

impl DeltaEStats {
    pub fn of(values: &[f64]) -> DeltaEStats {
        if values.is_empty() {
            return DeltaEStats::default();
        }
        // Ranks as everywhere else (helpers::percentile); f32 is plenty for a report.
        let mut v: Vec<f32> = values.iter().map(|&d| d as f32).collect();
        let mut at = |q: f32| f64::from(crate::helpers::percentile(&mut v, q).unwrap_or(0.0));
        let (median, p95, max) = (at(0.5), at(0.95), at(1.0));
        DeltaEStats {
            count: values.len(),
            mean: values.iter().sum::<f64>() / values.len() as f64,
            median,
            p95,
            max,
        }
    }
}

impl std::fmt::Display for DeltaEStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "mean {:.2}, median {:.2}, p95 {:.2}, max {:.2} ({} patches)",
            self.mean, self.median, self.p95, self.max, self.count
        )
    }
}

/// CIE 1960 uv of a blackbody (the Planckian locus) at `kelvin`, by Krystek's rational
/// approximation (1985), good to about 1e-5 in uv from 1000 K to 15000 K.
pub fn planck_uv(kelvin: f64) -> [f64; 2] {
    let t = kelvin.clamp(1000.0, 15000.0);
    let u = (0.860117757 + 1.54118254e-4 * t + 1.28641212e-7 * t * t)
        / (1.0 + 8.42420235e-4 * t + 7.08145163e-7 * t * t);
    let v = (0.317398726 + 4.22806245e-5 * t + 4.20481691e-8 * t * t)
        / (1.0 - 2.89741816e-5 * t + 1.61456053e-7 * t * t);
    [u, v]
}

/// CIE 1960 uv of a light `duv` from the Planckian locus at `kelvin`, along the locus's normal:
/// positive `duv` lies above the locus (toward green), negative below (toward magenta).
pub fn light_uv(kelvin: f64, duv: f64) -> [f64; 2] {
    let [u, v] = planck_uv(kelvin);
    let [u1, v1] = planck_uv(kelvin + 1.0);
    let [du, dv] = [u1 - u, v1 - v];
    let len = du.hypot(dv).max(1e-12);
    // The tangent turned a quarter, with the side chosen so that +v (green) is positive.
    let mut n = [-dv / len, du / len];
    if n[1] < 0.0 {
        n = [-n[0], -n[1]];
    }
    [u + duv * n[0], v + duv * n[1]]
}

/// XYZ (Y = 1) of CIE 1960 uv.
pub fn uv_to_xyz([u, v]: [f64; 2]) -> [f64; 3] {
    let d = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / d, 2.0 * v / d);
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// Linear sRGB (D65 white) of XYZ (IEC 61966-2-1 matrix).
pub fn xyz_to_linear_srgb([x, y, z]: [f64; 3]) -> [f64; 3] {
    [
        3.2406 * x - 1.5372 * y - 0.4986 * z,
        -0.9689 * x + 1.8758 * y + 0.0415 * z,
        0.0557 * x - 0.2040 * y + 1.0570 * z,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pairs and expected values from Sharma, Wu and Dalal's CIEDE2000 test data (Table 1).
    #[test]
    fn ciede2000_matches_sharmas_test_data() {
        let pairs: [([f64; 3], [f64; 3], f64); 10] = [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            ([50.0, 3.1571, -77.2803], [50.0, 0.0, -82.7485], 2.8615),
            ([50.0, 2.8361, -74.0200], [50.0, 0.0, -82.7485], 3.4412),
            ([50.0, -1.3802, -84.2814], [50.0, 0.0, -82.7485], 1.0),
            ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
            ([50.0, 2.49, -0.001], [50.0, -2.49, 0.0011], 7.2195),
            ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
            (
                [60.2574, -34.0099, 36.2677],
                [60.4626, -34.1751, 39.4387],
                1.2644,
            ),
            (
                [22.7233, 20.0904, -46.6940],
                [23.0331, 14.9730, -42.5619],
                2.0373,
            ),
            (
                [2.0776, 0.0795, -1.1350],
                [0.9033, -0.0636, -0.5514],
                0.9082,
            ),
        ];
        for (a, b, want) in pairs {
            let got = delta_e2000(a, b);
            assert!((got - want).abs() < 1e-4, "{a:?} {b:?}: {got} vs {want}");
            assert!((delta_e2000(b, a) - want).abs() < 1e-4, "symmetric");
        }
    }

    #[test]
    fn lab_round_trips_and_white_is_100() {
        assert_eq!(xyz_to_lab(D50_XYZ, D50_XYZ), [100.0, 0.0, 0.0]);
        for xyz in [[0.2, 0.3, 0.1], [0.001, 0.002, 0.003], [0.9, 0.8, 0.7]] {
            let back = lab_to_xyz(xyz_to_lab(xyz, D50_XYZ), D50_XYZ);
            for i in 0..3 {
                assert!((back[i] - xyz[i]).abs() < 1e-9, "{xyz:?} {back:?}");
            }
        }
        assert!((delta_e76([50.0, 3.0, 4.0], [50.0, 0.0, 0.0]) - 5.0).abs() < 1e-12);
    }

    #[test]
    fn stats_summarize() {
        let s = DeltaEStats::of(&[1.0, 2.0, 3.0, 4.0, 10.0]);
        assert_eq!((s.count, s.mean, s.median, s.max), (5, 4.0, 3.0, 10.0));
    }
}
