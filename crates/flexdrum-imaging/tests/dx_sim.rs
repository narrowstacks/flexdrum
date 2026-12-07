//! The simulator's 35 mm strip with a DX edge code (`flextight::sim::SimStrip`, its own
//! encoder) reads back through `flexdrum_imaging::dx`: the two encoders agree, and the code
//! is found on a whole preview with pictures, perforations and open light around the film.

use flexdrum_imaging::detect::{self, DetectOptions};
use flexdrum_imaging::dx::{self, DxOptions, DxProduct};
use flexdrum_imaging::image::Image;
use flextight::sim::SimStrip;

fn render(spec: &str, dpi: f32) -> (Image, (f32, f32)) {
    let (strip, _) = SimStrip::parse(spec).unwrap();
    render_strip(&strip, dpi)
}

fn render_strip(strip: &SimStrip, dpi: f32) -> (Image, (f32, f32)) {
    let size = (6.344, 17.7);
    let k = dpi / 2.54;
    let (w, h) = ((size.0 * k) as usize, (size.1 * k) as usize);
    let mut img = Image::new(w, h);
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let t = strip.transmission((x as f32 + 0.5) / k, (y as f32 + 0.5) / k, c);
                img.data[(y * w + x) * 3 + c] = (35.0 + t * 17406.0).min(16383.0) as u16;
            }
        }
    }
    (img, size)
}

#[test]
fn simulated_strip_reads_its_stock_and_frame_numbers() {
    for spec in [
        "35mm-rebate,dx=95-13,dxframe=7",
        "35mm-rebate,dx=95-13,dxframe=7,skew=1.2",
        "35mm-rebate,positive,dx=95-13,dxframe=7",
    ] {
        let (strip, _) = SimStrip::parse(spec).unwrap();
        let (img, size) = render_strip(&strip, 400.0);
        let r = dx::read(
            &img,
            &DxOptions {
                size_cm: size,
                skew_deg: Some(strip.skew_deg),
            },
        );
        let v = r.vote().unwrap_or_else(|| panic!("{spec}: nothing read"));
        assert_eq!(v.product, DxProduct::new(95, 13), "{spec}");
        assert!(v.confident() && v.disagree == 0, "{spec}: {r:?}");
        // Frame detection finds the pictures between the perforations and the code.
        let det = detect::detect(
            &img,
            &DetectOptions {
                size_cm: size,
                positive: Some(strip.positive),
                nominal_cm: Some((2.4, 3.6)),
            },
        );
        let labels: Vec<String> = det
            .pictures()
            .map(|f| {
                r.frame_at((f.center.1 - f.size.1 / 2.0, f.center.1 + f.size.1 / 2.0))
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(labels, ["7", "8", "9", "10"], "{spec}");
    }
}

#[test]
fn strips_without_a_code_read_nothing() {
    let (img, size) = render("35mm-rebate", 400.0);
    let r = dx::read(
        &img,
        &DxOptions {
            size_cm: size,
            skew_deg: None,
        },
    );
    assert!(r.marks.is_empty(), "{r:?}");
}
