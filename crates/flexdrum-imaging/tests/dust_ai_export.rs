//! An export runs the AI dust detector, and the screen waits for a kept result. In a file of its
//! own because the model's place is one for the process.

use flexdrum_imaging::develop::{self, Dust, DustDetector, Film};
use flexdrum_imaging::{dust_ai, image::Image, workflow};
use std::sync::Arc;

#[test]
fn an_export_runs_the_network_and_the_screen_does_not() {
    const SIZE: usize = 600;
    let mut scan = Image {
        width: SIZE,
        height: SIZE,
        data: vec![8000; SIZE * SIZE * 3],
    };
    for y in 300..306 {
        for x in 300..306 {
            let i = (y * SIZE + x) * 3;
            scan.data[i..i + 3].fill(3000);
        }
    }
    let mut s = workflow::default_setting(Film::ColorNegative);
    develop::set_dust(
        &mut s,
        &Dust {
            on: true,
            level: 50,
            grain: false,
            detector: DustDetector::Ai,
            fill: None,
        },
    );
    let export = || {
        develop::converted_bands(&scan, &s, 2.0, 3200.0, None, &mut |_| Ok(())).expect("the export")
    };

    let dir = std::env::temp_dir().join(format!("flexdrum-ai-export-{}", std::process::id()));
    dust_ai::use_dirs(&dir, &dir.join("results"));
    // Without the model the export uses Auto's marks.
    export();
    assert!(dust_ai::kept(&scan, 3200.0).is_none());

    dust_ai::use_network(Arc::new(|rgb: &[f32]| {
        Ok(rgb[..rgb.len() / 3]
            .iter()
            .map(|v| if *v < 0.3 { 0.9 } else { 0.0 })
            .collect())
    }));
    dust_ai::install(b"model").unwrap();
    let mask = develop::dust_mask(&scan, &s, 3200.0);
    assert!(mask.is_some(), "Auto's marks stand in");
    assert!(dust_ai::kept(&scan, 3200.0).is_none());
    export();
    let found = dust_ai::kept(&scan, 3200.0).expect("the export kept its result");
    let marks = dust_ai::detect_marks(&scan, 3200.0, 0.5, &found).to_mask();
    assert_ne!(marks.data[303 * SIZE + 303], 0);
    std::fs::remove_dir_all(dir).unwrap();
}
