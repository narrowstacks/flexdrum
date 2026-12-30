//! Crops a saved scan in Edit (issue 122): the scan shows whole with its crop as a box that the
//! viewer's crop gestures edit, and the bar at the bottom left shows the crop's tools. The crop is
//! part of the scan's setting ([`crate::doc::OpenDoc::set_cropping`]), so each change is an undo
//! step, and exports use it at once.

use flexdrum_imaging::straighten;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Disableable, Sizable, StyledExt};
use gpui_kit::*;

use super::inspector::scan::aspect_label;
use super::testid::tid;
use super::{Aspect, Doc, Mode, Workspace, shortcuts};
use crate::batch::Crop;
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, button, tool_button};

/// The size of a scan's crop `c` (film coordinates) as it is exported: cm, and pixels when asked.
pub(super) fn crop_label_parts(d: &Doc, c: Crop, pixels: bool) -> Vec<String> {
    let img = &d.doc().image;
    let px = |part: f32, n: usize| ((f64::from(part) * n as f64).round() as usize).max(1);
    let size = straighten::straightened_size(px(c.w, img.width()), px(c.h, img.height()), c.skew);
    let (w, h) = c.orient.size(size);
    let cm = |px: usize| crate::i18n::decimal(px as f64 * 2.54 / d.doc().dpi.max(1.0), 1);
    let mut parts = vec![format!("{} x {} cm", cm(w), cm(h))];
    if pixels {
        parts.push(format!("{w} x {h}"));
    }
    parts
}

impl Workspace {
    /// The selected document is a scan in Edit whose crop can change.
    pub(super) fn can_crop_scan(&self) -> bool {
        self.mode() == Mode::Edit && self.selected.is_some_and(|i| self.docs[i].can_crop())
    }

    /// The crop of the selected scan is being changed.
    pub(super) fn cropping(&self) -> bool {
        self.mode() == Mode::Edit && self.selected.is_some_and(|i| self.docs[i].cropping())
    }

    pub(super) fn toggle_cropping(&mut self, cx: &mut Context<Self>) {
        if self.cropping() {
            self.end_cropping(cx);
        } else if self.can_crop_scan() {
            self.start_cropping(cx);
        }
    }

    fn start_cropping(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.selected else { return };
        self.close_survey(cx);
        self.docs[i].end_step();
        if !self.docs[i].set_cropping(true) {
            return;
        }
        // The pointer draws and moves the crop now.
        self.dens.on = false;
        self.close_target();
        self.neg_ui.picking = false;
        self.tone.tool = None;
        self.put_brush_away();
        self.close_compare(cx);
        self.crop_sel = self.docs[i].scan_crop().map(|_| 0);
        self.status = t!("status-crop-scan");
        self.view_turned(i, cx);
        self.refresh_menus(cx);
    }

    /// Enter while a scan is cropped, as the Done button. False when there is no crop to accept,
    /// or a sheet or list is open over it.
    pub(super) fn accept_crop(&mut self, cx: &mut Context<Self>) -> bool {
        let accept = self.cropping() && self.sheet.is_none() && !self.holder_open;
        if accept {
            // A box still being drawn is the crop to accept.
            self.on_up(cx);
            self.end_cropping(cx);
        }
        accept
    }

    /// Shows the scan as cropped again. The crop is already stored.
    pub(super) fn end_cropping(&mut self, cx: &mut Context<Self>) {
        for i in 0..self.docs.len() {
            if !self.docs[i].set_cropping(false) {
                continue;
            }
            self.docs[i].end_step();
            self.docs[i].before = None;
            if self.selected == Some(i) {
                self.crop_sel = None;
                let d = &self.docs[i];
                self.status = match d.scan_crop() {
                    Some(_) if d.is_dirty() => t!("status-crop-scan-done"),
                    Some(_) => t!("status-crop-scan-shown"),
                    None => t!("status-crop-scan-none"),
                };
                self.view_turned(i, cx);
            }
        }
        self.refresh_menus(cx);
    }

    /// The Crop button of the viewer's bar.
    pub(super) fn crop_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        tid(
            "crop-scan",
            tool_button(
                "crop-scan",
                IconName::Crop,
                shortcuts::with_hint(&t!("viewer-crop-scan"), "CropScan", cx),
            )
            .xsmall()
            .disabled(!self.can_crop_scan())
            .on_click(cx.listener(|this, _, _, cx| this.toggle_cropping(cx))),
        )
    }

    /// The tools that take the place of the view tools in the viewer's bar while a scan is
    /// cropped: aspect, its orientation, remove, and Done.
    pub(super) fn crop_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette(cx);
        let this = cx.entity().downgrade();
        // A holder frame's aspect is for previews.
        let presets = || Aspect::PRESETS.into_iter().filter(|p| p.1 != Aspect::Frame);
        let current = self.aspect;
        let label = presets()
            .find(|(_, a)| *a == current)
            .map_or("Free", |(l, _)| l);
        let has_crop = (self.selected).is_some_and(|i| self.docs[i].scan_crop().is_some());
        let aspect = button("crop-aspect", ButtonKind::Ghost, ButtonSize::XSmall, cx)
            .icon(icon(IconName::Crop))
            .label(aspect_label(label))
            .tooltip(shortcuts::with_hint(
                &t!("viewer-crop-aspect"),
                "CycleAspect",
                cx,
            ))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                for (l, a) in presets() {
                    let this = this.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, cx| {
                            let p = palette(cx);
                            tid(
                                format_args!("crop-aspect-{l}"),
                                div()
                                    .text_role_with(TextRole::Body, &p)
                                    .child(aspect_label(l)),
                            )
                        })
                        .checked(l == label)
                        .on_click(move |_, _, cx| {
                            this.update(cx, |w, cx| w.set_aspect(a, cx)).ok();
                        }),
                    );
                }
                menu
            });
        let turn = if self.portrait {
            IconName::RectangleVertical
        } else {
            IconName::RectangleHorizontal
        };
        div()
            .h_flex()
            .gap_0p5()
            .child(tid("crop-aspect", div().child(aspect)))
            .child(tid(
                "crop-swap",
                tool_button(
                    "crop-swap",
                    turn,
                    shortcuts::with_hint(
                        &t!("action-swap-crop-orientation"),
                        "SwapCropOrientation",
                        cx,
                    ),
                )
                .xsmall()
                .disabled(label == "Free")
                .on_click(cx.listener(|this, _, _, cx| this.swap_crop_orientation(cx))),
            ))
            .child(tid(
                "crop-remove",
                tool_button(
                    "crop-remove",
                    IconName::Trash,
                    shortcuts::with_hint(&t!("crop-remove"), "DeleteCrop", cx),
                )
                .xsmall()
                .disabled(!has_crop)
                .on_click(cx.listener(|this, _, _, cx| this.remove_crop(0, cx))),
            ))
            .child(div().w(px(1.)).h(px(16.)).mx_1().bg(p.border))
            .child(tid(
                "crop-done",
                button("crop-done", ButtonKind::Primary, ButtonSize::XSmall, cx)
                    .label(t!("viewer-crop-done"))
                    .tooltip(shortcuts::with_hint(
                        &t!("viewer-crop-done-tip"),
                        "AcceptCrop",
                        cx,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| this.end_cropping(cx))),
            ))
    }
}
