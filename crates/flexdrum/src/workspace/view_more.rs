//! The More menu of the viewer's bar (issue 748): the view tools used less, so the bar covers
//! less of the picture.

use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::{Sizable, StyledExt};
use gpui_kit::*;

use super::testid::tid;
use super::{Workspace, shortcuts};
use crate::icons::IconName;
use crate::t;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ToggleOn, tool_button};

type Act = fn(&mut Workspace, &mut Context<Workspace>);

struct Row {
    id: &'static str,
    icon: IconName,
    label: String,
    on: bool,
    enabled: bool,
    act: Act,
}

impl Workspace {
    /// The More button. It shows as on while a tool in its menu is on, so an active grid or
    /// densitometer is never hidden.
    pub(super) fn view_more(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let doc = self.selected.is_some();
        let (turn, tools) = (self.turn_rows(doc), self.tool_rows(doc, cx));
        let on = tools.iter().any(|r| r.on && r.id != "histogram");
        let this = cx.entity().downgrade();
        let groups = std::rc::Rc::new([turn, tools]);
        let opened = this.clone();
        let button = tool_button("view-more", IconName::Ellipsis, t!("viewer-more"))
            .xsmall()
            .toggle_on(on, IconName::Ellipsis, cx)
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |mut menu, _, _| {
                for (g, rows) in groups.iter().enumerate() {
                    if g > 0 {
                        menu = menu.separator();
                    }
                    for r in rows {
                        let (id, glyph, label) = (r.id, r.icon, r.label.clone());
                        let (this, act) = (this.clone(), r.act);
                        menu = menu.item(
                            PopupMenuItem::element(move |_, cx| {
                                let p = palette(cx);
                                tid(
                                    id,
                                    div().h_flex().w_full().gap_2().child(icon(glyph)).child(
                                        div()
                                            .text_role_with(TextRole::Body, &p)
                                            .child(label.clone()),
                                    ),
                                )
                            })
                            .checked(r.on)
                            .disabled(!r.enabled)
                            .on_click(move |_, _, cx| {
                                this.update(cx, act).ok();
                            }),
                        );
                    }
                }
                menu
            })
            // Closing the menu with a click on the picture must not also pin a point or start
            // a crop: `on_down` checks this.
            .on_open_change(move |open, _, cx| {
                let open = *open;
                opened.update(cx, |this, _| this.view_more_open = open).ok();
            });
        tid("view-more", div().child(button))
    }

    /// Rotate and flip. A preview turns on screen only (its crops keep their own turn); a scan
    /// stores it.
    fn turn_rows(&self, doc: bool) -> Vec<Row> {
        let [left, right, flip] = if self.is_preview_selected() {
            [
                t!("viewer-preview-rotate-left"),
                t!("viewer-preview-rotate-right"),
                t!("viewer-preview-flip"),
            ]
        } else {
            [
                t!("viewer-image-rotate-left"),
                t!("viewer-image-rotate-right"),
                t!("viewer-image-flip"),
            ]
        };
        let row = |id, icon, label, act| Row {
            id,
            icon,
            label,
            on: false,
            enabled: doc,
            act,
        };
        vec![
            row("view-rotate-left", IconName::RotateCcw, left, |w, cx| {
                w.orient_doc(-1, false, cx)
            }),
            row("view-rotate-right", IconName::RotateCw, right, |w, cx| {
                w.orient_doc(1, false, cx)
            }),
            row("view-flip", IconName::FlipHorizontal2, flip, |w, cx| {
                w.orient_doc(0, true, cx)
            }),
        ]
    }

    /// The overlays and the densitometer.
    fn tool_rows(&self, doc: bool, cx: &App) -> Vec<Row> {
        let hint = |label: String, action| shortcuts::with_hint(&label, action, cx);
        vec![
            Row {
                id: "focus-map",
                icon: IconName::Aperture,
                label: hint(t!("viewer-focus-map"), "ToggleFocusMap"),
                on: doc && self.focus_ui.map,
                enabled: doc,
                act: |w, cx| w.toggle_focus_map(cx),
            },
            Row {
                id: "grid",
                icon: IconName::Grid3x3,
                label: hint(t!("viewer-grid"), "ToggleGrid"),
                on: doc && self.settings.show_grid,
                enabled: doc,
                act: |w, cx| {
                    w.settings.show_grid = !w.settings.show_grid;
                    w.save_settings(cx)
                },
            },
            Row {
                id: "histogram",
                icon: IconName::ChartColumn,
                label: hint(t!("viewer-histogram"), "ToggleHistogram"),
                on: self.settings.show_histogram,
                enabled: true,
                act: |w, cx| w.toggle_histogram(cx),
            },
            Row {
                id: "densitometer",
                icon: IconName::Pipette,
                label: hint(t!("viewer-densitometer"), "ToggleDensitometer"),
                on: doc && self.dens.on,
                enabled: doc,
                act: |w, cx| w.toggle_densitometer(cx),
            },
        ]
    }
}
