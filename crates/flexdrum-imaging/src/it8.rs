//! A per-unit scanner input profile from a scan of an IT8.7/1 transparency target
//! (docs/roadmap/custom-input-profile.md).
//!
//! 1. [`Reference::parse`] reads the target's CGATS reference file (the `.txt` that ships with
//!    each IT8 batch): patch ids with XYZ or Lab under D50.
//! 2. [`Grid::sample`] averages the central 60 % of each patch in the scan's linear data, from the
//!    centers of the grid's corner patches (A1, A22, L1, L22) and of the gray scale's ends (GS0,
//!    GS23).
//! 3. [`fit`] fits a matrix/TRC model: per channel a power curve on the profile's device values
//!    (the classic engine's gamma-2.0 encoding of the linear scan, as for the 848's own
//!    profile), then a 3x3 to XYZ D50, refined to the least Lab error.
//! 4. [`Fit::icc`] writes it as an input-class ICC profile with Little CMS, and [`build`] reads
//!    the patches back through that profile and gives Delta E 1976 and 2000 against the
//!    reference, on the patches the fit saw and on held-out ones.
//!
//! The fit is our own: no ArgyllCMS code (AGPL). CIE math lives in [`crate::cie`].

use lcms2::{
    CIExyY, CIExyYTRIPLE, DisallowCache, Flags, Intent, PixelFormat, Profile,
    ProfileClassSignature, Tag, TagSignature, ThreadContext, ToneCurve, Transform,
};

use crate::cie::{self, D50_XYZ, DeltaEStats};
use crate::image::Image;
use crate::{Error, Result};

/// One patch of a target reference file.
#[derive(Clone, Debug, PartialEq)]
pub struct RefPatch {
    /// "A1" to "L22", "GS0" to "GS23".
    pub id: String,
    /// XYZ under D50, Y = 1 for a perfect transmitter.
    pub xyz: [f64; 3],
}

/// A target's reference values.
#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    /// From the file's DESCRIPTOR, TARGET or ORIGINATOR line, when it has one.
    pub name: Option<String>,
    pub patches: Vec<RefPatch>,
}

impl Reference {
    /// Reads a CGATS.17 reference file: XYZ_X/Y/Z (0 to 100) when present, else LAB_L/A/B.
    pub fn parse(text: &str) -> Result<Reference> {
        let bad = |m: &str| Error::Format(format!("IT8 reference: {m}"));
        let mut name = None;
        let mut fields: Vec<String> = Vec::new();
        let mut rows: Vec<Vec<String>> = Vec::new();
        let (mut in_format, mut in_data) = (false, false);
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match line {
                "BEGIN_DATA_FORMAT" => in_format = true,
                "END_DATA_FORMAT" => in_format = false,
                "BEGIN_DATA" => in_data = true,
                "END_DATA" => in_data = false,
                _ if in_format => fields.extend(line.split_whitespace().map(str::to_string)),
                _ if in_data => rows.push(split_fields(line)),
                _ => {
                    let (key, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
                    // DESCRIPTOR names the target best, then TARGET, then ORIGINATOR.
                    let rank = ["DESCRIPTOR", "TARGET", "ORIGINATOR"]
                        .iter()
                        .position(|k| *k == key);
                    let v = value.trim().trim_matches('"').trim();
                    if let Some(r) = rank
                        && !v.is_empty()
                        && name.as_ref().is_none_or(|(best, _)| r < *best)
                    {
                        name = Some((r, v.to_string()));
                    }
                }
            }
        }
        let col = |f: &str| fields.iter().position(|x| x.eq_ignore_ascii_case(f));
        let id = col("SAMPLE_ID")
            .or_else(|| col("SAMPLE_NAME"))
            .ok_or_else(|| bad("no SAMPLE_ID field"))?;
        let xyz = [col("XYZ_X"), col("XYZ_Y"), col("XYZ_Z")];
        let lab = [col("LAB_L"), col("LAB_A"), col("LAB_B")];
        let read = |row: &[String], at: [Option<usize>; 3]| -> Option<[f64; 3]> {
            let v: Vec<f64> = at
                .iter()
                .map(|i| row.get((*i)?)?.parse().ok())
                .collect::<Option<_>>()?;
            Some([v[0], v[1], v[2]])
        };
        let mut patches = Vec::new();
        for row in &rows {
            let Some(pid) = row.get(id) else { continue };
            let value = if xyz.iter().all(Option::is_some) {
                read(row, xyz).map(|v| v.map(|c| c / 100.0))
            } else if lab.iter().all(Option::is_some) {
                read(row, lab).map(|l| cie::lab_to_xyz(l, D50_XYZ))
            } else {
                return Err(bad("neither XYZ nor Lab fields"));
            };
            let xyz = value.ok_or_else(|| bad(&format!("unreadable values for {pid}")))?;
            patches.push(RefPatch {
                id: pid.trim_matches('"').to_string(),
                xyz,
            });
        }
        if patches.is_empty() {
            return Err(bad("no patches"));
        }
        Ok(Reference {
            name: name.map(|(_, n)| n),
            patches,
        })
    }

    /// Reads a reference file: in any one-byte or UTF-8 encoding, with any line ends.
    pub fn load(path: &std::path::Path) -> Result<Reference> {
        // No real one is near this: a wrong file (a scan) is not read into memory.
        if std::fs::metadata(path)?.len() > 4 << 20 {
            return Err(Error::Format("IT8 reference: the file is too large".into()));
        }
        let text = String::from_utf8_lossy(&std::fs::read(path)?).replace('\r', "\n");
        Reference::parse(&text)
    }

    /// The reference as a CGATS file (XYZ and Lab), as [`Reference::parse`] reads it.
    pub fn to_cgats(&self) -> String {
        let mut out = String::from("IT8.7/1\nORIGINATOR \"Flexdrum\"\n");
        if let Some(n) = &self.name {
            out += &format!("DESCRIPTOR \"{n}\"\n");
        }
        out += &format!(
            "NUMBER_OF_FIELDS 7\nBEGIN_DATA_FORMAT\nSAMPLE_ID XYZ_X XYZ_Y XYZ_Z LAB_L LAB_A LAB_B\n\
             END_DATA_FORMAT\nNUMBER_OF_SETS {}\nBEGIN_DATA\n",
            self.patches.len()
        );
        for p in &self.patches {
            let lab = cie::xyz_to_lab(p.xyz, D50_XYZ);
            out += &format!(
                "{} {:.4} {:.4} {:.4} {:.4} {:.4} {:.4}\n",
                p.id,
                p.xyz[0] * 100.0,
                p.xyz[1] * 100.0,
                p.xyz[2] * 100.0,
                lab[0],
                lab[1],
                lab[2]
            );
        }
        out + "END_DATA\n"
    }
}

/// Whitespace-separated fields, quoted ones kept whole.
fn split_fields(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in line.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Rows and columns of the IT8.7/1 color grid.
pub const ROWS: usize = 12;
pub const COLUMNS: usize = 22;
/// Steps of the gray scale.
pub const GRAY_STEPS: usize = 24;

/// Where the target lies on a scan: centers of patches, in pixels of the scan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub a1: (f32, f32),
    pub a22: (f32, f32),
    pub l1: (f32, f32),
    pub l22: (f32, f32),
    pub gs0: (f32, f32),
    pub gs23: (f32, f32),
}

/// Grid position of a patch id: (row 0..12, column 0..22) for "A1".."L22", or the gray step.
enum Place {
    Color(usize, usize),
    Gray(usize),
}

fn place(id: &str) -> Option<Place> {
    let id = id.trim().to_ascii_uppercase();
    if let Some(n) = id.strip_prefix("GS") {
        let n: usize = n.parse().ok()?;
        return (n < GRAY_STEPS).then_some(Place::Gray(n));
    }
    let mut chars = id.chars();
    let row = chars.next()?;
    let col: usize = chars.as_str().parse().ok()?;
    let row = (row as usize).checked_sub('A' as usize)?;
    (row < ROWS && (1..=COLUMNS).contains(&col)).then_some(Place::Color(row, col - 1))
}

fn lerp(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

impl Grid {
    /// The center of patch `id` and the half-size of the box averaged around it, or None for an
    /// id off the grid.
    fn locate(&self, id: &str) -> Option<((f32, f32), (f32, f32))> {
        let step = |a: (f32, f32), b: (f32, f32), n: usize| {
            let n = (n - 1) as f32;
            ((b.0 - a.0) / n, (b.1 - a.1) / n)
        };
        let col = step(self.a1, self.a22, COLUMNS);
        let row = step(self.a1, self.l1, ROWS);
        // The central 60 % of a patch: 0.3 of the pitch each side. On a target that lies on its
        // side in the scan, the columns run along y.
        let half = |along: (f32, f32)| {
            (
                0.3 * along.0.abs().max(row.0.abs()),
                0.3 * along.1.abs().max(row.1.abs()),
            )
        };
        match place(id)? {
            Place::Color(r, c) => {
                let (u, v) = (
                    c as f32 / (COLUMNS - 1) as f32,
                    r as f32 / (ROWS - 1) as f32,
                );
                let top = lerp(self.a1, self.a22, u);
                let bottom = lerp(self.l1, self.l22, u);
                Some((lerp(top, bottom, v), half(col)))
            }
            Place::Gray(n) => {
                let c = lerp(self.gs0, self.gs23, n as f32 / (GRAY_STEPS - 1) as f32);
                Some((c, half(step(self.gs0, self.gs23, GRAY_STEPS))))
            }
        }
    }

    /// The area averaged for each patch of a full target (264 colors, then the gray scale), as
    /// left, top, right and bottom in the units of the grid.
    pub fn boxes(&self) -> Vec<[f32; 4]> {
        let colors = (0..ROWS)
            .flat_map(|r| (1..=COLUMNS).map(move |c| format!("{}{c}", (b'A' + r as u8) as char)));
        let grays = (0..GRAY_STEPS).map(|n| format!("GS{n}"));
        colors
            .chain(grays)
            .filter_map(|id| self.locate(&id))
            .map(|((x, y), (hx, hy))| [x - hx, y - hy, x + hx, y + hy])
            .collect()
    }

    /// The mean linear RGB (0..1 of full scale) of each reference patch on the grid, over the
    /// central 60 % of the patch; patches off the grid or off the scan are left out.
    pub fn sample(&self, linear: &Image, reference: &Reference) -> Vec<Sample> {
        let (w, h) = (linear.width as f32, linear.height as f32);
        reference
            .patches
            .iter()
            .filter_map(|p| {
                let ((cx, cy), (hx, hy)) = self.locate(&p.id)?;
                let (x0, x1) = ((cx - hx).round().max(0.0), (cx + hx).round().min(w - 1.0));
                let (y0, y1) = ((cy - hy).round().max(0.0), (cy + hy).round().min(h - 1.0));
                if x1 < x0 || y1 < y0 {
                    return None;
                }
                let mut sum = [0.0f64; 3];
                let mut n = 0.0;
                for y in y0 as usize..=y1 as usize {
                    for x in x0 as usize..=x1 as usize {
                        let px = &linear.data[(y * linear.width + x) * 3..][..3];
                        for c in 0..3 {
                            sum[c] += f64::from(px[c]);
                        }
                        n += 1.0;
                    }
                }
                Some(Sample {
                    id: p.id.clone(),
                    rgb: sum.map(|s| s / n / 16383.0),
                    xyz: p.xyz,
                })
            })
            .collect()
    }
}

/// A patch as scanned, with its reference.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub id: String,
    /// Mean linear scanner RGB, 0..1 of full scale.
    pub rgb: [f64; 3],
    /// Reference XYZ D50.
    pub xyz: [f64; 3],
}

impl Sample {
    pub fn is_gray(&self) -> bool {
        matches!(place(&self.id), Some(Place::Gray(_)))
    }
}

/// The fitted model: XYZ = `matrix` * (device ^ `gamma`) per channel, where device is the
/// gamma-2.0 encoding of linear scanner RGB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// Per channel, on device values.
    pub gamma: [f64; 3],
    /// Columns are the red, green and blue colorants (XYZ D50).
    pub matrix: [[f64; 3]; 3],
}

/// The device value of linear scanner RGB: FlexColor's gamma-2.0 working encoding, which the
/// classic engine hands to the input profile.
fn device(lin: f64) -> f64 {
    lin.max(0.0).sqrt()
}

impl Fit {
    /// XYZ of linear scanner RGB.
    pub fn xyz(&self, rgb: [f64; 3]) -> [f64; 3] {
        let t: [f64; 3] = std::array::from_fn(|c| device(rgb[c]).min(1.0).powf(self.gamma[c]));
        crate::icc::mul3(&self.matrix, t)
    }

    /// The fit as an input-class matrix/TRC ICC profile named `name`.
    pub fn icc(&self, name: &str) -> Result<Vec<u8>> {
        let cms = |e: lcms2::Error| Error::Format(format!("color management: {e}"));
        let ctx = ThreadContext::new();
        // Any primaries: the colorant tags are written from the fitted matrix below.
        let prim = CIExyYTRIPLE {
            Red: CIExyY {
                x: 0.64,
                y: 0.33,
                Y: 1.0,
            },
            Green: CIExyY {
                x: 0.30,
                y: 0.60,
                Y: 1.0,
            },
            Blue: CIExyY {
                x: 0.15,
                y: 0.06,
                Y: 1.0,
            },
        };
        let white = CIExyY {
            x: 0.3457,
            y: 0.3585,
            Y: 1.0,
        };
        let curves: Vec<ToneCurve> = self.gamma.iter().map(|g| ToneCurve::new(*g)).collect();
        let refs: Vec<&ToneCurve> = curves.iter().collect();
        let mut p = Profile::new_rgb_context(&ctx, &white, &prim, &refs).map_err(cms)?;
        p.set_device_class(ProfileClassSignature::InputClass);
        for (c, sig) in [
            TagSignature::RedColorantTag,
            TagSignature::GreenColorantTag,
            TagSignature::BlueColorantTag,
        ]
        .into_iter()
        .enumerate()
        {
            let xyz = lcms2::CIEXYZ {
                X: self.matrix[0][c],
                Y: self.matrix[1][c],
                Z: self.matrix[2][c],
            };
            p.write_tag(sig, Tag::CIEXYZ(&xyz));
        }
        crate::icc::finish(&mut p, name).map(|b| b.to_vec())
    }
}

/// Fits [`Fit`] to `samples`: per-channel gammas from the gray scale, a matrix by least squares
/// in XYZ weighted toward relative error, then all twelve numbers refined to the least squared
/// CIE76 error with Levenberg-Marquardt steps.
pub fn fit(samples: &[Sample]) -> Result<Fit> {
    if samples.len() < 12 {
        return Err(Error::Format(format!(
            "an input profile needs at least 12 patches on the grid; found {}",
            samples.len()
        )));
    }
    // Gammas: log of each channel's device value against log Y over the gray scale (the whole
    // set when the target has none).
    let grays: Vec<&Sample> = samples.iter().filter(|s| s.is_gray()).collect();
    let set: Vec<&Sample> = if grays.len() >= 4 {
        grays
    } else {
        samples.iter().collect()
    };
    let gamma: [f64; 3] = std::array::from_fn(|c| {
        let pts: Vec<(f64, f64)> = set
            .iter()
            .filter(|s| s.rgb[c] > 1e-4 && s.xyz[1] > 1e-4)
            .map(|s| (device(s.rgb[c]).ln(), s.xyz[1].ln()))
            .collect();
        slope(&pts)
            .filter(|g| g.is_finite() && *g > 0.3)
            .unwrap_or(2.0)
    });
    let mut f = Fit {
        gamma,
        matrix: [[0.0; 3]; 3],
    };
    f.matrix = matrix_for(&f.gamma, samples);
    Ok(refine(f, samples))
}

/// Least-squares slope of y on x.
fn slope(pts: &[(f64, f64)]) -> Option<f64> {
    if pts.len() < 2 {
        return None;
    }
    let n = pts.len() as f64;
    let (mx, my) = (
        pts.iter().map(|p| p.0).sum::<f64>() / n,
        pts.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    (sxx > 0.0).then_some(sxy / sxx)
}

/// The matrix that best maps the gamma-corrected device values to XYZ, each patch weighted by
/// 1 / (Y + 0.02) so dark patches count.
fn matrix_for(gamma: &[f64; 3], samples: &[Sample]) -> [[f64; 3]; 3] {
    let t: Vec<[f64; 3]> = samples
        .iter()
        .map(|s| std::array::from_fn(|c| device(s.rgb[c]).min(1.0).powf(gamma[c])))
        .collect();
    std::array::from_fn(|row| {
        let mut a = [[0.0; 3]; 3];
        let mut b = [0.0; 3];
        for (t, s) in t.iter().zip(samples) {
            let w = 1.0 / (s.xyz[1] + 0.02).powi(2);
            for i in 0..3 {
                for j in 0..3 {
                    a[i][j] += w * t[i] * t[j];
                }
                b[i] += w * t[i] * s.xyz[row];
            }
        }
        solve3(a, b).unwrap_or([0.0; 3])
    })
}

/// Solves `a x = b` by Cramer's rule.
fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&a);
    if d.abs() < 1e-300 {
        return None;
    }
    Some(std::array::from_fn(|k| {
        let mut m = a;
        for r in 0..3 {
            m[r][k] = b[r];
        }
        det(&m) / d
    }))
}

/// Levenberg-Marquardt on the 12 parameters (3 gammas, 9 matrix entries) minimizing the sum of
/// squared Lab differences, with a numeric Jacobian.
fn refine(start: Fit, samples: &[Sample]) -> Fit {
    const N: usize = 12;
    let pack = |f: &Fit| {
        let mut p = [0.0; N];
        p[..3].copy_from_slice(&f.gamma);
        for r in 0..3 {
            p[3 + r * 3..6 + r * 3].copy_from_slice(&f.matrix[r]);
        }
        p
    };
    let unpack = |p: &[f64; N]| Fit {
        gamma: [p[0], p[1], p[2]],
        matrix: std::array::from_fn(|r| [p[3 + r * 3], p[4 + r * 3], p[5 + r * 3]]),
    };
    let residuals = |p: &[f64; N]| -> Vec<f64> {
        let f = unpack(p);
        samples
            .iter()
            .flat_map(|s| {
                let got = cie::xyz_to_lab(f.xyz(s.rgb), D50_XYZ);
                let want = cie::xyz_to_lab(s.xyz, D50_XYZ);
                (0..3).map(move |i| got[i] - want[i])
            })
            .collect()
    };
    let cost = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
    let mut p = pack(&start);
    let mut r = residuals(&p);
    let mut c = cost(&r);
    let mut lambda = 1e-3;
    for _ in 0..100 {
        // Jacobian, one column per parameter.
        let jac: Vec<Vec<f64>> = (0..N)
            .map(|k| {
                let h = 1e-6 * p[k].abs().max(1e-3);
                let mut q = p;
                q[k] += h;
                residuals(&q)
                    .iter()
                    .zip(&r)
                    .map(|(a, b)| (a - b) / h)
                    .collect()
            })
            .collect();
        let mut jtj = [[0.0; N]; N];
        let mut jtr = [0.0; N];
        for i in 0..N {
            for j in i..N {
                let v: f64 = jac[i].iter().zip(&jac[j]).map(|(a, b)| a * b).sum();
                jtj[i][j] = v;
                jtj[j][i] = v;
            }
            jtr[i] = jac[i].iter().zip(&r).map(|(a, b)| a * b).sum();
        }
        let mut improved = false;
        for _ in 0..10 {
            let mut a = jtj;
            for (i, row) in a.iter_mut().enumerate() {
                row[i] += lambda * jtj[i][i].max(1e-12);
            }
            let Some(step) = solve(a, jtr.map(|v| -v)) else {
                lambda *= 10.0;
                continue;
            };
            let mut q = p;
            for k in 0..N {
                q[k] += step[k];
            }
            if q[..3].iter().any(|g| *g <= 0.05) {
                lambda *= 10.0;
                continue;
            }
            let rq = residuals(&q);
            let cq = cost(&rq);
            if cq < c {
                let done = (c - cq) < 1e-10 * c.max(1e-12);
                (p, r, c) = (q, rq, cq);
                lambda = (lambda / 3.0).max(1e-9);
                improved = !done;
                break;
            }
            lambda *= 10.0;
        }
        if !improved {
            break;
        }
    }
    unpack(&p)
}

/// Gaussian elimination with partial pivoting.
pub(crate) fn solve<const N: usize>(mut a: [[f64; N]; N], mut b: [f64; N]) -> Option<[f64; N]> {
    for col in 0..N {
        let piv = (col..N).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < 1e-300 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for row in col + 1..N {
            let f = a[row][col] / a[col][col];
            for k in col..N {
                a[row][k] -= f * a[col][k];
            }
            b[row] -= f * b[col];
        }
    }
    let mut x = [0.0; N];
    for row in (0..N).rev() {
        let s: f64 = (row + 1..N).map(|k| a[row][k] * x[k]).sum();
        x[row] = (b[row] - s) / a[row][row];
    }
    Some(x)
}

/// Delta E between a profile's reading of patches and their reference.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Errors {
    pub de76: DeltaEStats,
    pub de2000: DeltaEStats,
}

/// [`build`]'s report: the patches the fit used and the ones held out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Report {
    pub fitted: Errors,
    pub held_out: Errors,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "fitted patches:   dE76 {}", self.fitted.de76)?;
        writeln!(f, "                  dE2000 {}", self.fitted.de2000)?;
        writeln!(f, "held-out patches: dE76 {}", self.held_out.de76)?;
        write!(f, "                  dE2000 {}", self.held_out.de2000)
    }
}

/// Whether a patch is held out of the fit: every fourth one, the gray scale never (it sets the
/// curves).
pub fn held_out(i: usize, s: &Sample) -> bool {
    !s.is_gray() && i % 4 == 3
}

/// Reads `samples` through `icc` (Little CMS, relative colorimetric) and gives each one's Delta E
/// 1976 and 2000 against its reference.
pub fn errors(icc: &[u8], samples: &[Sample]) -> Result<Vec<(f64, f64)>> {
    let cms = |e: lcms2::Error| Error::Format(format!("color management: {e}"));
    let ctx = ThreadContext::new();
    let src = Profile::new_icc_context(&ctx, icc).map_err(cms)?;
    let lab = Profile::new_lab4_context(
        &ctx,
        &CIExyY {
            x: 0.3457,
            y: 0.3585,
            Y: 1.0,
        },
    )
    .map_err(cms)?;
    let t: Transform<[f64; 3], [f64; 3], ThreadContext, DisallowCache> =
        Transform::new_flags_context(
            &ctx,
            &src,
            PixelFormat::RGB_DBL,
            &lab,
            PixelFormat::Lab_DBL,
            Intent::RelativeColorimetric,
            Flags::NO_CACHE,
        )
        .map_err(cms)?;
    let dev: Vec<[f64; 3]> = samples.iter().map(|s| s.rgb.map(device)).collect();
    let mut got = vec![[0.0; 3]; dev.len()];
    t.transform_pixels(&dev, &mut got);
    Ok(samples
        .iter()
        .zip(&got)
        .map(|(s, g)| {
            let want = cie::xyz_to_lab(s.xyz, D50_XYZ);
            (cie::delta_e76(*g, want), cie::delta_e2000(*g, want))
        })
        .collect())
}

/// Builds a profile from `samples` (fitted on all but the held-out ones) and reports its Delta E.
pub fn build(samples: &[Sample], name: &str) -> Result<(Vec<u8>, Fit, Report)> {
    let train: Vec<Sample> = samples
        .iter()
        .enumerate()
        .filter(|(i, s)| !held_out(*i, s))
        .map(|(_, s)| s.clone())
        .collect();
    let f = fit(&train)?;
    let icc = f.icc(name)?;
    let e = errors(&icc, samples)?;
    let split = |held: bool| {
        let (a, b): (Vec<f64>, Vec<f64>) = samples
            .iter()
            .enumerate()
            .zip(&e)
            .filter(|((i, s), _)| held_out(*i, s) == held)
            .map(|(_, e)| *e)
            .unzip();
        Errors {
            de76: DeltaEStats::of(&a),
            de2000: DeltaEStats::of(&b),
        }
    };
    let report = Report {
        fitted: split(false),
        held_out: split(true),
    };
    Ok((icc, f, report))
}

/// A channel mean at or above this (of full scale) is clipped, or so close that part of the patch is.
const CLIPPED: f64 = 0.995;

/// A profile built from a scan of a target, and what a person needs to judge it.
#[derive(Clone, Debug)]
pub struct Built {
    /// The model: [`Fit::icc`] writes the profile under any name.
    pub fit: Fit,
    pub report: Report,
    /// The held-out patches read through the profile in use now.
    pub now: Errors,
    /// Patches of the reference found on the scan.
    pub patches: usize,
    /// The patch with the largest Delta E 2000.
    pub worst: (String, f64),
    /// Patches the scan has clipped: their colors are not the target's, so they bend the fit.
    pub clipped: Vec<String>,
}

/// Samples the target on `linear` and fits a profile to it, next to what `now` (an ICC profile)
/// makes of the same patches.
pub fn build_from_scan(
    linear: &Image,
    reference: &Reference,
    grid: &Grid,
    now: &[u8],
) -> Result<Built> {
    let samples = grid.sample(linear, reference);
    let (icc, fit, report) = build(&samples, "Target")?;
    let de = errors(&icc, &samples)?;
    if de.iter().any(|(a, b)| !a.is_finite() || !b.is_finite()) {
        return Err(Error::Format(
            "the patches on the scan do not give a usable profile".into(),
        ));
    }
    let worst = samples
        .iter()
        .zip(&de)
        .max_by(|a, b| a.1.1.total_cmp(&b.1.1))
        .map(|(s, e)| (s.id.clone(), e.1))
        .unwrap_or_default();
    let held: Vec<Sample> = samples
        .iter()
        .enumerate()
        .filter(|(i, s)| held_out(*i, s))
        .map(|(_, s)| s.clone())
        .collect();
    let (de76, de2000): (Vec<f64>, Vec<f64>) = errors(now, &held)?.into_iter().unzip();
    Ok(Built {
        fit,
        report,
        now: Errors {
            de76: DeltaEStats::of(&de76),
            de2000: DeltaEStats::of(&de2000),
        },
        patches: samples.len(),
        worst,
        clipped: samples
            .iter()
            .filter(|s| s.rgb.iter().any(|v| *v >= CLIPPED))
            .map(|s| s.id.clone())
            .collect(),
    })
}

/// The scanner model [`synthetic`] targets are made with by default: wide primaries (white at
/// D50), gammas a little off the 2.0 encoding.
pub const SYNTHETIC_SCANNER: Fit = Fit {
    gamma: [2.08, 1.97, 2.12],
    matrix: [
        [0.52, 0.30, 0.1442],
        [0.24, 0.70, 0.06],
        [0.02, 0.10, 0.7049],
    ],
};

/// A synthetic IT8.7/1 target for tests and trying the tools without a real scan: the reference
/// (264 colors and the 24-step gray scale, from a scanner model `truth`), a linear scan of it
/// with `noise` (standard deviation, fraction of full scale) laid out on `grid`, and the grid.
pub fn synthetic(truth: &Fit, noise: f64, seed: u64) -> (Reference, Image, Grid) {
    let mut rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 11) as f64 / (1u64 << 53) as f64
    };
    // Patch pitch 24 px, a 6 px gutter around the grid; the gray scale a row below.
    let (pitch, margin) = (24.0f32, 18.0f32);
    let grid = Grid {
        a1: (margin, margin),
        a22: (margin + 21.0 * pitch, margin),
        l1: (margin, margin + 11.0 * pitch),
        l22: (margin + 21.0 * pitch, margin + 11.0 * pitch),
        gs0: (margin, margin + 13.0 * pitch),
        gs23: (margin + 21.0 * pitch, margin + 13.0 * pitch),
    };
    let w = (2.0 * margin + 21.0 * pitch) as usize;
    let h = (2.0 * margin + 13.0 * pitch) as usize;
    let mut patches = Vec::new();
    let mut scanned = Vec::new();
    // The scanner model's linear RGB for a device triple.
    let lin = |d: [f64; 3]| d.map(|v| v * v);
    for r in 0..ROWS {
        for c in 0..COLUMNS {
            let d = [0.0; 3].map(|_| 0.12 + 0.86 * next());
            patches.push(RefPatch {
                id: format!("{}{}", (b'A' + r as u8) as char, c + 1),
                xyz: truth.xyz(lin(d)),
            });
            scanned.push(lin(d));
        }
    }
    // Neutral steps: device values whose XYZ is a fraction of D50 white.
    let inv = invert(truth.matrix);
    for n in 0..GRAY_STEPS {
        let y = 0.85 * (0.004f64 / 0.85).powf(n as f64 / (GRAY_STEPS - 1) as f64);
        let t = crate::icc::mul3(&inv, D50_XYZ.map(|v| v * y));
        let d: [f64; 3] = std::array::from_fn(|c| t[c].max(0.0).powf(1.0 / truth.gamma[c]));
        patches.push(RefPatch {
            id: format!("GS{n}"),
            xyz: truth.xyz(lin(d)),
        });
        scanned.push(lin(d));
    }
    let reference = Reference {
        name: Some("Flexdrum synthetic IT8.7/1".into()),
        patches,
    };
    let mut img = Image::new(w, h);
    img.data.fill(800);
    let mut gauss = || {
        let (u, v) = (next().max(1e-12), next());
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()
    };
    for (p, rgb) in reference.patches.iter().zip(&scanned) {
        let ((cx, cy), _) = grid.locate(&p.id).expect("on the grid");
        let half = pitch / 2.0 - 2.0;
        for y in (cy - half) as usize..(cy + half) as usize {
            for x in (cx - half) as usize..(cx + half) as usize {
                for c in 0..3 {
                    let v = (rgb[c] + noise * gauss()) * 16383.0;
                    img.data[(y * w + x) * 3 + c] = v.round().clamp(0.0, 16383.0) as u16;
                }
            }
        }
    }
    (reference, img, grid)
}

fn invert(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let cols: [[f64; 3]; 3] = std::array::from_fn(|k| {
        let mut e = [0.0; 3];
        e[k] = 1.0;
        solve3(m, e).unwrap_or([0.0; 3])
    });
    std::array::from_fn(|r| std::array::from_fn(|c| cols[c][r]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn truth() -> Fit {
        SYNTHETIC_SCANNER
    }

    #[test]
    fn cgats_round_trips_and_reads_lab_only_files() {
        let (reference, _, _) = synthetic(&truth(), 0.0, 1);
        let back = Reference::parse(&reference.to_cgats()).unwrap();
        assert_eq!(back.patches.len(), ROWS * COLUMNS + GRAY_STEPS);
        assert_eq!(back.name.as_deref(), Some("Flexdrum synthetic IT8.7/1"));
        for (a, b) in reference.patches.iter().zip(&back.patches) {
            assert_eq!(a.id, b.id);
            for c in 0..3 {
                assert!((a.xyz[c] - b.xyz[c]).abs() < 1e-5, "{} {a:?} {b:?}", a.id);
            }
        }
        let lab_only = "IT8.7/1\nBEGIN_DATA_FORMAT\nSAMPLE_ID LAB_L LAB_A LAB_B\nEND_DATA_FORMAT\n\
                        BEGIN_DATA\nA1 50.0 10.0 -20.0\n\"GS0\" 100 0 0\nEND_DATA\n";
        let r = Reference::parse(lab_only).unwrap();
        assert_eq!(r.patches[1].id, "GS0");
        let lab = cie::xyz_to_lab(r.patches[0].xyz, D50_XYZ);
        assert!((lab[0] - 50.0).abs() < 1e-9 && (lab[2] + 20.0).abs() < 1e-9);
        assert!(Reference::parse("BEGIN_DATA\nEND_DATA\n").is_err());
    }

    #[test]
    fn the_grid_samples_each_patch_center() {
        let (reference, img, grid) = synthetic(&truth(), 0.0, 2);
        let samples = grid.sample(&img, &reference);
        assert_eq!(samples.len(), reference.patches.len());
        for s in &samples {
            let want = truth().xyz(s.rgb);
            for c in 0..3 {
                assert!(
                    (want[c] - s.xyz[c]).abs() < 2e-4,
                    "{}: {want:?} {:?}",
                    s.id,
                    s.xyz
                );
            }
        }
    }

    /// The roadmap's test: a synthetic target from a known model plus noise; the profile built
    /// from its scan reads every patch within Delta E 0.5 of the truth.
    #[test]
    fn a_profile_from_a_synthetic_target_recovers_the_truth() {
        let (reference, img, grid) = synthetic(&truth(), 0.0005, 3);
        let samples = grid.sample(&img, &reference);
        let (icc, fit, report) = build(&samples, "Flexdrum test 848").unwrap();
        eprintln!("{report}");
        for c in 0..3 {
            assert!(
                (fit.gamma[c] - truth().gamma[c]).abs() < 0.02,
                "{:?}",
                fit.gamma
            );
        }
        assert!(report.fitted.de2000.max < 0.5, "{report}");
        assert!(report.held_out.de2000.max < 0.5, "{report}");
        assert!(report.held_out.de76.mean < 0.3, "{report}");
        assert!(report.held_out.de2000.count > 50);
        // A real input profile Little CMS and the app read back.
        let path = std::env::temp_dir().join(format!("fd-it8-{}.icc", std::process::id()));
        std::fs::write(&path, &icc).unwrap();
        let p = crate::icc::InputProfile::from_file(&path).unwrap();
        std::fs::remove_file(&path).ok();
        assert_eq!(p.name(), "Flexdrum test 848");
        assert_eq!(
            crate::icc::profile_description(&icc).as_deref(),
            Some("Flexdrum test 848")
        );
    }

    /// A strip of film lies on its side in the scan, so the target's columns run along y. Wide
    /// patches must not be read as tall ones.
    #[test]
    fn a_target_on_its_side_reads_the_same_patches() {
        let (reference, img, grid) = synthetic(&truth(), 0.0, 5);
        // Every column twice as wide.
        let mut wide = Image::new(img.width * 2, img.height);
        let mut side = Image::new(img.height, img.width * 2);
        for y in 0..img.height {
            for x in 0..img.width * 2 {
                let px = &img.data[(y * img.width + x / 2) * 3..][..3];
                wide.data[(y * wide.width + x) * 3..][..3].copy_from_slice(px);
                side.data[(x * side.width + y) * 3..][..3].copy_from_slice(px);
            }
        }
        let each = |f: fn((f32, f32)) -> (f32, f32)| Grid {
            a1: f(grid.a1),
            a22: f(grid.a22),
            l1: f(grid.l1),
            l22: f(grid.l22),
            gs0: f(grid.gs0),
            gs23: f(grid.gs23),
        };
        let a = each(|(x, y)| (2.0 * x, y)).sample(&wide, &reference);
        let b = each(|(x, y)| (y, 2.0 * x)).sample(&side, &reference);
        assert_eq!(a.len(), reference.patches.len());
        for (a, b) in a.iter().zip(&b) {
            for c in 0..3 {
                assert!((a.rgb[c] - b.rgb[c]).abs() < 1e-9, "{}: {a:?} {b:?}", a.id);
            }
        }
        assert_eq!(grid.boxes().len(), ROWS * COLUMNS + GRAY_STEPS);
    }

    #[test]
    fn a_build_names_the_clipped_and_the_worst_patch_and_compares_the_profile_in_use() {
        let (reference, mut img, grid) = synthetic(&truth(), 0.0005, 6);
        let now = crate::icc::InputProfile::approximate();
        let run =
            |img: &Image, grid: &Grid| build_from_scan(img, &reference, grid, now.icc()).unwrap();
        let good = run(&img, &grid);
        assert_eq!(good.patches, reference.patches.len());
        assert!(good.clipped.is_empty(), "{:?}", good.clipped);
        assert!(good.now.de2000.mean > 10.0 * good.report.held_out.de2000.mean);
        // Dust white on C5.
        let ((cx, cy), _) = grid.locate("C5").unwrap();
        for y in cy as usize - 10..cy as usize + 10 {
            for x in cx as usize - 10..cx as usize + 10 {
                img.data[(y * img.width + x) * 3..][..3].fill(16383);
            }
        }
        let bad = run(&img, &grid);
        assert_eq!(bad.clipped, ["C5"]);
        assert_eq!(bad.worst.0, "C5");
        // Marks on the wrong patches give an error that nobody takes for a good profile.
        let turned = Grid {
            a1: grid.l22,
            l22: grid.a1,
            ..grid
        };
        assert!(run(&img, &turned).report.held_out.de2000.mean > 5.0);
    }

    /// The approximate (sRGB) scanner profile on the same scan is far off: the report tells a
    /// good profile from a stand-in.
    #[test]
    fn the_report_shows_a_stand_in_profile_is_off() {
        let (reference, img, grid) = synthetic(&truth(), 0.0, 4);
        let samples = grid.sample(&img, &reference);
        let approx = crate::icc::InputProfile::approximate();
        let e = errors(approx.icc(), &samples).unwrap();
        let de: Vec<f64> = e.iter().map(|e| e.1).collect();
        assert!(DeltaEStats::of(&de).mean > 2.0);
    }
}
