//! The Output pane of Settings, with the scanner input profile it offers.

use flexdrum_imaging::dng::DngContent;
use flexdrum_imaging::document::Rounding8;
use flexdrum_imaging::export::{Format, OutputSharpening};
use flexdrum_imaging::icc::{GrayOutput, InputProfile, OutputSpace, ProfileOrigin};
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::model::{SizeMode, config_dir, load_input_profile, user_profile_path};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, palette};
use crate::units::Units;
use crate::widgets::{
    ButtonKind, ButtonSize, button, segment, segmented, select_chrome, select_content, tool_button,
};
use crate::workspace::Workspace;
use crate::workspace::pick::{PickKind, pick_path};
use crate::workspace::target;
use crate::workspace::testid::tid;

/// Percents of the scan's size offered for exports.
const PERCENTS: [u32; 4] = [10, 25, 50, 75];
/// Print long edges offered, in cm or inches, and the resolutions they are printed at.
const PRINT_CM: [u32; 5] = [10, 15, 20, 30, 40];
const PRINT_INCHES: [u32; 5] = [4, 6, 8, 12, 16];
const PRINT_PPI: [u32; 5] = [150, 240, 300, 360, 600];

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
        Format::Jxl => "jxl",
        Format::Avif => "avif",
        Format::Dng => "dng",
    }
}

/// What the Format row says about the chosen format.
fn format_note(f: Format) -> String {
    match f {
        Format::Tiff => t!("prefs-output-format-tiff-note"),
        Format::Jpeg => t!("prefs-output-format-jpeg-note"),
        Format::Png => t!("prefs-output-format-png-note"),
        Format::WebP => t!("prefs-output-format-webp-note"),
        Format::Jxl => t!("prefs-output-format-jxl-note"),
        Format::Avif => t!("prefs-output-format-avif-note"),
        Format::Dng => {
            t!("prefs-output-format-dng-note")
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
        OutputSpace::Custom(_) => "custom",
    }
}

fn gray_id(g: GrayOutput) -> &'static str {
    match g {
        GrayOutput::Unconverted => "none",
        GrayOutput::Gamma18 => "18",
        GrayOutput::Gamma22 => "22",
        GrayOutput::Srgb => "srgb",
        GrayOutput::Custom(_) => "custom",
    }
}

/// One line of the scanner profile menu, with a test id.
fn menu_row(id: String, label: String) -> PopupMenuItem {
    PopupMenuItem::element(move |_, cx| {
        let p = palette(cx);
        tid(
            id.clone(),
            div()
                .text_role_with(TextRole::Body, &p)
                .child(label.clone()),
        )
    })
}

impl Workspace {
    /// Asks for an ICC file, checks it, and keeps a copy as the scanner profile.
    fn choose_input_profile(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Files,
            &t!("prefs-viewer-use-profile"),
            |w, path, cx| {
                w.status = match w.use_input_profile(&path) {
                    Ok(name) => t!("status-scanner-profile", profile = name),
                    Err(e) => t!(
                        "status-display-profile-failed",
                        file = path.display().to_string(),
                        error = e
                    ),
                };
                w.view_color_changed(cx);
                cx.notify();
            },
        );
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

    /// The scanner profile in use, as a menu of the profiles made from target scans and of the way
    /// to make one.
    fn scanner_profile_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (this, now) = (cx.entity().downgrade(), self.input_profile.clone());
        let can_make = self.can_make_profile();
        let menu = select_chrome(
            button(
                "pref-scanner-profile",
                ButtonKind::Ghost,
                ButtonSize::Small,
                cx,
            ),
            false,
            cx,
        )
        .child(select_content(
            IconName::Palette,
            false,
            now.name().to_string(),
            cx,
        ))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            // Read as the menu opens: the folder has a file for each film at most.
            let made = target::available(&config_dir().scanner_profiles());
            let mut menu = menu.min_w(px(240.)).max_h(px(420.)).scrollable(true);
            let any = !made.is_empty();
            for (n, (path, profile)) in made.into_iter().enumerate() {
                let this = this.clone();
                menu = menu.item(
                    menu_row(format!("pref-made-{n}"), profile.name().to_string())
                        .checked(profile == *now)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |w, cx| w.choose_made_profile(&path, cx))
                                .ok();
                        }),
                );
            }
            if any {
                menu = menu.separator();
            }
            let label = if can_make {
                t!("prefs-output-make-profile")
            } else {
                t!("prefs-output-make-profile-no-scan")
            };
            let this = this.clone();
            menu.item(
                menu_row("pref-make-profile".into(), label)
                    .disabled(!can_make)
                    .on_click(move |_, window, cx| {
                        this.update(cx, |w, cx| {
                            w.close_sheet(window, cx);
                            if !w.target_on() {
                                w.toggle_target(cx);
                            }
                        })
                        .ok();
                    }),
            )
        });
        tid("pref-scanner-profile", menu)
    }

    fn choose_made_profile(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        self.status = match self.use_input_profile(path) {
            Ok(name) => t!("status-scanner-profile", profile = name),
            Err(e) => t!(
                "status-display-profile-failed",
                file = path.display().to_string(),
                error = e
            ),
        };
        self.view_color_changed(cx);
        cx.notify();
    }

    fn forget_input_profile(&mut self, cx: &mut Context<Self>) {
        let _ = std::fs::remove_file(user_profile_path());
        self.input_profile = std::sync::Arc::new(load_input_profile());
        self.status = t!(
            "status-scanner-profile",
            profile = self.input_profile.name()
        );
        self.view_color_changed(cx);
        cx.notify();
    }

    /// The export size rows: how the size is chosen, then that choice's own control.
    fn size_rows(&self, pixels: Div, cx: &mut Context<Self>) -> Div {
        let s = &self.settings;
        let mut by = segmented(cx);
        for (m, key, label) in [
            (SizeMode::Pixels, "pixels", t!("prefs-output-size-pixels")),
            (
                SizeMode::Percent,
                "percent",
                t!("prefs-output-size-percent"),
            ),
            (SizeMode::Print, "print-size", t!("prefs-output-size-print")),
        ] {
            by = by.child(
                segment(
                    SharedString::from(format!("pref-sizemode-{key}")),
                    &label,
                    None,
                    s.size_mode == m,
                    false,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.size_mode = m;
                    this.settings.apply_size_mode();
                    this.save_settings(cx)
                })),
            );
        }
        let rows = div().v_flex().child(Self::pref_row_info(
            &t!("prefs-output-size-by"),
            Some(t!("prefs-output-size-by", "info")),
            by,
            None,
            cx,
        ));
        match s.size_mode {
            SizeMode::Pixels => rows.child(Self::pref_row(
                &t!("prefs-output-long-edge"),
                pixels,
                None,
                cx,
            )),
            SizeMode::Percent => {
                let mut pct = segmented(cx);
                for v in PERCENTS {
                    pct = pct.child(
                        segment(
                            SharedString::from(format!("pref-percent-{v}")),
                            &t!("prefs-output-percent", percent = v),
                            None,
                            s.export.scale_percent == Some(v),
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings.export.scale_percent = Some(v);
                            this.save_settings(cx)
                        })),
                    );
                }
                rows.child(Self::pref_row(
                    &t!("prefs-output-long-edge-2"),
                    pct,
                    Some(Self::note(t!("prefs-output-long-edge-2-note"), cx)),
                    cx,
                ))
            }
            SizeMode::Print => {
                let inch = s.units == Units::Inch;
                let (lengths, mm_each, unit, units): (&[u32], f32, &str, Units) = if inch {
                    (&PRINT_INCHES, 25.4, "in", Units::Inch)
                } else {
                    (&PRINT_CM, 10.0, "cm", Units::Cm)
                };
                let mut len = segmented(cx);
                for v in lengths.iter().copied() {
                    let mm = v as f32 * mm_each;
                    len = len.child(
                        segment(
                            SharedString::from(format!("pref-print-{v}{unit}")),
                            &t!("units-grid-spacing", value = v, unit = units.label()),
                            None,
                            (s.print_long_mm - mm).abs() < 0.5,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings.print_long_mm = mm;
                            this.settings.apply_size_mode();
                            this.save_settings(cx)
                        })),
                    );
                }
                let mut ppi = segmented(cx);
                for v in PRINT_PPI {
                    ppi = ppi.child(
                        segment(
                            SharedString::from(format!("pref-ppi-{v}")),
                            &v.to_string(),
                            None,
                            s.print_ppi == v,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings.print_ppi = v;
                            this.settings.apply_size_mode();
                            this.save_settings(cx)
                        })),
                    );
                }
                let px = s.export.long_edge.unwrap_or_default();
                rows.child(Self::pref_row(
                    &t!("prefs-output-long-edge-3"),
                    len,
                    None,
                    cx,
                ))
                .child(Self::pref_row(
                    &t!("prefs-output-resolution"),
                    ppi,
                    Some(Self::note(
                        t!("prefs-output-resolution-note", px = px, ppi = s.print_ppi),
                        cx,
                    )),
                    cx,
                ))
            }
        }
    }

    /// Asks for the application exports open in.
    fn choose_open_with(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::FilesOrFolders,
            &t!("prefs-output-open-with"),
            |w, path, cx| {
                w.settings.open_with = Some(path);
                w.save_settings(cx);
            },
        );
    }

    /// The Export pane, and the export color rows that the Color pane shows.
    pub(super) fn output_pane(&mut self, cx: &mut Context<Self>) -> (Div, Div) {
        let p = palette(cx);
        let s = self.settings.clone();

        let mut space = segmented(cx);
        for o in OutputSpace::ALL {
            space = space.child(
                segment(
                    SharedString::from(format!("pref-space-{}", space_id(o))),
                    &crate::labels::output_space(o),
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
                    &crate::labels::gray_output(g),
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

        let app_name = s.open_with.as_ref().map_or_else(
            || t!("prefs-output-default-app"),
            |p| {
                p.file_stem()
                    .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into())
            },
        );
        let chosen_app = s.open_with.is_some();
        let open_with_row = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_role(TextRole::Body, cx)
                    .child(app_name),
            )
            .child(tid(
                "pref-choose-app",
                tool_button(
                    "pref-choose-app",
                    IconName::FolderOpen,
                    t!("prefs-output-choose-app"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_open_with(cx))),
            ))
            .when(chosen_app, |d| {
                d.child(tid(
                    "pref-forget-app",
                    tool_button(
                        "pref-forget-app",
                        IconName::RotateCcw,
                        t!("prefs-output-use-default-app"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.open_with = None;
                        this.save_settings(cx)
                    })),
                ))
            });

        space = space.child(self.custom_segment(false, cx));
        gray_space = gray_space.child(self.custom_segment(true, cx));
        let (custom_rgb, custom_rgb_note) = self.custom_profile_row(false, cx);
        let (custom_gray, custom_gray_note) = self.custom_profile_row(true, cx);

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
                None => ("full".to_string(), t!("prefs-output-full-size")),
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
                    &crate::labels::output_sharpening(o),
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
        for (r, key, label) in [
            (Rounding8::Round, "round", t!("prefs-output-rounding-round")),
            (
                Rounding8::Dither,
                "dither",
                t!("prefs-output-rounding-dither"),
            ),
        ] {
            rounding = rounding.child(
                segment(
                    SharedString::from(format!("pref-rounding-{key}")),
                    &label,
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
            (DngContent::Scan, "scan", t!("prefs-output-dng-scan")),
            (
                DngContent::LinearPositive,
                "positive",
                t!("prefs-output-dng-positive"),
            ),
        ] {
            dng_content = dng_content.child(
                segment(
                    SharedString::from(format!("pref-dng-{id}")),
                    &label,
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
            ProfileOrigin::Approximate => t!("prefs-output-profile-approximate"),
            ProfileOrigin::File(p) if user_copy => {
                t!(
                    "prefs-output-profile-user-copy",
                    path = p.display().to_string()
                )
            }
            ProfileOrigin::File(p) => {
                t!("prefs-output-profile-from", path = p.display().to_string())
            }
            ProfileOrigin::Installed(p) => {
                t!(
                    "prefs-output-profile-installed",
                    path = p.display().to_string()
                )
            }
        };
        let profile_row = div()
            .h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(self.scanner_profile_menu(cx)),
            )
            .child(tid(
                "pref-choose-profile",
                tool_button(
                    "pref-choose-profile",
                    IconName::FolderOpen,
                    t!("prefs-output-choose-scanner-profile"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_input_profile(cx))),
            ))
            .when(user_copy, |d| {
                d.child(tid(
                    "pref-forget-profile",
                    tool_button(
                        "pref-forget-profile",
                        IconName::RotateCcw,
                        t!("prefs-output-forget-profile"),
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
                tool_button(
                    "pref-choose-dir",
                    IconName::FolderCog,
                    t!("prefs-output-choose-folder"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.choose_output_dir(cx))),
            ))
            .child(tid(
                "pref-reveal-dir",
                tool_button(
                    "pref-reveal-dir",
                    IconName::FolderOpen,
                    t!("prefs-output-show-folder"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.reveal_output(cx))),
            ));
        let folder_note = env_dir.then(|| {
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.warn)
                .child(t!("prefs-output-env-dir"))
                .into_any_element()
        });
        let export = div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-output-group-files"), cx))
            .child(Self::pref_row(
                &t!("prefs-output-folder"),
                folder,
                folder_note,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-output-3f-files"),
                Some(t!("prefs-output-3f-files", "info")),
                Self::pref_check(
                    "pref-max-compat",
                    t!("prefs-output-max-compat"),
                    s.max_flexcolor_compat,
                    |s| s.max_flexcolor_compat = !s.max_flexcolor_compat,
                    cx,
                ),
                None,
                cx,
            ))
            .child(self.scan_default_row(cx))
            .child(Self::pref_row_info(
                &t!("prefs-scanning-3f-files"),
                Some(t!("prefs-scanning-3f-files", "info")),
                Self::pref_check(
                    "pref-serial",
                    t!("prefs-scanning-serial"),
                    s.include_serial,
                    |s| s.include_serial = !s.include_serial,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group(&t!("prefs-output-group-file-names"), cx))
            .child(self.name_rows(cx))
            .child(Self::pref_group(&t!("prefs-output-group-export"), cx))
            .child(Self::pref_row(
                &t!("prefs-output-format"),
                format,
                Some(Self::note(format_note(spec.format), cx)),
                cx,
            ))
            .when(spec.format == Format::Dng, |d| {
                d.child(Self::pref_row_info(
                    &t!("prefs-output-negatives"),
                    Some(t!("prefs-output-negatives", "info")),
                    dng_content,
                    None,
                    cx,
                ))
            })
            .when(spec.format.bit_depths().len() > 1, |d| {
                d.child(Self::pref_row(
                    &t!("prefs-output-bit-depth"),
                    bits,
                    None,
                    cx,
                ))
            })
            .when(spec.format.has_quality(), |d| {
                d.child(Self::pref_row(
                    &t!("prefs-output-quality"),
                    self.quality_stepper(cx),
                    None,
                    cx,
                ))
            })
            .when(eight_bit, |d| {
                d.child(Self::pref_row_info(
                    &t!("prefs-output-8-bit-samples"),
                    Some(t!("prefs-output-8-bit-samples", "info")),
                    rounding,
                    None,
                    cx,
                ))
            })
            .when(rendered, |d| {
                d.child(self.size_rows(size, cx)).child(Self::pref_row_info(
                    &t!("prefs-output-output-sharpening"),
                    Some(t!("prefs-output-output-sharpening", "info")),
                    out_sharpen,
                    None,
                    cx,
                ))
            })
            .when(spec.format == Format::Tiff, |d| {
                d.child(Self::pref_row(
                    &t!("prefs-output-tiff-compression"),
                    Self::pref_check(
                        "pref-compress",
                        t!("prefs-output-compress"),
                        s.compress_exports,
                        |s| s.compress_exports = !s.compress_exports,
                        cx,
                    ),
                    None,
                    cx,
                ))
            })
            .child(Self::pref_row_info(
                &t!("prefs-output-location"),
                Some(t!("prefs-output-location", "info")),
                Self::pref_check(
                    "pref-gps",
                    t!("prefs-output-gps"),
                    spec.gps,
                    |s| s.export.gps = !s.export.gps,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-output-round-trip-editing"),
                Some(t!("prefs-output-round-trip-editing", "info")),
                Self::pref_check(
                    "pref-link-exports",
                    t!("prefs-output-link-exports"),
                    s.link_exports,
                    |s| s.link_exports = !s.link_exports,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-output-open-exports-in"),
                Some(t!("prefs-output-open-exports-in", "info")),
                open_with_row,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-output-after-exporting"),
                Self::pref_check(
                    "pref-open-after-export",
                    t!("prefs-output-open-after-export"),
                    s.open_after_export,
                    |s| s.open_after_export = !s.open_after_export,
                    cx,
                ),
                None,
                cx,
            ))
            .child(Self::pref_group(&t!("prefs-output-group-credit"), cx))
            .child(self.credit_rows(cx));
        let color = div()
            .v_flex()
            .child(Self::pref_group(&t!("prefs-output-group-color"), cx))
            .child(Self::pref_row_info(
                &t!("prefs-output-color-space"),
                Some(t!("prefs-output-color-space", "info")),
                space,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-output-rgb-profile"),
                custom_rgb,
                Some(custom_rgb_note),
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-output-gray-images"),
                gray_space,
                None,
                cx,
            ))
            .child(Self::pref_row(
                &t!("prefs-output-gray-profile"),
                custom_gray,
                Some(custom_gray_note),
                cx,
            ))
            .child(Self::pref_row_info(
                &t!("prefs-output-scanner-profile"),
                Some(t!("prefs-output-scanner-profile", "info")),
                profile_row,
                Some(profile_note),
                cx,
            ));
        (export, color)
    }

    fn quality_stepper(&self, cx: &mut Context<Self>) -> Div {
        let q = self.settings.export.quality();
        div()
            .h_flex()
            .gap_2()
            .child(tid(
                "pref-quality-less",
                tool_button(
                    "pref-quality-less",
                    IconName::Minus,
                    t!("prefs-quality-lower"),
                )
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
                tool_button(
                    "pref-quality-more",
                    IconName::Plus,
                    t!("prefs-quality-higher"),
                )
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
