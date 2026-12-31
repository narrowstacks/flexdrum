//! The right-click menu of a scan in the Library's grid or in an open stack. The menu itself is
//! the filmstrip's (`strip_menu.rs`); these are its rows and the scans it acts on. With several
//! scans selected it has only what works on all of them.

use std::collections::HashSet;

use gpui_kit::*;

use super::super::strip_menu::{Row, act, action};
use super::Workspace;
use crate::t;
use crate::workspace::menus;

/// The scans a menu was opened on.
#[derive(Clone)]
pub(in crate::workspace) struct ScanTarget {
    current: i64,
    picked: HashSet<i64>,
}

impl Workspace {
    pub(in crate::workspace) fn library_menu_target(&self) -> Option<ScanTarget> {
        Some(ScanTarget {
            current: self.library.selected?,
            picked: self.library.picked.clone(),
        })
    }

    /// Selects `t` again if something else was selected since. False when the Library no longer
    /// shows all of its scans.
    pub(in crate::workspace) fn select_scans(
        &mut self,
        t: &ScanTarget,
        cx: &mut Context<Self>,
    ) -> bool {
        let ui = &self.library;
        let there = |s: &i64| ui.results.iter().any(|r| r.id == *s);
        let all = there(&t.current) && t.picked.iter().all(there);
        if !all || ui.survey.is_some() || !self.in_library() {
            return false;
        }
        let ui = &mut self.library;
        if ui.selected != Some(t.current) || ui.picked != t.picked {
            ui.picked.clone_from(&t.picked);
            ui.anchor = Some(t.current);
            ui.keep_selected(t.current);
            self.refresh_menus(cx);
            cx.notify();
        }
        true
    }

    /// Selects `scan` and lists what can be done with it. A scan of a selection of several
    /// becomes the current one and the others stay selected. None when it is gone.
    pub(in crate::workspace) fn library_menu_rows(
        &mut self,
        scan: i64,
        cx: &mut Context<Self>,
    ) -> Option<Vec<Row>> {
        let ui = &mut self.library;
        let r = ui.results.iter().find(|r| r.id == scan)?;
        let (path, missing) = (r.path.clone(), r.missing);
        let several = ui.picked.len() > 1 && ui.picked.contains(&scan);
        if several {
            ui.keep_selected(scan);
            cx.notify();
        } else {
            self.select_library_scan(scan, false, cx);
        }
        let marks = [
            Row::rating(),
            action("lib-menu-flag", menus::PickScan),
            action("lib-menu-reject", menus::RejectScan),
            action("lib-menu-unflag", menus::UnflagScan),
            Row::Separator,
        ];
        // The scans whose files are there; a missing one among several fails on its own.
        let export = act(
            "lib-menu-export",
            t!("library-menu-export"),
            |w, window, cx| w.open_library_export(window, cx),
        );
        let remove = act(
            "lib-menu-remove",
            t!("library-menu-remove"),
            |w, window, cx| w.ask_library_remove(window, cx),
        );
        if several {
            let mut rows = vec![
                action("lib-menu-survey", menus::ToggleSurvey),
                Row::Separator,
            ];
            rows.extend(marks);
            let there = self.library_selection_rows().iter().any(|r| !r.missing);
            rows.extend([export.enabled(there), Row::Separator, remove]);
            return Some(rows);
        }

        let open = act("lib-menu-open", t!("strip-open"), move |w, _, cx| {
            w.library_open(scan, cx)
        })
        .enabled(!missing);
        let mut rows = vec![open];
        if self.library.is_closed_stack(scan) {
            rows.push(act(
                "lib-menu-open-stack",
                t!("library-menu-open-stack"),
                move |w, _, cx| w.open_stack(scan, cx),
            ));
        }
        rows.push(Row::Separator);
        rows.extend(marks);
        rows.push(act(
            "lib-menu-virtual-copy",
            t!("library-menu-virtual-copy"),
            move |w, _, cx| w.library_virtual_copy(scan, cx),
        ));
        rows.extend([Row::Separator, export.enabled(!missing), Row::Separator]);
        let shown = path.display().to_string();
        rows.push(if missing {
            act("lib-menu-locate", t!("library-locate"), move |w, _, cx| {
                w.choose_library_file(scan, cx)
            })
            .enabled(self.library.busy.is_none())
        } else {
            act(
                "lib-menu-reveal",
                crate::i18n::reveal_label(),
                move |_, _, cx| cx.reveal_path(&path),
            )
        });
        rows.push(act(
            "lib-menu-copy-path",
            t!("library-copy-path"),
            move |w, _, cx| w.copy_path(shown.clone(), cx),
        ));
        rows.extend([Row::Separator, remove]);
        Some(rows)
    }
}
