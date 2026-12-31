//! Selective paste: which groups of a setting move from one document to another.
//!
//! The groups mirror FlexColor's grouping of `ImageCorrection` keys (`EncodePartTo`, see
//! docs/re/3f-format.md §7.2). A preview's crops live outside the setting (they are the
//! window's), so the setting level here leaves `Crop` alone and the caller handles it. A scan's
//! own crop is in its image description and belongs to that scan: it never moves.

use plist::Value;

use crate::develop::{
    DUST_DETECTOR_KEY, DUST_FILL_KEY, ENGINE_KEY, GRAIN_KEY, GRAY_MIX_KEY, LEVELS_KEY, LUT_KEY,
    NOISE_KEY, SHARPEN_KEY, SKEW_KEY,
};
use crate::settings::{ImageDescription, ImageSetting};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteGroup {
    /// Brightness, contrast, curves, levels and gamma.
    Tone,
    /// Saturation, color correction and the LUT.
    Color,
    /// Film type, the negative engine and its look.
    Engine,
    /// Sharpening and noise reduction.
    Sharpening,
    /// Dust repair and grain filter.
    Dust,
    /// A preview's crops.
    Crop,
    /// Rotation, mirroring and fine rotation.
    Orientation,
}

impl PasteGroup {
    pub const ALL: [PasteGroup; 7] = [
        PasteGroup::Tone,
        PasteGroup::Color,
        PasteGroup::Engine,
        PasteGroup::Sharpening,
        PasteGroup::Dust,
        PasteGroup::Crop,
        PasteGroup::Orientation,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PasteGroup::Tone => "Tone",
            PasteGroup::Color => "Color",
            PasteGroup::Engine => "Film and conversion",
            PasteGroup::Sharpening => "Sharpening and noise",
            PasteGroup::Dust => "Dust and grain",
            PasteGroup::Crop => "Crops",
            PasteGroup::Orientation => "Orientation",
        }
    }

    /// A one-line account of what the group holds.
    pub fn detail(self) -> &'static str {
        match self {
            PasteGroup::Tone => "Brightness, contrast, curves, levels, gamma",
            PasteGroup::Color => "Saturation, color correction and LUT",
            PasteGroup::Engine => "Film type, conversion, exposure and balance",
            PasteGroup::Sharpening => "Unsharp mask, modern sharpener and noise reduction",
            PasteGroup::Dust => "Dust repair and the grain filter",
            PasteGroup::Crop => "The crops drawn on a preview, as fractions of the frame",
            PasteGroup::Orientation => "Rotation, mirroring and straightening",
        }
    }

    /// The short name for test ids and the command line.
    pub fn slug(self) -> &'static str {
        match self {
            PasteGroup::Tone => "tone",
            PasteGroup::Color => "color",
            PasteGroup::Engine => "engine",
            PasteGroup::Sharpening => "sharpening",
            PasteGroup::Dust => "dust",
            PasteGroup::Crop => "crop",
            PasteGroup::Orientation => "orientation",
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// A set of paste groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteGroups(u8);

impl PasteGroups {
    pub const NONE: PasteGroups = PasteGroups(0);

    /// What the sheet starts with: the look of a picture. Crops and orientation belong to the
    /// frame, so they are opt-in.
    pub fn look() -> PasteGroups {
        PasteGroups::NONE
            .with(PasteGroup::Tone, true)
            .with(PasteGroup::Color, true)
            .with(PasteGroup::Engine, true)
            .with(PasteGroup::Sharpening, true)
            .with(PasteGroup::Dust, true)
    }

    pub fn contains(self, g: PasteGroup) -> bool {
        self.0 & g.bit() != 0
    }

    pub fn with(self, g: PasteGroup, on: bool) -> PasteGroups {
        if on {
            PasteGroups(self.0 | g.bit())
        } else {
            PasteGroups(self.0 & !g.bit())
        }
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The groups in the set, in sheet order.
    pub fn iter(self) -> impl Iterator<Item = PasteGroup> {
        PasteGroup::ALL
            .into_iter()
            .filter(move |g| self.contains(*g))
    }

    /// "Tone, Color" for a status line.
    pub fn summary(self) -> String {
        let names: Vec<_> = self.iter().map(|g| g.label().to_lowercase()).collect();
        names.join(", ")
    }
}

/// Copies the named correction keys from one correction to another.
macro_rules! copy_keys {
    ($src:expr, $dst:expr, $($f:ident),*) => { $( $dst.$f = $src.$f.clone(); )* };
}

/// `onto` with the keys of the setting-borne groups in `groups` taken from `from`. A key `from`
/// lacks is cleared in the result, so the group ends up as the source has it. `Crop` is a
/// preview's crops, which are not in the setting, and is ignored here; `onto` keeps its own crop.
pub fn paste_groups(from: &ImageSetting, onto: &ImageSetting, groups: PasteGroups) -> ImageSetting {
    let mut s = onto.clone();
    let (src, dst) = (&from.correction, &mut s.correction);
    if groups.contains(PasteGroup::Tone) {
        copy_keys!(
            src,
            dst,
            apply_sliders,
            brightness,
            contrast,
            lightness,
            apply_curves,
            gradations,
            dot_color,
            end_points,
            apply_histogram,
            highlight,
            shadow,
            gray,
            gamma,
            threshold,
            auto_highlight,
            auto_shadow,
            remove_cast_highlight,
            remove_cast_shadow,
            enhanced_shadow
        );
    }
    if groups.contains(PasteGroup::Color) {
        copy_keys!(src, dst, saturation, apply_cc, color_corr);
    }
    if groups.contains(PasteGroup::Engine) {
        copy_keys!(src, dst, film_type, mode, convert);
    }
    if groups.contains(PasteGroup::Sharpening) {
        copy_keys!(
            src,
            dst,
            apply_usm,
            usm_amount,
            usm_radius,
            usm_noise_limit,
            usm_dark_limit,
            usm_col_factor,
            apply_color_noise,
            color_noise_radius
        );
    }
    if groups.contains(PasteGroup::Dust) {
        copy_keys!(src, dst, apply_dust, dust_level);
    }
    if groups.contains(PasteGroup::Tone) {
        copy_extra(from, &mut s, &[LEVELS_KEY]);
    }
    if groups.contains(PasteGroup::Engine) {
        copy_extra(from, &mut s, &[ENGINE_KEY, GRAY_MIX_KEY]);
    }
    if groups.contains(PasteGroup::Color) {
        copy_extra(from, &mut s, &[LUT_KEY]);
    }
    if groups.contains(PasteGroup::Sharpening) {
        copy_extra(from, &mut s, &[SHARPEN_KEY, NOISE_KEY]);
    }
    if groups.contains(PasteGroup::Dust) {
        copy_extra(from, &mut s, &[GRAIN_KEY, DUST_DETECTOR_KEY, DUST_FILL_KEY]);
    }
    if groups.contains(PasteGroup::Orientation) {
        let (rotation, mirror) = from
            .description
            .as_ref()
            .map_or((None, None), |d| (d.rotation, d.mirror));
        if rotation.is_some() || mirror.is_some() || s.description.is_some() {
            let d = s.description.get_or_insert_with(ImageDescription::default);
            d.rotation = rotation;
            d.mirror = mirror;
        }
        copy_extra(from, &mut s, &[SKEW_KEY]);
    }
    s
}

/// Sets or removes each of `keys` in `onto.extra` as `from` has it.
fn copy_extra(from: &ImageSetting, onto: &mut ImageSetting, keys: &[&str]) {
    for key in keys {
        match from.extra.get(*key) {
            Some(v) => onto.extra.insert((*key).into(), Value::clone(v)),
            None => onto.extra.remove(*key),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop;
    use crate::settings::ImageCorrection;

    fn base() -> ImageSetting {
        ImageSetting::new("a", ImageCorrection::color_negative())
    }

    /// A setting with every grouped key moved off the default.
    fn edited() -> ImageSetting {
        let mut s = base();
        let c = &mut s.correction;
        c.brightness = Some(12);
        c.contrast = Some(-7);
        c.saturation = Some(9);
        c.usm_amount = Some(150);
        c.apply_usm = Some(true);
        c.apply_dust = Some(true);
        c.dust_level = Some(80);
        s.extra.insert(LUT_KEY.into(), Value::String("x".into()));
        develop::set_skew(&mut s, 1.5);
        s.description = Some(ImageDescription {
            rotation: Some(1),
            mirror: Some(true),
            ..Default::default()
        });
        s
    }

    #[test]
    fn tone_moves_tone_and_leaves_the_rest() {
        let (from, onto) = (edited(), base());
        let out = paste_groups(&from, &onto, PasteGroups::NONE.with(PasteGroup::Tone, true));
        assert_eq!(out.correction.brightness, Some(12));
        assert_eq!(out.correction.contrast, Some(-7));
        assert_eq!(out.correction.saturation, onto.correction.saturation);
        assert_eq!(out.correction.usm_amount, onto.correction.usm_amount);
        assert_eq!(out.correction.apply_dust, onto.correction.apply_dust);
        assert_eq!(out.description, onto.description);
    }

    #[test]
    fn each_group_changes_only_its_own_keys() {
        let (from, onto) = (edited(), base());
        for g in PasteGroup::ALL {
            let out = paste_groups(&from, &onto, PasteGroups::NONE.with(g, true));
            let changed = |f: fn(&ImageSetting) -> String| f(&out) != f(&onto);
            let tone =
                changed(|s| format!("{:?}{:?}", s.correction.brightness, s.correction.contrast));
            let color =
                changed(|s| format!("{:?}{:?}", s.correction.saturation, s.extra.get(LUT_KEY)));
            let sharp =
                changed(|s| format!("{:?}{:?}", s.correction.usm_amount, s.correction.apply_usm));
            let dust = changed(|s| format!("{:?}", develop::dust(s)));
            let orient = changed(|s| format!("{:?}{}", s.description, develop::skew(s)));
            assert_eq!(tone, g == PasteGroup::Tone, "{g:?}");
            assert_eq!(color, g == PasteGroup::Color, "{g:?}");
            assert_eq!(sharp, g == PasteGroup::Sharpening, "{g:?}");
            assert_eq!(dust, g == PasteGroup::Dust, "{g:?}");
            assert_eq!(orient, g == PasteGroup::Orientation, "{g:?}");
        }
    }

    #[test]
    fn engine_carries_the_film_and_the_engine_choice() {
        let mut from = ImageSetting::new("p", ImageCorrection::positive());
        from.extra
            .insert(ENGINE_KEY.into(), Value::String("x".into()));
        let onto = base();
        let out = paste_groups(
            &from,
            &onto,
            PasteGroups::NONE.with(PasteGroup::Engine, true),
        );
        assert_eq!(develop::film(&out), develop::film(&from));
        assert!(out.extra.contains_key(ENGINE_KEY));
        // From a setting without the key, the key goes.
        let back = paste_groups(
            &onto,
            &out,
            PasteGroups::NONE.with(PasteGroup::Engine, true),
        );
        assert!(!back.extra.contains_key(ENGINE_KEY));
    }

    #[test]
    fn orientation_moves_rotation_mirror_and_skew() {
        let (from, onto) = (edited(), base());
        let out = paste_groups(
            &from,
            &onto,
            PasteGroups::NONE.with(PasteGroup::Orientation, true),
        );
        let d = out.description.as_ref().unwrap();
        assert_eq!((d.rotation, d.mirror), (Some(1), Some(true)));
        assert_eq!(develop::skew(&out), 1.5);
    }

    #[test]
    fn the_empty_set_and_crops_alone_change_nothing() {
        let (from, onto) = (edited(), base());
        assert_eq!(paste_groups(&from, &onto, PasteGroups::NONE), onto);
        let crop = PasteGroups::NONE.with(PasteGroup::Crop, true);
        assert_eq!(paste_groups(&from, &onto, crop), onto);
    }

    #[test]
    fn the_default_set_is_the_look() {
        let g = PasteGroups::look();
        assert!(g.contains(PasteGroup::Tone) && g.contains(PasteGroup::Dust));
        assert!(!g.contains(PasteGroup::Crop) && !g.contains(PasteGroup::Orientation));
        assert_eq!(
            g.summary(),
            "tone, color, film and conversion, sharpening and noise, dust and grain"
        );
    }
}
