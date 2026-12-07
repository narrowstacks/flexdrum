//! The focus map over the viewer and focus peaking in the densitometer's loupe
//! (`flexdrum_imaging::sharpness`): measured once per document from its full-size scan, off the
//! UI thread, and drawn as the document is shown.

use std::sync::Arc;

use gpui_kit::*;

use super::{Doc, Workspace};
use crate::render::{self, FocusOverlay};
use crate::theme::{TextRole, TextRoleExt};
use flexdrum_imaging::orient::Orient;

#[derive(Default)]
pub(super) struct FocusUi {
    /// The focus map is drawn over the picture.
    pub map: bool,
    /// The loupe tints crisp edges.
    pub peaking: bool,
}

impl Workspace {
    pub(super) fn toggle_focus_map(&mut self, cx: &mut Context<Self>) {
        self.focus_ui.map = !self.focus_ui.map;
        self.refresh_menus(cx);
        cx.notify();
    }

    pub(super) fn toggle_focus_peaking(&mut self, cx: &mut Context<Self>) {
        self.focus_ui.peaking = !self.focus_ui.peaking;
        self.refresh_menus(cx);
        cx.notify();
    }

    /// Measures the shown document's focus, then draws its overlay for how it is shown, in the
    /// background, while the map or peaking is on. Called on every render; does nothing once
    /// the overlay is current.
    pub(super) fn ensure_focus(&mut self, cx: &mut Context<Self>) {
        if !(self.focus_ui.map || self.focus_ui.peaking) {
            return;
        }
        let Some(i) = self.selected else { return };
        let d = &mut self.docs[i];
        let id = d.id;
        let Some(focus) = d.focus.clone() else {
            if d.measuring_focus {
                return;
            }
            d.measuring_focus = true;
            let (scan, view) = (d.doc().clone(), d.view().clone());
            cx.spawn(async move |this, cx| {
                let focus = cx
                    .background_executor()
                    .spawn(async move { Arc::new(render::Focus::measure(&scan.image, &view)) })
                    .await;
                let _ = this.update(cx, |w, cx| {
                    if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                        d.measuring_focus = false;
                        d.focus = Some(focus);
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        };
        let setting = d.render_setting();
        if d.drawing_focus
            || d.focus_overlay.as_ref().map(|o| o.key) == Some(render::focus_key(&focus, &setting))
        {
            return;
        }
        d.drawing_focus = true;
        cx.spawn(async move |this, cx| {
            let overlay = cx
                .background_executor()
                .spawn(async move { render::focus_overlay(&focus, &setting) })
                .await;
            let _ = this.update(cx, |w, cx| {
                if let Some(d) = w.docs.iter_mut().find(|d| d.id == id) {
                    d.drawing_focus = false;
                    d.focus_overlay = Some(overlay);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The document's focus overlay when it was drawn for how the document is shown now.
    pub(super) fn focus_overlay(d: &Doc) -> Option<&FocusOverlay> {
        let focus = d.focus.as_ref()?;
        let o = d.focus_overlay.as_ref()?;
        (o.key == render::focus_key(focus, &d.render_setting())).then_some(o)
    }

    /// What the map says, in words: the soft side when one is, as the document is shown.
    fn focus_note(d: &Doc) -> String {
        let Some(f) = &d.focus else {
            return "Measuring focus...".into();
        };
        if f.map.judged() == 0 {
            return "Focus map: too little texture to judge".into();
        }
        match f.soft {
            Some(s) => {
                let m = s.message(Orient::of_setting(&d.render_setting()));
                let mut c = m.chars();
                c.next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or(m)
            }
            None => "Focus map: even across the frame".into(),
        }
    }

    /// The focus map over the picture at `(x, y, w, h)` and its note, when the map is on.
    pub(super) fn focus_layer(
        &self,
        mut v: Stateful<Div>,
        d: &Doc,
        (x, y, w, h): (f32, f32, f32, f32),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if !self.focus_ui.map {
            return v;
        }
        if let Some(o) = Self::focus_overlay(d) {
            v = v.child(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .child(img(ImageSource::Render(o.map.clone())).size_full()),
            );
        }
        let warn = d.focus.as_ref().is_some_and(|f| f.soft.is_some());
        v.child(super::testid::tid(
            "focus-note",
            div()
                .id("focus-note")
                .absolute()
                .top(px(10.))
                .left(px(10.))
                .px_2()
                .py_0p5()
                .rounded(px(5.))
                .bg(gpui_kit::black().opacity(0.6))
                .text_role(TextRole::Caption, cx)
                .text_color(if warn {
                    crate::theme::palette(cx).warn
                } else {
                    gpui_kit::white()
                })
                .child(Self::focus_note(d)),
        ))
    }

    /// Lines for the UI test harness's `state`.
    pub(super) fn focus_state(&self) -> String {
        let mut out = format!(
            "focus: map={} peaking={}\n",
            self.focus_ui.map, self.focus_ui.peaking
        );
        let Some(d) = self.selected.map(|i| &self.docs[i]) else {
            return out;
        };
        if let Some(f) = &d.focus {
            out += &format!(
                "focus map: {}x{} tiles of {} px, {} judged, peaks={}, overlay={}, note={}\n",
                f.map.cols,
                f.map.rows,
                f.map.tile,
                f.map.judged(),
                f.peaks.cells.iter().filter(|p| **p).count(),
                Self::focus_overlay(d).is_some(),
                Self::focus_note(d),
            );
        }
        out
    }
}
