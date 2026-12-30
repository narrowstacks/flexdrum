//! Standard Flextight holders/frames of the protocol 2 models, the 848's first, extracted from FlexColor 4.8.13
//! `_kStdFrameTable` (i386 0x908620, 60-byte rows whose model mask has bit 0x10).
//! Lengths are cm. The 848 (CCD type 1, scanner mode 1) uses `width_mode1` as the frame width
//! (`CFrameManager::GetFrameWidth` 0x2deef4).

use crate::model::Model;

mod protocol1;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Frame {
    pub id: i32,
    pub name: &'static str,
    /// FlexColor frame model / holder ids (CFrame +0x0c, +0x40).
    pub model: i32,
    pub holder: i32,
    pub reflective: bool,
    /// Frame category (CFrame +0x38): 0 film, 2/3 slide variants, 4 reflective.
    pub category: i32,
    /// CFrame +0x10..+0x1c, partly decoded: aux[1] is the Y offset of the first aperture.
    pub aux: [f32; 4],
    pub width_mode0: f32,
    pub width_mode1: f32,
    pub height: f32,
}

/// A frame name read from elsewhere (a network peer): the standard frame's own name, or one
/// kept for the rest of the run. Each distinct name is kept once.
pub fn intern_name(name: &str) -> &'static str {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    if let Some(n) = Model::ALL
        .into_iter()
        .flat_map(for_model)
        .find(|f| f.name == name)
        .map(|f| f.name)
    {
        return n;
    }
    static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut names = NAMES.get_or_init(Mutex::default).lock().unwrap();
    if let Some(n) = names.get(name) {
        return n;
    }
    let n: &'static str = Box::leak(name.to_owned().into_boxed_str());
    names.insert(n);
    n
}

/// A [`Frame`] as read; its name is interned.
#[derive(serde::Deserialize)]
struct OwnedFrame {
    id: i32,
    name: String,
    model: i32,
    holder: i32,
    reflective: bool,
    category: i32,
    aux: [f32; 4],
    width_mode0: f32,
    width_mode1: f32,
    height: f32,
}

impl<'de> serde::Deserialize<'de> for Frame {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Frame, D::Error> {
        let f = <OwnedFrame as serde::Deserialize>::deserialize(d)?;
        Ok(Frame {
            id: f.id,
            name: intern_name(&f.name),
            model: f.model,
            holder: f.holder,
            reflective: f.reflective,
            category: f.category,
            aux: f.aux,
            width_mode0: f.width_mode0,
            width_mode1: f.width_mode1,
            height: f.height,
        })
    }
}

pub const FRAMES_848: &[Frame] = &[
    Frame {
        id: 41,
        name: "24x36 / 36x24",
        model: 1,
        holder: 41,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 3.7998],
        width_mode0: 6.344,
        width_mode1: 4.06,
        height: 8.5,
    },
    Frame {
        id: 8,
        name: "36x24",
        model: 1,
        holder: 41,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 3.7998],
        width_mode0: 6.344,
        width_mode1: 4.06,
        height: 2.9,
    },
    Frame {
        id: 0,
        name: "24x36",
        model: 0,
        holder: 41,
        reflective: false,
        category: 0,
        aux: [0.0, 4.5, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 3.222,
        height: 4.0,
    },
    Frame {
        id: 32,
        name: "24x36 HiRes",
        model: 13,
        holder: 41,
        reflective: false,
        category: 0,
        aux: [0.0, 4.5, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 2.5374,
        height: 4.0,
    },
    Frame {
        id: 35,
        name: "24x65",
        model: 0,
        holder: 35,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 3.222,
        height: 7.1,
    },
    Frame {
        id: 9,
        name: "24x36x2",
        model: 0,
        holder: -1,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 3.222,
        height: 8.0,
    },
    Frame {
        id: 10,
        name: "24x36x4",
        model: 0,
        holder: 10,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 3.222,
        height: 15.5,
    },
    Frame {
        id: 36,
        name: "24x36x6",
        model: 0,
        holder: 36,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 3.222,
        height: 23.2,
    },
    Frame {
        id: 57,
        name: "24x65 HiRes",
        model: 0,
        holder: 35,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 2.5374,
        height: 7.1,
    },
    Frame {
        id: 58,
        name: "24x36x2 HiRes",
        model: 0,
        holder: -1,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 2.5374,
        height: 8.0,
    },
    Frame {
        id: 59,
        name: "24x36x4 HiRes",
        model: 0,
        holder: 10,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 2.5374,
        height: 15.5,
    },
    Frame {
        id: 60,
        name: "24x36x6 HiRes",
        model: 0,
        holder: 36,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 3.1665, 3.1665],
        width_mode0: 3.524,
        width_mode1: 2.5374,
        height: 23.2,
    },
    Frame {
        id: 33,
        name: "36x24x5",
        model: 1,
        holder: 33,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 3.7998],
        width_mode0: 6.344,
        width_mode1: 4.06,
        height: 17.6,
    },
    Frame {
        id: 31,
        name: "35 mm Slide",
        model: 31,
        holder: 31,
        reflective: false,
        category: 2,
        aux: [0.0, 1.65, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 4.06,
        height: 4.1,
    },
    Frame {
        id: 61,
        name: "60 mm Slide",
        model: 61,
        holder: 61,
        reflective: false,
        category: 2,
        aux: [0.0, 0.15, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 6.1,
    },
    Frame {
        id: 30,
        name: "45x60",
        model: 1,
        holder: 30,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 5.075,
        height: 6.45,
    },
    Frame {
        id: 55,
        name: "60x60 / 60x45",
        model: 1,
        holder: 55,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 11.4,
    },
    Frame {
        id: 1,
        name: "60x60",
        model: 1,
        holder: 55,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 6.45,
    },
    Frame {
        id: 26,
        name: "60x45",
        model: 1,
        holder: 55,
        reflective: false,
        category: 0,
        aux: [0.0, 6.5, 0.0, 1.0],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 5.0,
    },
    Frame {
        id: 40,
        name: "60x60x2",
        model: 1,
        holder: 40,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 12.6,
    },
    Frame {
        id: 3,
        name: "60x70",
        model: 1,
        holder: 3,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 7.8,
    },
    Frame {
        id: 37,
        name: "60x80",
        model: 1,
        holder: 37,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 8.4,
    },
    Frame {
        id: 6,
        name: "60x90",
        model: 1,
        holder: 6,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 9.8,
    },
    Frame {
        id: 7,
        name: "60x120",
        model: 1,
        holder: 7,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 12.45,
    },
    Frame {
        id: 34,
        name: "60x170",
        model: 1,
        holder: 34,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 17.7,
    },
    Frame {
        id: 11,
        name: "60x60x3",
        model: 1,
        holder: 11,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 6.333, 6.333],
        width_mode0: 6.344,
        width_mode1: 6.344,
        height: 18.85,
    },
    Frame {
        id: 38,
        name: "90x120",
        model: 2,
        holder: 38,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 9.499, 9.499],
        width_mode0: 9.95,
        width_mode1: 8.458,
        height: 12.0,
    },
    Frame {
        id: 2,
        name: "4\"x5\"",
        model: 2,
        holder: 2,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 9.499, 9.499],
        width_mode0: 11.278,
        width_mode1: 9.95,
        height: 12.6,
    },
    Frame {
        id: 12,
        name: "120x170",
        model: 12,
        holder: 12,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 12.666, 12.666],
        width_mode0: 14.097,
        width_mode1: 12.687,
        height: 17.9,
    },
    Frame {
        id: 5,
        name: "4\"x6\" Reflective",
        model: 5,
        holder: 5,
        reflective: true,
        category: 0,
        aux: [0.0, 0.0, 9.499, 9.499],
        width_mode0: 11.278,
        width_mode1: 9.95,
        height: 15.5,
    },
    Frame {
        id: 4,
        name: "A4",
        model: 4,
        holder: 4,
        reflective: true,
        category: 4,
        aux: [0.0, 0.0, 21.59, 21.59],
        width_mode0: 21.145,
        width_mode1: 21.145,
        height: 30.0,
    },
    Frame {
        id: 13,
        name: "Transmission",
        model: 13,
        holder: -1,
        reflective: false,
        category: 0,
        aux: [0.0, 0.0, 0.0, 12.666],
        width_mode0: 0.0,
        width_mode1: 21.145,
        height: 25.0,
    },
];

/// Width of the 2848's own 24x36: its optics stop at 6800 dpi.
const WIDTH_24X36_2848: f32 = 2.9852;

/// Whether a protocol 2 scanner other than the 848 and the 343 has the 848's frame `f` (the
/// model mask at +0x30). The slide feeder's frames (949, X5) are left out: the driver cannot
/// run the feeder.
fn shares(model: Model, f: &Frame) -> bool {
    let high_res = f.width_mode1 < 2.6;
    let slide = f.category == 2;
    match (model, f.id) {
        (Model::F646, _) => !high_res && !slide,
        (Model::X1, _) => !high_res && !f.reflective,
        // 120x170 is wider than their 9.95 cm.
        (Model::F949 | Model::X5, 12) => false,
        (Model::F949 | Model::X5, _) => true,
        // No 24x36x6, and no free "Transmission" frame.
        (Model::F2848, 36 | 13) => false,
        (Model::F2848, _) => !high_res && !slide && !f.reflective,
        _ => false,
    }
}

/// The standard frames `model` can scan, in FlexColor's order. `width_mode1` is the width that
/// model uses. Empty for a model whose frames are not known here yet.
pub fn for_model(model: Model) -> &'static [Frame] {
    use std::sync::LazyLock;
    static SHARED: LazyLock<Vec<(Model, Vec<Frame>)>> = LazyLock::new(|| {
        [Model::F646, Model::X1, Model::F949, Model::X5, Model::F2848]
            .into_iter()
            .map(|m| {
                let mut frames: Vec<Frame> = FRAMES_848
                    .iter()
                    .filter(|f| shares(m, f))
                    .copied()
                    .collect();
                if m == Model::F2848 {
                    for f in frames.iter_mut().filter(|f| f.id == 0) {
                        f.width_mode1 = WIDTH_24X36_2848;
                    }
                }
                (m, frames)
            })
            .collect()
    });
    match model {
        Model::F848 => FRAMES_848,
        // The Photo's holders, on the same fixed optics.
        Model::F343 => protocol1::HOLDERS_343,
        Model::Photo => protocol1::PHOTO,
        Model::Precision
        | Model::Precision2
        | Model::Precision3
        | Model::Progression
        | Model::Progression3 => protocol1::zooming(model),
        _ => SHARED
            .iter()
            .find(|(m, _)| *m == model)
            .map_or(&[], |(_, f)| f),
    }
}

/// The standard frame with FlexColor's id `id`: the 848's when it has one, else another model's.
pub fn by_id(id: i32) -> Option<Frame> {
    std::iter::once(Model::F848)
        .chain(Model::ALL)
        .flat_map(for_model)
        .find(|f| f.id == id)
        .copied()
}

/// The standard frame of `model` named `name`, ignoring case.
pub fn by_name(model: Model, name: &str) -> Option<Frame> {
    for_model(model)
        .iter()
        .find(|f| f.name.eq_ignore_ascii_case(name))
        .copied()
}

/// Format groups for frame lists, in display order.
pub const FORMAT_GROUPS: [&str; 6] = [
    "35 mm",
    "Medium format",
    "Large format",
    "Slides",
    "Reflective",
    "Other",
];

/// Which format group a frame belongs to.
pub fn format_group(f: &Frame) -> &'static str {
    if f.reflective || f.category == 4 {
        "Reflective"
    } else if f.category == 2 {
        "Slides"
    } else if matches!(f.id, 13 | 16) {
        "Other"
    } else if f.name.starts_with("24x") || f.name.starts_with("36x") {
        "35 mm"
    } else if matches!(f.id, 38 | 2 | 12) {
        "Large format"
    } else {
        "Medium format"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts and exceptions as FlexColor's frame table has them.
    #[test]
    fn each_model_has_its_own_frames() {
        let has = |m: Model, id: i32| for_model(m).iter().any(|f| f.id == id);
        for (model, without) in [
            (Model::F646, &[32, 57, 58, 59, 60, 31, 61][..]),
            (Model::X1, &[32, 57, 58, 59, 60, 5, 4]),
            (Model::F949, &[12]),
            (Model::X5, &[12]),
            (Model::F2848, &[32, 57, 58, 59, 60, 31, 61, 5, 4, 36, 13]),
        ] {
            for f in FRAMES_848 {
                assert_eq!(
                    has(model, f.id),
                    !without.contains(&f.id),
                    "{model:?} {f:?}"
                );
            }
        }
        assert_eq!(for_model(Model::F343).len(), 15);
        assert!(for_model(Model::RF).is_empty());
        let small = by_name(Model::F2848, "24x36").unwrap();
        assert_eq!(crate::optics::take_one_dpi(small.width_mode1), 6800.0);
        assert_eq!(by_id(0).unwrap().width_mode1, 3.222);
    }
}
