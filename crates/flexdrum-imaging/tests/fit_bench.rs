use flexdrum_imaging::negative::{NegOutput, NegativeParams};
use std::time::Instant;

#[test]
#[ignore = "timing only"]
fn fit_negative_preview() {
    let mut state = 12345u32;
    let pixels: Vec<[u16; 3]> = (0..400_000)
        .map(|_| {
            [13000, 9000, 5000].map(|max| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                ((state >> 8) % max + 100) as u16
            })
        })
        .collect();
    let regions = [pixels];
    for base in [None, Some([0.8, 0.56, 0.32])] {
        let fit = || NegativeParams::analyze_regions(&regions, base, NegOutput::Flat, 0.1);
        let result = fit();
        let mut times = [0.0; 9];
        for ms in &mut times {
            let start = Instant::now();
            std::hint::black_box(fit());
            *ms = start.elapsed().as_secs_f64() * 1000.0;
        }
        times.sort_by(f64::total_cmp);
        eprintln!("base {base:?} median {:.3} ms, {result:?}", times[4]);
    }
}
