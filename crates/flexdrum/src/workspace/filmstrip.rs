//! The filmstrip: previews and their crops, then the output files.

use std::collections::{HashMap, HashSet};

use flexdrum_imaging::develop::{self, EngineKind};
use flexdrum_imaging::document::Flavor;
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::library::STRIP_PIC_H;
use super::scan_progress::JobPhase;
use super::strip_menu::StripCell;
use super::testid::tid;
use super::{Doc, Kind, SaveState, Workspace};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::SelectionExt;
use crate::widgets::tone::row_muted;

/// What a filmstrip cell says about its document besides the picture.
pub(super) struct Badges {
    /// Changed since the last write.
    pub unsaved: bool,
    /// The flavor of the scan's 3F.
    pub flavor: Option<Flavor>,
    /// The negative engine, for negative films.
    pub engine: Option<EngineKind>,
    /// Scan jobs of a preview that failed, or a scan that was not saved.
    pub failed: usize,
}

impl Badges {
    /// "unsaved flavor=Flexdrum engine=Flat failed=1" for the test state: only what is shown.
    pub(super) fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.unsaved {
            parts.push("unsaved".to_string());
        }
        if let Some(f) = self.flavor {
            parts.push(format!("flavor={f:?}"));
        }
        if let Some(e) = self.engine {
            parts.push(format!("engine={e:?}"));
        }
        if self.failed > 0 {
            parts.push(format!("failed={}", self.failed));
        }
        parts.join(" ")
    }
}

impl Workspace {
    pub(super) fn badges(&self, d: &Doc, cx: &App) -> Badges {
        let film = develop::film(&d.setting());
        let jobs = self
            .job_crops
            .iter()
            .filter(|(job, (doc, _))| {
                *doc == d.id && self.job_phase(**job, cx) == Some(JobPhase::Failed)
            })
            .count();
        Badges {
            unsaved: d.is_dirty(),
            flavor: d.flavor(),
            // Positives are badged only off the classic engine, which most of them use.
            engine: Some(develop::engine(&d.setting()))
                .filter(|&e| !film.is_positive() || e != EngineKind::Classic),
            failed: jobs + usize::from(matches!(d.save, SaveState::Failed(_))),
        }
    }

    /// The badge at the bottom left of a filmstrip picture: what it is, and in what state.
    pub(in crate::workspace) fn strip_badge(
        icon_name: IconName,
        text: String,
        bg: Hsla,
        fg: Hsla,
        cx: &App,
    ) -> Div {
        div()
            .absolute()
            .left(px(4.))
            .bottom(px(4.))
            .h_flex()
            .gap_1()
            .px_1p5()
            .rounded(px(4.))
            .bg(bg)
            .text_color(fg)
            .text_role(TextRole::Caption, cx)
            .numeric()
            .font_weight(FontWeight::SEMIBOLD)
            .child(icon(icon_name).xsmall())
            .child(text)
    }

    /// A chip at the top left of a filmstrip picture, such as the engine.
    pub(in crate::workspace) fn strip_chip(text: String, cx: &App) -> Div {
        div()
            .h_flex()
            .gap_1()
            .px_1p5()
            .rounded(px(4.))
            .bg(gpui_kit::black().opacity(0.7))
            .text_color(gpui_kit::white())
            .text_role(TextRole::Caption, cx)
            .font_weight(FontWeight::SEMIBOLD)
            .child(text)
    }

    /// The one line an empty filmstrip shows, centered in its slim bar. A narrow window cuts
    /// it, so its tooltip has all of it.
    fn strip_hint(cx: &App) -> impl IntoElement {
        let text: SharedString = t!("strip-empty", os = crate::i18n::os()).into();
        let tip = text.clone();
        tid(
            "strip-empty",
            div()
                .id("strip-empty")
                .flex_1()
                .min_w_0()
                .truncate()
                .text_center()
                .text_role(TextRole::Caption, cx)
                .text_color(palette(cx).muted)
                .px_4()
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .child(text),
        )
    }

    /// Nothing to show in the filmstrip: no document in it, and in Edit with no document open,
    /// no Library scan either. The region is then a slim bar with the hint (issue 711).
    pub(in crate::workspace) fn strip_is_empty(&self) -> bool {
        if self.docs.is_empty() && self.mode() == super::Mode::Edit {
            return self.strip_scans().is_empty();
        }
        !(0..self.docs.len()).any(|i| self.in_strip(i))
    }

    pub(in crate::workspace) fn filmstrip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        // The region's width, not its cells': the files scroll sideways in what is left after
        // the previews, which stay at the left so a preview is always there to select.
        let row = div()
            .h_flex()
            .w_full()
            .h_full()
            .flex_shrink_0()
            .items_center()
            .bg(p.panel);
        // Edit: the Library's set follows the other open documents; an open scan of the set
        // keeps its place in it.
        let edit = self.mode() == super::Mode::Edit;
        let in_set: HashSet<i64> = if edit {
            self.strip_scans().iter().map(|r| r.id).collect()
        } else {
            HashSet::new()
        };
        let mut placed: HashMap<i64, AnyElement> = HashMap::new();
        if self.docs.is_empty() && edit {
            let library = self.library_strip(&mut placed, cx);
            if library.is_empty() {
                return row.child(Self::strip_hint(cx));
            }
            return row.child(
                div()
                    .id("filmstrip-files")
                    .h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .px_2()
                    .items_center()
                    .overflow_x_scroll()
                    .track_scroll(&self.filmstrip_scroll)
                    .children(library),
            );
        }
        if !(0..self.docs.len()).any(|i| self.in_strip(i)) {
            return row.child(Self::strip_hint(cx));
        }
        let mut pinned: Vec<AnyElement> = Vec::new();
        let mut files: Vec<AnyElement> = Vec::new();
        for (i, d) in self.docs.iter().enumerate() {
            if !self.in_strip(i) {
                continue;
            }
            let selected = self.selected == Some(i);
            let marked = self.marked.contains(&d.id);
            let id = d.id;
            let (tag, color): (String, Hsla) = match (d.kind(), &d.save) {
                (Kind::Preview { .. }, _) => match d.crops().len() {
                    0 => (t!("strip-no-crops"), row_muted(&p)),
                    n => (t!("strip-crops", count = n), p.fg),
                },
                (_, SaveState::Saving) => (t!("strip-saving"), row_muted(&p)),
                (_, SaveState::Failed(_)) => (t!("strip-not-saved"), p.danger),
                _ => {
                    let badges = self.badges(d, cx);
                    let flavor = match badges.flavor {
                        Some(Flavor::Flexdrum) => "flexdrum",
                        Some(Flavor::FlexColor) => "flexcolor",
                        None => "file",
                    };
                    if badges.unsaved {
                        (t!("strip-file", flavor = flavor, state = "unsaved"), p.warn)
                    } else if d.save == SaveState::Saved || d.written.is_some() {
                        (t!("strip-file", flavor = flavor, state = "saved"), p.ok)
                    } else {
                        (
                            t!("strip-file", flavor = flavor, state = "none"),
                            row_muted(&p),
                        )
                    }
                }
            };
            let badges = self.badges(d, cx);
            // Inside a tray (a preview with crops) the picture gives up the tray's padding, so that
            // the tray is as high as a cell.
            let thumb_h = if d.crops().is_empty() {
                STRIP_PIC_H
            } else {
                TRAY_PIC_H
            };
            let thumb = match d.whole_picture() {
                Some(r) => div()
                    .w_full()
                    .h(px(thumb_h))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(p.viewer)
                    .child(
                        img(ImageSource::Render(r.clone()))
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Contain),
                    ),
                None => div().w_full().h(px(thumb_h)).rounded(px(4.)).bg(p.raised),
            };
            let is_preview = d.is_preview();
            // Each picture says what it is: a preview (screen only), or an output file, with
            // its type and whether it is safely written.
            let (badge_icon, badge_text, badge_bg, badge_fg) = match (d.kind(), &d.save) {
                (Kind::Preview { .. }, _) => (
                    IconName::Eye,
                    t!("strip-preview-badge"),
                    gpui_kit::black().opacity(0.7),
                    gpui_kit::white(),
                ),
                (Kind::Scan { path }, save) => {
                    let kind = file_kind(path.as_deref());
                    match save {
                        SaveState::Failed(_) => {
                            (IconName::TriangleAlert, kind, p.danger, gpui_kit::white())
                        }
                        SaveState::Saving => (
                            IconName::LoaderCircle,
                            kind,
                            gpui_kit::black().opacity(0.7),
                            gpui_kit::white(),
                        ),
                        _ if d.is_dirty() => (IconName::Save, kind, p.warn, gpui_kit::black()),
                        _ => (IconName::Check, kind, p.ok, gpui_kit::black()),
                    }
                }
            };
            let thumb = thumb.relative().child(
                div()
                    .absolute()
                    .left(px(4.))
                    .bottom(px(4.))
                    .h_flex()
                    .gap_1()
                    .px_1p5()
                    .rounded(px(4.))
                    .bg(badge_bg)
                    .text_color(badge_fg)
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(badge_icon).xsmall())
                    .child(badge_text),
            );
            let mut chips = div()
                .absolute()
                .left(px(4.))
                .top(px(4.))
                .h_flex()
                .gap_1()
                .text_role(TextRole::Caption, cx)
                .font_weight(FontWeight::SEMIBOLD);
            let chip = || {
                div()
                    .h_flex()
                    .gap_1()
                    .px_1p5()
                    .rounded(px(4.))
                    .bg(gpui_kit::black().opacity(0.7))
                    .text_color(gpui_kit::white())
            };
            if let Some(e) = badges.engine {
                chips = chips.child(tid(
                    format_args!("badge-engine-{i}"),
                    chip().child(crate::labels::engine(e)),
                ));
            }
            if is_preview && badges.failed > 0 {
                chips = chips.child(tid(
                    format_args!("badge-failed-{i}"),
                    chip()
                        .bg(p.danger)
                        .child(icon(IconName::TriangleAlert).xsmall())
                        .child(format!("{} failed", badges.failed)),
                ));
            }
            let thumb = thumb.child(chips);
            let thumb = thumb.children(if d.crops().is_empty() && is_preview {
                self.job_ring(id, None, cx)
            } else {
                None
            });
            let cell = div()
                .id(("doc", i))
                .relative()
                .v_flex()
                .gap_0p5()
                // Full width when the strip overflows: it scrolls, the cells do not shrink.
                .flex_shrink_0()
                .w(px(148.))
                .p(px(5.))
                .rounded(px(7.))
                .cursor_pointer()
                .when(is_preview, |d| d.bg(p.raised))
                // Neutral: no color beside the pictures. Marked documents and the document of a
                // selected crop get the fill with a fainter ring.
                .selected_row(selected || marked, cx)
                .when(
                    (selected && self.crop_sel.is_some()) || (marked && !selected),
                    |d| d.border_color(p.fg.opacity(0.3)),
                )
                .hover(|d| d.bg(p.hover))
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    this.click_doc(i, ev.modifiers(), cx);
                    this.sync_sliders(window, cx);
                }))
                .child(thumb)
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .text_role(TextRole::Caption, cx)
                        .when(d.is_dirty(), |r| {
                            r.child(div().text_color(p.warn).child("\u{25CF}"))
                        })
                        .child(div().flex_1().min_w_0().truncate().child(d.name.clone())),
                )
                .child(
                    div()
                        .text_role(TextRole::Caption, cx)
                        .text_color(color)
                        .child(tag),
                )
                .child(tid(
                    format_args!("doc-close-{i}"),
                    div()
                        .id(("doc-close", i))
                        .absolute()
                        .top(px(6.))
                        .right(px(6.))
                        .size(px(18.))
                        .rounded_full()
                        .bg(gpui_kit::black().opacity(0.6))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|d| d.bg(p.danger))
                        .child(icon(IconName::X).xsmall().text_color(gpui_kit::white()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            // A cell in the selection closes the whole selection.
                            let ids = if this.marked.contains(&id) && this.marked.len() > 1 {
                                this.marked.iter().copied().collect()
                            } else {
                                vec![id]
                            };
                            this.close_docs(ids, window, cx);
                        })),
                ));
            let cell = tid(format_args!("doc-{i}"), cell);
            let cell = self.with_strip_menu(cell, StripCell::Doc(id), cx);
            if let Some(scan) = self
                .library
                .scan_of(d.id)
                .filter(|s| !is_preview && d.crops().is_empty() && in_set.contains(s))
            {
                placed.insert(scan, cell.into_any_element());
                continue;
            }
            let side = if is_preview { &mut pinned } else { &mut files };
            if d.crops().is_empty() {
                side.push(cell.into_any_element());
                continue;
            }
            // A preview and the crops drawn on it share a tray: the preview first, then an
            // arrow, then its crops.
            let mut tray = div()
                .h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_1p5()
                .p(px(3.))
                .rounded(px(10.))
                .border_1()
                .border_color(p.border)
                .child(cell)
                .child(icon(IconName::ChevronRight).small().text_color(p.muted));
            for n in 0..d.crops().len() {
                tray = tray.child(self.crop_cell(i, n, cx));
            }
            side.push(tid(format_args!("doc-group-{i}"), tray).into_any_element());
        }
        let library = if edit {
            self.library_strip(&mut placed, cx)
        } else {
            Vec::new()
        };
        let has_files = !files.is_empty();
        // Empty edges, a gap wide, stand in for padding: scrolled to, they keep the first and
        // last files off the strip's edge. See `strip_child`.
        let strip = div()
            .id("filmstrip")
            .h_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_2()
            .items_center()
            .overflow_x_scroll()
            .track_scroll(&self.filmstrip_scroll)
            .child(div().flex_shrink_0())
            .children(files)
            .children(library)
            .child(div().flex_shrink_0());
        if pinned.is_empty() {
            return row.child(strip);
        }
        row.child(
            div()
                .id("filmstrip-previews")
                .h_flex()
                .flex_shrink_0()
                .gap_2()
                .items_center()
                .pl_2()
                .children(pinned),
        )
        .when(has_files, |row| {
            // Where the previews end and the output files begin.
            row.child(separator(IconName::HardDriveDownload, t!("strip-files"), cx).ml_2())
        })
        .child(strip)
    }

    /// A filmstrip cell for crop `n` of preview `i`: the crop as it will scan, before it is
    /// scanned. Clicking shows the preview zoomed onto it.
    pub(in crate::workspace) fn crop_cell(
        &self,
        i: usize,
        n: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = palette(cx);
        let d = &self.docs[i];
        let c = d.crops()[n];
        let selected = self.selected == Some(i) && self.crop_sel == Some(n);
        let scanning = self
            .live
            .as_ref()
            .and_then(|l| l.on_preview)
            .is_some_and(|(doc, lc)| doc == d.id && lc == c);
        let (wcm, hcm) = d.size_cm();
        let (ow, oh) = c.output_cm((wcm, hcm));
        let (ppm, units) = self.crop_units(d, c);
        let size = units.show_size((ow * 10.0, oh * 10.0), ppm);
        let turn = crate::labels::orient(c.relative_to(d.output_orientation()));
        let thumb = match d.crop_thumb(n, 220) {
            Some(r) => div()
                .w_full()
                .h(px(TRAY_PIC_H))
                .rounded(px(4.))
                .overflow_hidden()
                .bg(p.viewer)
                .child(
                    img(ImageSource::Render(r))
                        .w_full()
                        .h_full()
                        .object_fit(ObjectFit::Contain),
                ),
            None => div()
                .w_full()
                .h(px(TRAY_PIC_H))
                .rounded(px(4.))
                .bg(p.raised),
        };
        // Picked for Scan (issue 787): the crop number shows in the accent color.
        let picked = self.docs[i].is_preview()
            && self
                .crop_pick
                .of(self.docs[i].id, self.docs[i].crops().len())
                .contains(&n);
        let number = div()
            .absolute()
            .left(px(4.))
            .top(px(4.))
            .size(px(16.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(if picked { p.accent } else { p.fg })
            .text_color(if picked { p.accent_fg } else { p.panel })
            .text_role(TextRole::Caption, cx)
            .numeric()
            .font_weight(FontWeight::BOLD)
            .child(format!("{}", n + 1));
        let thumb = thumb.relative().child(if picked {
            tid(format_args!("crop-cell-pick-{i}-{n}"), number).into_any_element()
        } else {
            number.into_any_element()
        });
        let thumb = thumb.children(self.job_ring(d.id, Some(c), cx));
        let crop_no = n + 1;
        let cell = div()
            .id(("crop-cell", i * 1000 + n))
            .relative()
            .v_flex()
            .gap_0p5()
            .w(px(108.))
            .p(px(5.))
            .rounded(px(7.))
            .cursor_pointer()
            .selected_row(selected, cx)
            .when(!selected, |d| d.border_dashed().border_color(p.border))
            .hover(|d| d.bg(p.hover))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                let picked = super::crop_pick::adds(&ev.modifiers()) && {
                    if this.selected != Some(i) {
                        this.select(Some(i), cx);
                    }
                    this.pick_crop(n, cx)
                };
                if !picked {
                    this.click_crop(i, n, cx);
                }
                this.sync_sliders(window, cx);
            }))
            .child(thumb)
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .text_role(TextRole::Caption, cx)
                    .child(icon(IconName::Crop).xsmall().text_color(row_muted(&p)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(t!("strip-crop", crop = crop_no)),
                    ),
            )
            .child(
                div()
                    .text_role(TextRole::Caption, cx)
                    .numeric()
                    .truncate()
                    .text_color(if scanning {
                        p.accent_text
                    } else {
                        row_muted(&p)
                    })
                    .child(if scanning {
                        "scanning...".to_string()
                    } else if turn.is_empty() {
                        size
                    } else {
                        format!("{size}, {turn}")
                    }),
            )
            .child(tid(
                format_args!("crop-cell-close-{i}-{n}"),
                div()
                    .id(("crop-cell-close", i * 1000 + n))
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .size(px(18.))
                    .rounded_full()
                    .bg(gpui_kit::black().opacity(0.6))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|d| d.bg(p.danger))
                    .child(icon(IconName::X).xsmall().text_color(gpui_kit::white()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.selected != Some(i) {
                            this.select(Some(i), cx);
                        }
                        this.remove_crop(n, cx);
                    })),
            ));
        let cell = tid(format_args!("crop-cell-{i}-{n}"), cell);
        self.with_strip_menu(cell, StripCell::Crop(d.id, n), cx)
    }
}

/// The height of the pictures in a tray, a preview with its crops, in points.
const TRAY_PIC_H: f32 = 62.0;

/// The line between two kinds of pictures in the strip, with what comes after it.
pub(super) fn separator(glyph: IconName, name: String, cx: &App) -> Div {
    let p = palette(cx);
    let line = || div().w(px(1.)).flex_1().bg(p.border);
    div()
        .flex_shrink_0()
        .v_flex()
        .items_center()
        .gap_1()
        .h(px(104.))
        .max_w(px(96.))
        .px_1()
        .child(line())
        .child(icon(glyph).small().text_color(p.muted))
        .child(
            div()
                .text_role(TextRole::Caption, cx)
                .text_color(p.muted)
                .text_center()
                .child(name),
        )
        .child(line())
}

/// The child of the scrolling strip to scroll to so that document `i` shows whole, given whether
/// each document is a preview. Previews stay at the left and do not scroll: `None`. Each file is
/// one child (after the empty left edge); the first and last files scroll to the edge instead,
/// so they keep a gap from the strip's border.
pub(super) fn strip_child(previews: impl IntoIterator<Item = bool>, i: usize) -> Option<usize> {
    let (mut k, mut files, mut is_preview) = (0, 0, true);
    for (j, preview) in previews.into_iter().enumerate() {
        if j == i {
            is_preview = preview;
            k = files;
        }
        files += usize::from(!preview);
    }
    if is_preview {
        return None;
    }
    Some(match k {
        0 => 0,
        k if k + 1 >= files => files + 1,
        k => k + 1,
    })
}

/// Whether the filmstrip shows its last cell: scrolled to the right end, or too short to scroll.
pub(super) fn strip_at_end(scroll: &ScrollHandle) -> bool {
    at_end(scroll.offset().x.into(), scroll.max_offset().x.into())
}

/// `offset` is GPUI's scroll offset (0 or less); `max` is how far the content can scroll.
fn at_end(offset: f32, max: f32) -> bool {
    -offset >= max - 1.0
}

/// The file type a filmstrip badge shows: "3F" for a scan (or a scan not written yet), "TIFF",
/// or the extension in capitals.
pub(in crate::workspace) fn file_kind(path: Option<&std::path::Path>) -> String {
    let ext = path
        .and_then(|p| p.extension())
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "fff" | "3f" | "" => "3F".to_string(),
        "tif" | "tiff" => "TIFF".to_string(),
        e => e.to_ascii_uppercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::{at_end, strip_child};

    #[test]
    fn child_for_document() {
        let files = [false; 5];
        assert_eq!(strip_child(files, 0), Some(0));
        assert_eq!(strip_child(files, 2), Some(3));
        assert_eq!(
            strip_child(files, 4),
            Some(6),
            "the last one scrolls to the right edge"
        );
        assert_eq!(strip_child([false], 0), Some(0));
        // Previews are pinned at the left: they do not scroll, and files count from 0.
        let mixed = [true, true, false, false, false];
        assert_eq!(strip_child(mixed, 0), None);
        assert_eq!(strip_child(mixed, 1), None);
        assert_eq!(strip_child(mixed, 2), Some(0));
        assert_eq!(strip_child(mixed, 3), Some(2));
        assert_eq!(strip_child(mixed, 4), Some(4));
        assert_eq!(strip_child(mixed, 9), None, "out of range");
    }

    #[test]
    fn end_of_strip() {
        assert!(
            at_end(0.0, 0.0),
            "a strip that does not scroll shows its end"
        );
        assert!(at_end(-300.0, 300.0));
        assert!(at_end(-299.5, 300.0), "a part pixel from the end counts");
        assert!(!at_end(0.0, 300.0));
        assert!(!at_end(-120.0, 300.0));
    }
}
