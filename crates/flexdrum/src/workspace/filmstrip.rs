//! The filmstrip: previews and their crops, then the output files.

use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::testid::tid;
use super::{Kind, SaveState, Workspace};
use crate::icons::IconName;
use crate::theme::{icon, palette};

impl Workspace {
    pub(in crate::workspace) fn filmstrip(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let mut strip = div()
            .id("filmstrip")
            .h_flex()
            .h(px(128.))
            .flex_shrink_0()
            .px_2()
            .gap_2()
            .items_center()
            .overflow_x_scroll()
            .bg(p.panel);
        if self.docs.is_empty() {
            return strip.child(div().text_xs().text_color(p.muted).px_2().child("Previews and scans appear here. Click to show one; Cmd/Ctrl-click or Shift-click to pick several."));
        }
        for (i, d) in self.docs.iter().enumerate() {
            let selected = self.selected == Some(i);
            let marked = self.marked.contains(&d.id);
            let id = d.id;
            let (tag, color): (String, Hsla) = match (d.kind(), &d.save) {
                (Kind::Preview { .. }, _) => match d.crops().len() {
                    0 => ("no crops yet".into(), p.muted),
                    1 => ("1 crop".into(), p.accent_text),
                    n => (format!("{n} crops"), p.accent_text),
                },
                (_, SaveState::Saving) => ("saving...".into(), p.muted),
                (_, SaveState::Failed(_)) => ("NOT SAVED".into(), p.danger),
                (Kind::Scan { path: Some(_) }, SaveState::Saved) => ("3F saved".into(), p.ok),
                _ => ("3F".into(), p.muted),
            };
            // Inside a tray (a preview with crops) the picture gives up the tray's padding.
            let thumb_h = if d.crops().is_empty() { 78.0 } else { 70.0 };
            let thumb = match &d.rendered {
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
                    "PREVIEW".to_string(),
                    gpui_kit::black().opacity(0.7),
                    gpui_kit::white(),
                ),
                (Kind::Scan { path }, save) => {
                    let ext = path
                        .as_ref()
                        .and_then(|p| p.extension())
                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default();
                    let kind = match ext.as_str() {
                        "fff" | "3f" | "" => "3F".to_string(),
                        "tif" | "tiff" => "TIFF".to_string(),
                        e => e.to_ascii_uppercase(),
                    };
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
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon(badge_icon).xsmall())
                    .child(badge_text),
            );
            let thumb = thumb.children(if d.crops().is_empty() && is_preview {
                self.job_ring(id, None, cx)
            } else {
                None
            });
            // Where the previews end and the output files begin.
            if !is_preview && i > 0 && self.docs[i - 1].is_preview() {
                strip = strip.child(
                    div()
                        .flex_shrink_0()
                        .v_flex()
                        .items_center()
                        .gap_1()
                        .h(px(104.))
                        .px_1()
                        .child(div().w(px(1.)).flex_1().bg(p.border))
                        .child(
                            icon(IconName::HardDriveDownload)
                                .small()
                                .text_color(p.muted),
                        )
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.muted)
                                .child("FILES"),
                        )
                        .child(div().w(px(1.)).flex_1().bg(p.border)),
                );
            }
            let cell = div()
                .id(("doc", i))
                .relative()
                .v_flex()
                .gap_0p5()
                .w(px(148.))
                .p(px(4.))
                .rounded(px(7.))
                .cursor_pointer()
                .border_2()
                .border_color(if selected && self.crop_sel.is_none() {
                    p.accent
                } else if selected || marked {
                    p.accent.opacity(0.45)
                } else {
                    gpui_kit::transparent_black()
                })
                .when(is_preview, |d| d.bg(p.raised))
                .when(marked && !selected, |d| d.bg(p.accent_soft))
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
                        .text_xs()
                        .when(d.is_dirty(), |r| {
                            r.child(div().text_color(p.warn).child("\u{25CF}"))
                        })
                        .child(div().flex_1().min_w_0().truncate().child(d.name.clone())),
                )
                .child(div().text_xs().text_color(color).child(tag))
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
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_docs(vec![id], cx);
                        })),
                ));
            let cell = tid(format_args!("doc-{i}"), cell);
            if d.crops().is_empty() {
                strip = strip.child(cell);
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
                .border_color(p.accent.opacity(0.3))
                .bg(p.accent.opacity(0.05))
                .child(cell)
                .child(
                    icon(IconName::ChevronRight)
                        .small()
                        .text_color(p.accent.opacity(0.7)),
                );
            for n in 0..d.crops().len() {
                tray = tray.child(self.crop_cell(i, n, cx));
            }
            strip = strip.child(tid(format_args!("doc-group-{i}"), tray));
        }
        strip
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
        let turn = c.relative_to(d.orientation()).label();
        let thumb = match d.crop_thumb(n, 220) {
            Some(r) => div()
                .w_full()
                .h(px(64.))
                .rounded(px(4.))
                .overflow_hidden()
                .bg(p.viewer)
                .child(
                    img(ImageSource::Render(r))
                        .w_full()
                        .h_full()
                        .object_fit(ObjectFit::Contain),
                ),
            None => div().w_full().h(px(64.)).rounded(px(4.)).bg(p.raised),
        };
        let thumb = thumb.relative().child(
            div()
                .absolute()
                .left(px(4.))
                .top(px(4.))
                .size(px(16.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(p.accent)
                .text_color(p.accent_fg)
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .child(format!("{}", n + 1)),
        );
        let thumb = thumb.children(self.job_ring(d.id, Some(c), cx));
        let cell = div()
            .id(("crop-cell", i * 1000 + n))
            .relative()
            .v_flex()
            .gap_0p5()
            .w(px(108.))
            .p(px(4.))
            .rounded(px(7.))
            .cursor_pointer()
            .border_2()
            .map(|d| {
                if selected {
                    d.border_color(p.accent).bg(p.accent_soft)
                } else {
                    d.border_dashed().border_color(p.accent.opacity(0.5))
                }
            })
            .hover(|d| d.bg(p.hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.click_crop(i, n, cx);
                this.sync_sliders(window, cx);
            }))
            .child(thumb)
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .text_xs()
                    .child(icon(IconName::Crop).xsmall().text_color(p.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(format!("Crop {}", n + 1)),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .text_color(if scanning { p.accent_text } else { p.muted })
                    .child(if scanning {
                        "scanning...".to_string()
                    } else if turn.is_empty() {
                        format!("{ow:.1} x {oh:.1} cm")
                    } else {
                        format!("{ow:.1} x {oh:.1} cm, {turn}")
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
        tid(format_args!("crop-cell-{i}-{n}"), cell)
    }
}
