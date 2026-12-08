//! DX edge codes on photographs of real film (8-bit pictures of negatives, film running across
//! the picture). Committed crops are in `tests/fixtures/dx` (see the README there for their
//! sources and licenses); more files can be read with
//!
//!   FLEXDRUM_DX_REAL='/path/a.jpg=61.3;/path/b.png=24' \
//!     cargo test -p flexdrum-imaging --test dx_real -- --nocapture
//!
//! where the number is the picture's pixels per mm (from the 4.75 mm perforation pitch).

use std::path::Path;

use flexdrum_imaging::dx::{self, DxOptions, DxProduct, DxReading};
use flexdrum_imaging::image::Image;

/// A picture of film (film running across it) as linear scanner values with the film along y.
fn load(path: &Path) -> Image {
    let rgb = image::open(path).unwrap().to_rgb8();
    let w = rgb.width() as usize;
    let lin: Vec<u16> = rgb
        .as_raw()
        .iter()
        .map(|&v| (35.0 + (f32::from(v) / 255.0).powf(2.2) * 17406.0).min(16383.0) as u16)
        .collect();
    Image::from_interleaved(w, lin).rotate(1)
}

fn read(path: &Path, px_mm: f32) -> DxReading {
    let img = load(path);
    let size_cm = (
        img.width as f32 / px_mm / 10.0,
        img.height as f32 / px_mm / 10.0,
    );
    dx::read(
        &img,
        &DxOptions {
            size_cm,
            skew_deg: None,
        },
    )
}

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/dx")
        .join(name)
}

/// The product and the frame labels read, left to right.
fn summary(r: &DxReading) -> (Option<DxProduct>, Vec<String>, bool) {
    let v = r.vote();
    (
        v.map(|v| v.product),
        r.marks
            .iter()
            .map(|m| m.code.frame_label().unwrap_or_default())
            .collect(),
        v.is_some_and(|v| v.confident()),
    )
}

#[test]
fn kodak_gold_200_generation_4() {
    // Frame -1 is printed "00" and coded 63 (ISO 1007: binary subtraction).
    let r = read(&fixture("kodak-gold-200-4-rebate.png"), 23.7);
    assert_eq!(
        summary(&r),
        (
            Some(DxProduct::new(83, 5)),
            vec!["00".into(), "00A".into(), "0".into(), "0A".into()],
            true
        )
    );
    // A picture takes the edge number nearest its middle.
    assert_eq!(r.frame_at((0.0, 2.2)).as_deref(), Some("00"));
    assert_eq!(r.frame_at((1.0, 4.6)).as_deref(), Some("00A"));
    assert_eq!(r.frame_at((3.0, 6.6)).as_deref(), Some("0"));
}

#[test]
fn kodak_200_low_resolution_clipped_at_the_edge() {
    let r = read(&fixture("kodak-200-8-rebate.png"), 12.2);
    assert_eq!(
        summary(&r),
        (
            Some(DxProduct::new(96, 14)),
            vec!["6".into(), "6A".into(), "7".into()],
            true
        )
    );
}

#[test]
fn mirrored_and_reversed_photographs_read_the_same() {
    let img = load(&fixture("kodak-gold-200-4-rebate.png"));
    let px_mm = 23.7;
    for turns in [2, 0] {
        let mut i = img.rotate(turns);
        if turns == 0 {
            i = i.mirror();
        }
        let size_cm = (
            i.width as f32 / px_mm / 10.0,
            i.height as f32 / px_mm / 10.0,
        );
        let r = dx::read(
            &i,
            &DxOptions {
                size_cm,
                skew_deg: None,
            },
        );
        let v = r.vote().unwrap();
        assert_eq!(
            (v.product, v.agree),
            (DxProduct::new(83, 5), 4),
            "turns {turns}"
        );
    }
}

#[test]
fn named_files() {
    let Ok(list) = std::env::var("FLEXDRUM_DX_REAL") else {
        return;
    };
    for item in list.split(';').filter(|s| !s.is_empty()) {
        let (path, px) = item.rsplit_once('=').expect("PATH=PX_PER_MM");
        let start = std::time::Instant::now();
        let r = read(Path::new(path), px.parse().unwrap());
        eprintln!("{path}: {:?} in {:?}", r.vote(), start.elapsed());
        for m in &r.marks {
            eprintln!("  {m:?}");
        }
    }
}

#[test]
fn a_coarse_preview_still_reads() {
    // The Kodak Gold photo box-reduced to the 4.5 px/mm floor, at four pixel phases.
    let img = load(&fixture("kodak-gold-200-4-rebate.png"));
    let (px_mm, target) = (23.7f32, 4.5f32);
    for phase in 0..4 {
        let c = Image::from_interleaved(img.width, img.data[phase * 2 * img.width * 3..].to_vec());
        let k = px_mm / target;
        let small = c.downscale_to(
            (c.width as f32 / k) as usize,
            (c.height as f32 / k) as usize,
        );
        let size_cm = (
            small.width as f32 / target / 10.0,
            small.height as f32 / target / 10.0,
        );
        let r = dx::read(
            &small,
            &DxOptions {
                size_cm,
                skew_deg: None,
            },
        );
        assert_eq!(
            summary(&r),
            (
                Some(DxProduct::new(83, 5)),
                vec!["00".into(), "00A".into(), "0".into(), "0A".into()],
                true
            ),
            "phase {phase}"
        );
    }
}
