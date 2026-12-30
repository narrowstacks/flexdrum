//! The frames of the protocol 1 scanners, from FlexColor 4.0.3's `kStdFrameTable` (704de360):
//! docs/re/protocol-1-scanners.md section 6. `width_mode1` is the width these scanners use, so
//! code that reads a frame need not know the model.

use std::sync::OnceLock;

use super::{FRAMES_848, Frame};
use crate::model::Model;
use crate::protocol1::reach_cm;

/// The Photo's optics are fixed: every frame is this wide, 35 mm film too.
const PHOTO_WIDTH_CM: f32 = 6.344;

#[rustfmt::skip] // one row per frame
const fn photo(id: i32, name: &'static str, model: i32, holder: i32, y: f32, height: f32, category: i32) -> Frame {
    Frame {
        id, name, model, holder, category, height,
        reflective: false,
        aux: [0.0, y, 0.0, 0.0],
        width_mode0: PHOTO_WIDTH_CM,
        width_mode1: PHOTO_WIDTH_CM,
    }
}

/// Category 1 is the long holder, with a drum start of its own. "Standard" is 18.4 cm in the
/// table, but FlexColor stops a category 0 scan at 17.2 cm (7043d5b0).
#[rustfmt::skip]
pub(super) const PHOTO: &[Frame] = &[
    photo(42, "24x36 / 36x24", 16, 42, 0.0, 8.5, 0),
    photo(29, "36x24", 16, 42, 0.0, 2.9, 0),
    photo(25, "24x36", 16, 42, 4.5, 4.0, 0),
    photo(46, "24x65", 16, 46, 0.0, 7.1, 0),
    photo(39, "24x36x4", 16, 39, 0.0, 15.5, 0),
    photo(55, "60x60 / 60x45", 1, 55, 0.0, 11.4, 0),
    photo(1, "60x60", 1, 55, 0.0, 6.45, 0),
    photo(26, "60x45", 1, 55, 6.5, 5.0, 0),
    photo(40, "60x60x2", 1, 40, 0.0, 12.6, 0),
    photo(43, "60x70 / 60x45", 1, 43, 0.0, 13.0, 0),
    photo(3, "60x70", 1, 43, 0.0, 7.8, 0),
    photo(56, "60x45 (60x70 holder)", 1, 43, 7.75, 5.2, 0),
    photo(37, "60x80", 1, 37, 0.0, 8.4, 0),
    photo(6, "60x90", 1, 6, 0.0, 9.8, 0),
    photo(27, "60x180", 27, 27, 0.0, 18.6, 1),
    photo(16, "Standard", 16, -1, 0.0, 17.2, 0),
];

/// The 343's frames: the Photo's without "Standard".
pub(super) const HOLDERS_343: &[Frame] = PHOTO.split_at(PHOTO.len() - 1).0;

/// The film frames of the Precision and Progression families: the 848's, as wide as `model`'s
/// sensor sees them. Left out are frames these scanners lack, prints (their white calibration
/// is stored by FlexColor, not made in the scan) and the slide mount (its own focus).
pub(super) fn zooming(model: Model) -> &'static [Frame] {
    static SETS: [OnceLock<Vec<Frame>>; 3] = [const { OnceLock::new() }; 3];
    let (set, width): (_, fn(&Frame) -> f32) = match model {
        // The 12 um sensor has a width of its own; the others use the 9 um one.
        Model::Precision => (0, |f| f.aux[2]),
        Model::Progression | Model::Progression3 => (2, |f| f.width_mode0),
        _ => (1, |f| f.width_mode0),
    };
    SETS[set].get_or_init(|| {
        FRAMES_848
            .iter()
            .filter(|f| !f.reflective && f.category == 0 && width(f) > 0.0)
            // The Progression has no holder for six 35 mm frames, and its drum turns less far.
            .filter(|f| f.height <= reach_cm(model, f.category))
            .map(|f| Frame {
                width_mode1: width(f),
                ..*f
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use crate::frames::for_model;
    use crate::model::{Model, Protocol};
    use crate::optics::native_dpi;

    #[test]
    fn every_older_scanner_has_its_frames_by_unique_names() {
        for m in Model::ALL {
            if m.protocol() != Protocol::One {
                continue;
            }
            let frames = for_model(m);
            assert!(frames.len() > 10, "{m:?}");
            for (i, f) in frames.iter().enumerate() {
                assert!(f.width_mode1 > 3.0 && !f.reflective, "{m:?} {}", f.name);
                assert!(
                    frames[..i].iter().all(|g| g.name != f.name && g.id != f.id),
                    "{m:?} {}",
                    f.name
                );
            }
        }
    }

    #[test]
    fn frames_give_the_resolutions_flexcolor_documents() {
        let dpi = |m, name| {
            let f = crate::frames::by_name(m, name).unwrap();
            native_dpi(m, f.width_mode1)
        };
        assert_eq!(dpi(Model::Photo, "24x36"), 3200.0);
        assert_eq!(dpi(Model::Photo, "60x60"), 3200.0);
        assert_eq!(dpi(Model::Precision, "60x60"), 2400.0);
        assert!((dpi(Model::Precision, "24x36") - 4800.0).abs() <= 1.0);
        assert_eq!(dpi(Model::Precision2, "24x36"), 5760.0);
        assert_eq!(dpi(Model::Precision3, "60x60"), 3200.0);
        assert_eq!(dpi(Model::Progression, "4\"x5\""), 1800.0);
    }
}
