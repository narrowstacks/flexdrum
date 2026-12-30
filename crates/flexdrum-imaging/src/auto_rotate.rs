//! Which way up a picture is: Duarte Barbosa's deep-image-orientation-detection network (MIT,
//! <https://github.com/duartebarbosadev/deep-image-orientation-detection>). The model is not part
//! of Flexdrum: the user downloads it ([`URL`], [`crate::model_file`]).
//!
//! The network looks at one small copy of the finished picture, as shown, and says how sure it is
//! of each quarter turn. It never saw a mirrored picture as such, so it cannot find film that was
//! scanned from the wrong side.

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::develop::{look_engine, orient_image};
use crate::document::ScanDocument;
use crate::image::Image;
pub use crate::model_file::{Error, Network};
use crate::model_file::{Installed, ModelFile, lock};
use crate::orient::Orient;
use crate::settings::ImageSetting;

/// The model's address: a file of a fixed release, whose content is pinned below.
pub const URL: &str = "https://github.com/duartebarbosadev/deep-image-orientation-detection/releases/download/v2/orientation_model_v2_0.9882.onnx";
/// The project's page, for credit.
pub const PROJECT_URL: &str =
    "https://github.com/duartebarbosadev/deep-image-orientation-detection";
static MODEL: ModelFile = ModelFile {
    file: "deep-image-orientation-v2.onnx",
    size: 80_578_424,
    sha256: "cffe911c1dff47fbfbbd90110aaab9c07134645c460d35b3ae8832079bea91ba",
    input: [1, 3, SIDE, SIDE],
};

/// Side of the square the network reads: the middle of the picture at [`WHOLE`] a side.
const SIDE: usize = 384;
const WHOLE: usize = 416;
/// Long side of the copy that is developed for it.
const SMALL: usize = 1024;
/// The mean and spread of each color in the pictures the network learned from.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];

/// The least confidence to turn a picture on. The network was trained to stay below about 0.93. On
/// 20 real scans in all four rotations the right answers had 0.92 or more, except on one picture
/// without a horizon, and the highest wrong one had 0.72.
pub const SURE: f32 = 0.85;

static PLACE: Mutex<Option<Installed>> = Mutex::new(None);
/// Held while the network runs: a batch does not load it more than once at a time.
static RUN: Mutex<()> = Mutex::new(());

/// Says where the model is kept. Nothing is found before this.
pub fn use_dir(models: &Path) {
    *lock(&PLACE) = Some(Installed::new(&MODEL, models));
}

/// Uses `network` in place of the model, so the UI tests need no download.
pub fn use_network(network: Arc<Network>) {
    if let Some(p) = lock(&PLACE).as_mut() {
        p.use_network(network);
    }
}

fn place() -> Option<Installed> {
    lock(&PLACE).clone()
}

pub fn installed() -> bool {
    place().is_some_and(|p| p.is_there())
}

/// Stores the downloaded model when it is the expected file.
pub fn install(data: &[u8]) -> Result<(), Error> {
    place().ok_or(Error::NotInstalled)?.install(data)
}

pub fn uninstall() -> io::Result<()> {
    place().map_or(Ok(()), |p| p.uninstall())
}

/// What the network says of a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guess {
    /// The quarter turns, clockwise on screen, that put it upright.
    pub turns: u8,
    /// How sure it is, 0 to 1.
    pub confidence: f32,
}

impl Guess {
    /// The turns when the network is sure ([`SURE`]).
    pub fn sure(self) -> Option<u8> {
        (self.confidence >= SURE).then_some(self.turns)
    }
}

/// Looks at `doc` as `setting` shows it (its crop, turn and mirror too). `view` is a smaller copy
/// of the scan. Slow: never on the main thread.
pub fn guess(doc: &ScanDocument, view: &Image, setting: &ImageSetting) -> Result<Guess, Error> {
    let place = place().ok_or(Error::NotInstalled)?;
    let small = look_engine(setting, doc.dark_std_dev()).render(&view.downscale(SMALL));
    let shown = orient_image(small, setting, doc.scan_size());
    let input = input(&shown);
    let _one = lock(&RUN);
    let answer = place.network()?(&input).map_err(Error::Failed)?;
    read(&answer)
}

/// Turns the current setting of `doc`, a new scan, so that the picture is upright, when the network
/// is sure of it: the quarter turns clockwise that it made. A scan that is turned or flipped
/// already stays as the user set it. Slow: never on the main thread.
pub fn turn_upright(doc: &mut ScanDocument, view: &Image) -> Result<Option<u8>, Error> {
    let Some(setting) = doc.settings.current().cloned() else {
        return Ok(None);
    };
    if Orient::of_setting(&setting) != Orient::IDENTITY {
        return Ok(None);
    }
    let turns = guess(doc, view, &setting)?.sure().filter(|t| *t != 0);
    if let (Some(t), Some(current)) = (turns, doc.settings.current_mut()) {
        *current = Orient::IDENTITY.rotated(i64::from(t)).apply_to(setting);
    }
    Ok(turns)
}

/// The middle of the picture, squeezed to a square as the network learned to see it: planes of
/// red, green and blue.
fn input(shown: &Image) -> Vec<f32> {
    let edge = (WHOLE - SIDE) / 2;
    // Averages where the picture is larger than the square, and repeats pixels where it is not.
    let small = shown.downscale_to(WHOLE, WHOLE);
    let mut out = vec![0f32; 3 * SIDE * SIDE];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let px = small.pixel(
                (x + edge) * small.width / WHOLE,
                (y + edge) * small.height / WHOLE,
            );
            for c in 0..3 {
                let v = f32::from(px[c]) / 65535.0;
                out[(c * SIDE + y) * SIDE + x] = (v - MEAN[c]) / SPREAD[c];
            }
        }
    }
    out
}

/// The network's four scores, one for each quarter turn clockwise, as shares of 1.
fn read(scores: &[f32]) -> Result<Guess, Error> {
    if scores.len() != 4 || scores.iter().any(|s| !s.is_finite()) {
        return Err(Error::Failed(format!("the model gave {scores:?}")));
    }
    let top = (0..4)
        .max_by(|&a, &b| scores[a].total_cmp(&scores[b]))
        .unwrap_or(0);
    let sum: f32 = scores.iter().map(|s| (s - scores[top]).exp()).sum();
    Ok(Guess {
        turns: top as u8,
        confidence: 1.0 / sum,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scores_become_a_turn_and_a_confidence() {
        let g = read(&[0.0, 9.0, 0.0, 0.0]).unwrap();
        assert_eq!((g.turns, g.sure()), (1, Some(1)));
        let g = read(&[1.0, 1.0, 1.0, 1.2]).unwrap();
        assert_eq!((g.turns, g.sure()), (3, None));
        assert!(read(&[1.0; 3]).is_err());
        assert!(read(&[1.0, f32::NAN, 0.0, 0.0]).is_err());
    }

    #[test]
    fn the_input_is_the_middle_of_the_picture_of_any_size() {
        for (w, h) in [(1024, 200), (100, 700), (1, 1)] {
            let mut img = Image::new(w, h);
            for y in 0..h {
                for x in 0..w {
                    let v = if x * 2 < w { 65535 } else { 0 };
                    img.row_mut(y)[x * 3..x * 3 + 3].fill(v);
                }
            }
            let v = input(&img);
            let red = |x: usize, y: usize| v[y * SIDE + x] * SPREAD[0] + MEAN[0];
            assert!(red(0, SIDE / 2) > 0.99, "{w}x{h}");
            if w > 1 {
                assert!(red(SIDE - 1, SIDE / 2) < 0.01, "{w}x{h}");
            }
        }
    }

    /// The real model on real scans: `FLEXDRUM_ROTATE_MODEL` is its file, `FLEXDRUM_ROTATE_SCANS`
    /// a folder of 3F files. Prints the guess for each at all four rotations.
    #[test]
    #[ignore]
    fn real_scans() {
        let var = |k: &str| std::path::PathBuf::from(std::env::var_os(k).expect(k));
        let dir = std::env::temp_dir().join(format!("flexdrum-rotate-{}", std::process::id()));
        use_dir(&dir);
        install(&std::fs::read(var("FLEXDRUM_ROTATE_MODEL")).unwrap()).unwrap();
        let mut scans: Vec<_> = (std::fs::read_dir(var("FLEXDRUM_ROTATE_SCANS")).unwrap())
            .map(|f| f.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "fff"))
            .collect();
        scans.sort();
        for path in scans {
            let doc = ScanDocument::open(&path).unwrap();
            let view = doc.image.load().unwrap().downscale(2048);
            let mut said = Vec::new();
            for t in 0..4 {
                let s = Orient::IDENTITY.rotated(t).apply_to(doc.current());
                let start = std::time::Instant::now();
                let g = guess(&doc, &view, &s).unwrap();
                said.push((
                    (i64::from(g.turns) + t).rem_euclid(4) * 90,
                    (g.confidence * 100.0).round(),
                    start.elapsed().as_millis(),
                ));
            }
            println!("{}: {said:?}", path.file_name().unwrap().display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
