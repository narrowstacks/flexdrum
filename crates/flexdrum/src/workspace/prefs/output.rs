//! The Output pane of Settings, with the scanner input profile it offers.

use flexdrum_imaging::dng::DngContent;
use flexdrum_imaging::document::Rounding8;
use flexdrum_imaging::export::{Format, OutputSharpening};
use flexdrum_imaging::icc::{GrayOutput, InputProfile, OutputSpace, ProfileOrigin};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::model::{load_input_profile, user_profile_path};
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::widgets::{segment, segmented, tool_button};
use crate::workspace::Workspace;
use crate::workspace::pick::{PickKind, pick_path};
use crate::workspace::testid::tid;

/// Long edges offered for exports, in pixels (`None`: full size).
pub const EXPORT_SIZES: [Option<u32>; 6] = [
    None,
    Some(1600),
    Some(2048),
    Some(3000),
    Some(4096),
    Some(6000),
];

/// Export quality range and step in Settings.
const QUALITY: (u8, u8, u8) = (10, 100, 5);

/// Test id part for an export format.
fn format_id(f: Format) -> &'static str {
    match f {
        Format::Tiff => "tiff",
        Format::Jpeg => "jpeg",
        Format::Png => "png",
        Format::WebP => "webp",
        Format::Avif => "avif",
        Format::Dng => "dng",
    }
}

/// What the Format row says about the chosen format.
fn format_note(f: Format) -> &'static str {
    match f {
        Format::Tiff => "Lossless, any size; written in bands to keep memory low.",
        Format::Jpeg => "8-bit, for sharing and the web. At most 65535 pixels a side.",
        Format::Png => "Lossless, 8 or 16-bit.",
        Format::WebP => {
            "8-bit, for the web. At most 16383 pixels a side; gray images are written as RGB."
        }
        Format::Avif => {
            "For the web; always sRGB (whatever the color space below), gray images as RGB. \
             Slow to encode."
        }
        Format::Dng => {
            "Linear DNG for raw editors: the scan's own data with color matrices from the scanner \
             profile. Not resized, sharpened or converted."
        }
    }
}

/// Test id part for an output space.
fn space_id(o: OutputSpace) -> &'static str {
    match o {
        OutputSpace::Unconverted => "none",
        OutputSpace::Srgb => "srgb",
        OutputSpace::AdobeRgb => "adobe",
        OutputSpace::ProPhoto => "prophoto",
        OutputSpace::DisplayP3 => "p3",
    }
}

fn gray_id(g: GrayOutput) -> &'static str {
    match g {
        GrayOutput::Unconverted => "none",
        GrayOutput::Gamma18 => "18",
        GrayOutput::Gamma22 => "22",
        GrayOutput::Srgb => "srgb",
    }
}

impl Workspace {
    /// Asks for an ICC file, checks it, and keeps a copy as the scanner profile.
    fn choose_input_profile(&mut self, cx: &mut Context<Self>) {
        pick_path(cx, PickKind::Files, "Use profile", |w, path, cx| {
            w.status = match w.use_input_profile(&path) {
                Ok(name) => format!("Scanner profile: {name}"),
                Err(e) => format!("Could not use {}: {e}", path.display()),
            };
            w.view_color_changed(cx);
            cx.notify();
        });
    }

    /// Copies a valid input profile into the config folder and uses it.
    pub(in crate::workspace) fn use_input_profile(
        &mut self,
        path: &std::path::Path,
    ) -> Result<String, String> {
        InputProfile::from_file(path).map_err(|e| e.to_string())?;
        let dest = user_profile_path();
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::copy(path, &dest).map_err(|e| e.to_string())?;
        let p = InputProfile::from_file(&dest).map_err(|e| e.to_string())?;
        let name = p.name().to_string();
        self.input_profile = std::sync::Arc::new(p);
        Ok(name)
    }

    fn forget_input_profile(&mut self, cx: &mut Context<Self>) {
        let _ = std::fs::remove_file(user_profile_path());
        self.input_profile = std::sync::Arc::new(load_input_profile());
        self.status = format!("Scanner profile: {}", self.input_profile.name());
        self.view_color_changed(cx);
        cx.notify();
    }

    pub(super) fn output_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = self.settings.clone();

        let mut space = segmented(cx);
        for o in OutputSpace::ALL {
            space = space.child(
                segment(
                    SharedString::from(format!("pref-space-{}", space_id(o))),
                    o.label(),
                    None,
                    s.output_space == o,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.output_space = o;
                    this.save_settings(cx)
                })),
            );
        }
        let mut gray_space = segmented(cx);
        for g in GrayOutput::ALL {
            gray_space = gray_space.child(
                segment(
                    SharedString::from(format!("pref-gray-{}", gray_id(g))),
                    g.label(),
                    None,
                    s.gray_output == g,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.gray_output = g;
                    this.save_settings(cx)
                })),
            );
        }

        let spec = s.export.clone();
        let mut format = segmented(cx);
        for f in Format::ALL {
            format = format.child(
                segment(
                    SharedString::from(format!("pref-format-{}", format_id(f))),
                    f.label(),
                    None,
                    spec.format == f,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.format = f;
                    this.save_settings(cx)
                })),
            );
        }
        let mut bits = segmented(cx);
        for b in spec.format.bit_depths().iter().copied() {
            bits = bits.child(
                segment(
                    SharedString::from(format!("pref-bits-{b}")),
                    &format!("{b}-bit"),
                    None,
                    spec.bits() == b,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.bits = b;
                    this.save_settings(cx)
                })),
            );
        }
        let mut size = segmented(cx);
        for e in EXPORT_SIZES {
            let (id, label) = match e {
                None => ("full".to_string(), "Full size".to_string()),
                Some(px) => (px.to_string(), px.to_string()),
            };
            size = size.child(
                segment(
                    SharedString::from(format!("pref-size-{id}")),
                    &label,
                    None,
                    spec.long_edge == e,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.long_edge = e;
                    this.save_settings(cx)
                })),
            );
        }
        let mut out_sharpen = segmented(cx);
        for o in OutputSharpening::ALL {
            out_sharpen = out_sharpen.child(
                segment(
                    SharedString::from(format!("pref-out-sharpen-{}", o.label().to_lowercase())),
                    o.label(),
                    None,
                    spec.sharpening == o,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.sharpening = o;
                    this.save_settings(cx)
                })),
            );
        }
        let mut rounding = segmented(cx);
        for (r, label) in [(Rounding8::Round, "Round"), (Rounding8::Dither, "Dither")] {
            rounding = rounding.child(
                segment(
                    SharedString::from(format!("pref-rounding-{}", label.to_lowercase())),
                    label,
                    None,
                    s.export_rounding == r,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export_rounding = r;
                    this.save_settings(cx)
                })),
            );
        }
        let mut dng_content = segmented(cx);
        for (c, id, label) in [
            (DngContent::Scan, "scan", "Scan"),
            (DngContent::LinearPositive, "positive", "Linear positive"),
        ] {
            dng_content = dng_content.child(
                segment(
                    SharedString::from(format!("pref-dng-{id}")),
                    label,
                    None,
                    spec.dng_content == c,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.export.dng_content = c;
                    this.save_settings(cx)
                })),
            );
        }
        let rendered = spec.format.is_rendered();
        let eight_bit = rendered && spec.bits() == 8;

        let profile = self.input_profile.clone();
        let user_copy = profile.origin() == &ProfileOrigin::File(user_profile_path());
        let profile_note = match profile.origin() {
            ProfileOrigin::Approximate => {
                "FlexColor's Flextight X1 848 & 646 profile was not found, so the FlexColor engine's \
                 exports use Flexdrum's approximate profile. Choose the profile from your FlexColor \
                 install for the scanner's real colors."
                    .to_string()
            }
            ProfileOrigin::File(p) if user_copy => format!("Your copy, in {}", p.display()),
            ProfileOrigin::File(p) => format!("From {}", p.display()),
        };
        let profile_row = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_role(TextRole::Body, cx)
                    .child(profile.name().to_string()),
            )
            .child(tid(
                "pref-choose-profile",
                tool_button(
                    "pref-choose-profile",
                    IconName::FolderOpen,
                    "Choose scanner profile...",
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_input_profile(cx))),
            ))
            .when(user_copy, |d| {
                d.child(tid(
                    "pref-forget-profile",
                    tool_button(
                        "pref-forget-profile",
                        IconName::RotateCcw,
                        "Stop using this profile",
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.forget_input_profile(cx))),
                ))
            });
        let profile_note = div()
            .text_role(TextRole::Caption, cx)
            .text_color(if profile.is_approximate() {
                p.warn
            } else {
                p.muted
            })
            .child(profile_note)
            .into_any_element();

        let out = self.output_dir();
        let env_dir = std::env::var_os("FLEXDRUM_OUTPUT_DIR").is_some();
        let folder = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_role(TextRole::Body, cx)
                    .child(out.display().to_string()),
            )
            .child(tid(
                "pref-choose-dir",
                tool_button("pref-choose-dir", IconName::FolderCog, "Choose folder...")
                    .on_click(cx.listener(|this, _, _, cx| this.choose_output_dir(cx))),
            ))
            .child(tid(
                "pref-reveal-dir",
                tool_button(
                    "pref-reveal-dir",
                    IconName::FolderOpen,
                    "Show in file browser",
                )
                .on_click(cx.listener(|this, _, _, cx| this.reveal_output(cx))),
            ));
        let folder_note = env_dir.then(|| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.warn)
                .child("FLEXDRUM_OUTPUT_DIR is set and overrides this folder.")
                .into_any_element()
        });
        div()
            .v_flex()
            .child(Self::pref_group("Files", cx))
            .child(Self::pref_row("Folder", folder, folder_note, cx))
            .child(Self::pref_row(
                "3F files",
                Self::pref_check(
                    "pref-max-compat",
                    "Maximum FlexColor compatibility",
                    s.max_flexcolor_compat,
                    |s| s.max_flexcolor_compat = !s.max_flexcolor_compat,
                    cx,
                ),
                Some(Self::note(
                    "Also write binary settings for FlexColor versions older than 4.x \
                     (FlexColor 3F saves only).",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("File names", cx))
            .child(self.name_rows(cx))
            .child(Self::pref_group("Export", cx))
            .child(Self::pref_row(
                "Format",
                format,
                Some(Self::note(format_note(spec.format), cx)),
                cx,
            ))
            .when(spec.format == Format::Dng, |d| {
                d.child(Self::pref_row(
                    "Negatives",
                    dng_content,
                    Some(Self::note(
                        "Scan: the raw negative, to invert in the raw editor. Linear positive: \
                         the Print or Flat engine's inversion before its tone curve. Slides are \
                         always the scan.",
                        cx,
                    )),
                    cx,
                ))
            })
            .when(spec.format.bit_depths().len() > 1, |d| {
                d.child(Self::pref_row("Bit depth", bits, None, cx))
            })
            .when(spec.format.has_quality(), |d| {
                d.child(Self::pref_row(
                    "Quality",
                    self.quality_stepper(cx),
                    None,
                    cx,
                ))
            })
            .when(eight_bit, |d| {
                d.child(Self::pref_row(
                    "8-bit samples",
                    rounding,
                    Some(Self::note(
                        "Dither adds a fine fixed pattern that hides banding in smooth skies.",
                        cx,
                    )),
                    cx,
                ))
            })
            .when(rendered, |d| {
                d.child(Self::pref_row(
                    "Long edge",
                    size,
                    Some(Self::note(
                        "Resized in linear light; smaller images are never enlarged.",
                        cx,
                    )),
                    cx,
                ))
                .child(Self::pref_row(
                    "Output sharpening",
                    out_sharpen,
                    Some(Self::note(
                        "For the export's own size, after resizing; separate from the image's \
                         sharpening.",
                        cx,
                    )),
                    cx,
                ))
            })
            .when(spec.format == Format::Tiff, |d| {
                d.child(Self::pref_row(
                    "TIFF compression",
                    Self::pref_check(
                        "pref-compress",
                        "Compress exports (lossless Deflate)",
                        s.compress_exports,
                        |s| s.compress_exports = !s.compress_exports,
                        cx,
                    ),
                    None,
                    cx,
                ))
            })
            .child(Self::pref_row(
                "Location",
                Self::pref_check(
                    "pref-gps",
                    "Write GPS coordinates",
                    spec.gps,
                    |s| s.export.gps = !s.export.gps,
                    cx,
                ),
                Some(Self::note(
                    "Roll and frame details go into every export; coordinates only with this on.                      Place names are always written.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row(
                "Round-trip editing",
                Self::pref_check(
                    "pref-link-exports",
                    "Link exports to their scan",
                    s.link_exports,
                    |s| s.link_exports = !s.link_exports,
                    cx,
                ),
                Some(Self::note(
                    "Off: exports are plain files. On: a TIFF, JPEG, PNG or WebP carries (AVIF \
                     gets a small .xmp file beside it) the scan it came from and its setting, so \
                     opening it here brings the scan back and Update Export rewrites it. Files \
                     already linked keep working either way.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_group("Color", cx))
            .child(Self::pref_row(
                "Color space",
                space,
                Some(Self::note(
                    "Exports are converted and carry the profile. The FlexColor engine starts \
                     from the scanner profile; Print and Flat start from sRGB.",
                    cx,
                )),
                cx,
            ))
            .child(Self::pref_row("Gray images", gray_space, None, cx))
            .child(Self::pref_row(
                "Scanner profile",
                profile_row,
                Some(profile_note),
                cx,
            ))
    }

    fn quality_stepper(&self, cx: &mut Context<Self>) -> Div {
        let q = self.settings.export.quality();
        div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-quality-less",
                tool_button("pref-quality-less", IconName::Minus, "Lower quality")
                    .disabled(q <= QUALITY.0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_quality(-1, cx))),
            ))
            .child(
                div()
                    .w(px(64.))
                    .text_role(TextRole::Body, cx)
                    .numeric()
                    .text_center()
                    .child(q.to_string()),
            )
            .child(tid(
                "pref-quality-more",
                tool_button("pref-quality-more", IconName::Plus, "Higher quality")
                    .disabled(q >= QUALITY.1)
                    .on_click(cx.listener(|this, _, _, cx| this.step_quality(1, cx))),
            ))
    }

    fn step_quality(&mut self, by: i32, cx: &mut Context<Self>) {
        let (lo, hi, step) = QUALITY;
        let q = i32::from(self.settings.export.quality()) + by * i32::from(step);
        self.settings.export.quality = q.clamp(i32::from(lo), i32::from(hi)) as u8;
        self.save_settings(cx);
    }
}
