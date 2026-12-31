//! Empty states outside the viewer's own: the library with no scans in it yet, and when the
//! viewer's start card is showing (so the toolbar need not repeat its actions).

use gpui_kit::component::StyledExt;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Workspace;
use super::pick::{PickKind, files_or_folders, mixes_files_and_folders};
use super::testid::tid;
use crate::icons::IconName;
use crate::theme::{TextRole, TextRoleExt, icon, palette};
use crate::widgets::{ButtonKind, ButtonSize, Unavailable as _, button};

impl Workspace {
    /// The viewer shows the scanner's start card (Scan, no document, nothing scanning), which
    /// has its own "Use simulator". Edit has its own empty state for files instead.
    pub(super) fn shows_start_card(&self) -> bool {
        self.mode() == super::Mode::Scan
            && self.editor.is_none()
            && self.live.is_none()
            && self.selected.is_none()
    }

    /// Edit with no picture open: nothing to develop, so the Develop tab's group chips, film
    /// type and conversion are drawn disabled.
    pub(super) fn edit_has_nothing(&self) -> bool {
        self.mode() == super::Mode::Edit && self.selected.is_none()
    }

    /// The library grid while the library has no scans at all: what it is for, and an Import
    /// button in the middle.
    pub(super) fn library_empty(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette(cx);
        let busy = self.library.busy.clone();
        div()
            .id("lib-grid")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .relative()
            .bg(p.app)
            .child(
                div()
                    .v_flex()
                    .items_center()
                    .gap_1()
                    .max_w(px(420.))
                    .child(
                        icon(IconName::LibraryBig)
                            .size(px(40.))
                            .text_color(p.muted.opacity(0.6)),
                    )
                    .child(
                        div()
                            .pt_2()
                            .text_role(TextRole::Title, cx)
                            .child(crate::t!("library-empty-title")),
                    )
                    .child(
                        div()
                            .text_role(TextRole::Body, cx)
                            .text_center()
                            .text_color(p.muted)
                            .child(crate::t!("library-empty-body")),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .pt_2()
                            .child(tid(
                                "lib-empty-import",
                                button(
                                    "lib-empty-import",
                                    ButtonKind::Primary,
                                    ButtonSize::Small,
                                    cx,
                                )
                                .icon(icon(IconName::FolderInput))
                                .label(crate::t!("library-import-scans"))
                                .loading(busy.is_some())
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.choose_library_import(files_or_folders(cx), cx)
                                    },
                                )),
                            ))
                            .when(!mixes_files_and_folders(cx), |d| {
                                d.child(tid(
                                    "lib-empty-import-folder",
                                    button(
                                        "lib-empty-import-folder",
                                        ButtonKind::Secondary,
                                        ButtonSize::Small,
                                        cx,
                                    )
                                    .icon(icon(IconName::Folder))
                                    .label(crate::t!("library-import-folder"))
                                    .unavailable(busy.is_some())
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.choose_library_import(PickKind::Folders, cx)
                                        },
                                    )),
                                ))
                            }),
                    )
                    .children(busy.map(|b| {
                        div()
                            .text_role(TextRole::Caption, cx)
                            .text_color(p.muted)
                            .pt_1()
                            .child(b)
                    })),
            )
    }
}
