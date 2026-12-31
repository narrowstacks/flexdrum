//! The selected picture as a setup would make it, in the viewer while the pointer is on the setup
//! or its Apply button. Nothing is applied: no undo step, and no change to the picture's own
//! render, histogram or tiles.

use std::sync::Arc;
use std::time::Duration;

use flexdrum_imaging::develop;
use flexdrum_imaging::settings::ImageSetting;
use gpui_kit::*;

use super::side_panel::SidePanel;
use super::testid::tid;
use super::{Doc, Workspace, view_scale};
use crate::render;
use crate::t;
use crate::theme::{TextRole, TextRoleExt};

/// How long the pointer rests on a setup before it renders, so that a pointer on its way over
/// the list does not render every row it passes.
const REST: Duration = Duration::from_millis(80);
/// Renders kept, so that going back and forth between a few setups is immediate.
const KEPT: usize = 4;
/// How long they are kept after the pointer left the setups.
const KEEP: Duration = Duration::from_secs(20);

/// The element under the pointer: its setup's id, and whether it is the Apply button and not the
/// setup's row.
#[derive(Clone, PartialEq)]
pub(super) struct Pointed {
    pub id: String,
    pub apply: bool,
}

/// The setup under the pointer and the last renders.
#[derive(Default)]
pub(super) struct SetupPreview {
    /// What the pointer is on.
    pointed: Option<Pointed>,
    /// Rises with each change of `pointed`, so that a rest that ended early starts nothing.
    turn: u64,
    /// The render shown, or about to be: its key ([`render::view_key`]).
    want: Option<u64>,
    /// The picture has the setup already: its own render is on the way, or shown.
    applied: bool,
    /// Finished renders by document and key, the newest last.
    renders: Vec<(u64, u64, Arc<RenderImage>)>,
    rendering: bool,
}

impl SetupPreview {
    pub(super) fn busy(&self) -> bool {
        self.rendering
    }

    fn image(&self, doc: u64, key: u64) -> Option<&Arc<RenderImage>> {
        self.renders
            .iter()
            .find(|(d, k, _)| (*d, *k) == (doc, key))
            .map(|(_, _, img)| img)
    }

    /// The view of document `doc` changed: its renders are of the old one.
    pub(super) fn forget_renders(&mut self, doc: u64) {
        self.renders.retain(|(d, ..)| *d != doc);
    }

    fn keep(&mut self, doc: u64, key: u64, image: Arc<RenderImage>) {
        self.renders.push((doc, key, image));
        if self.renders.len() > KEPT {
            self.renders.remove(0);
        }
    }
}

/// `d`'s setting with `setup` applied, as it renders: turned and straightened as `d` is, so the
/// two pictures cover each other.
fn setting_with(d: &Doc, setup: &flexdrum_imaging::setups::Setup) -> ImageSetting {
    let now = d.setting();
    d.oriented(develop::keep_orientation(&now, setup.apply(&now)))
}

impl Workspace {
    /// The pointer came on (`over`) or left a setup's row or its Apply button.
    pub(super) fn point_at_setup(&mut self, at: &Pointed, over: bool, cx: &mut Context<Self>) {
        let p = &mut self.setup_preview;
        let on_it = p.pointed.as_ref() == Some(at);
        // The next element's "came on" can arrive before this one's "left", also from a row to
        // the Apply button of the same setup.
        if over == on_it {
            return;
        }
        if !over {
            p.want = None;
            self.notify_viewer(cx);
        }
        let p = &mut self.setup_preview;
        p.pointed = over.then(|| at.clone());
        p.turn += 1;
        let turn = p.turn;
        cx.spawn(async move |this, cx| {
            let wait = if over { REST } else { KEEP };
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |w, cx| {
                if w.setup_preview.turn != turn {
                    return;
                }
                if over {
                    w.ensure_setup_preview(cx);
                } else {
                    w.setup_preview.renders.clear();
                }
            });
        })
        .detach();
    }

    /// Shows the picture's own look again and lets go of the renders: the list closed.
    pub(super) fn end_setup_preview(&mut self) {
        let p = &mut self.setup_preview;
        *p = SetupPreview {
            turn: p.turn + 1,
            rendering: p.rendering,
            ..Default::default()
        };
    }

    /// Ends the preview when the list left the screen another way than its own button (hidden
    /// panels, another tab or mode). Each frame calls it.
    pub(super) fn end_unseen_setup_preview(&mut self) {
        if self.setup_preview.pointed.is_some() && !self.setups_on_screen() {
            self.end_setup_preview();
        }
    }

    /// A line for the UI test harness's `state`.
    pub(super) fn setup_preview_state(&self) -> String {
        let shown = (self.selected).and_then(|i| self.setup_preview_of(&self.docs[i]));
        format!(
            "setup preview: {}\n",
            shown.and_then(|(name, _)| name).unwrap_or("-")
        )
    }

    /// Whether the list of setups is on screen: a list that closes under the pointer does not
    /// tell that the pointer left.
    fn setups_on_screen(&self) -> bool {
        self.side_shown() == Some(SidePanel::Setups)
    }

    /// Renders, in the background, the selected document with the setup under the pointer. One
    /// render runs at a time; when it lands, the setup then under the pointer is next.
    pub(super) fn ensure_setup_preview(&mut self, cx: &mut Context<Self>) {
        let p = &self.setup_preview;
        let (Some(at), Some(i)) = (&p.pointed, self.selected) else {
            return;
        };
        let Some(setup) = self.setup(&at.id).filter(|_| self.setups_on_screen()) else {
            return;
        };
        let color = self.view_color();
        let d = &self.docs[i];
        let setting = setting_with(d, setup);
        let key = render::view_key(&setting, &color, false);
        let doc_id = d.id;
        let applied = key == render::view_key(&d.oriented(d.setting()), &color, false);
        self.setup_preview.applied = applied;
        // From here on, the picture shows the setup itself.
        self.setup_preview.want = (!applied || d.rendered_key != key).then_some(key);
        let p = &self.setup_preview;
        // Its own render shows a setup that changes nothing.
        if p.image(doc_id, key).is_some() || d.rendered_key == key {
            self.notify_viewer(cx);
            return;
        }
        if p.rendering {
            return;
        }
        let view = d.view().clone();
        let input = render::RenderInput::new(d.doc(), setting, color, view_scale(&view, d.doc()));
        let shown = view.clone();
        let (cache, repairs) = (d.view_cache.clone(), d.repairs.clone());
        self.setup_preview.rendering = true;
        cx.spawn(async move |this, cx| {
            let (r, _) = cx
                .background_executor()
                .spawn(async move { cache.render(&view, None, &input, (false, false), &repairs) })
                .await;
            let _ = this.update(cx, |w, cx| {
                w.setup_preview.rendering = false;
                // Nothing clears a render that lands after the pointer left.
                let current =
                    (w.docs.iter()).any(|d| d.id == doc_id && Arc::ptr_eq(d.view(), &shown));
                if w.setup_preview.pointed.is_some() && current {
                    w.setup_preview.keep(doc_id, key, r.image);
                }
                w.ensure_setup_preview(cx);
            });
        })
        .detach();
    }

    /// The setup under the pointer on document `d` (the selected one): its name, unless it is
    /// applied, and its render. None when `d` already looks like that or the render is not ready.
    pub(super) fn setup_preview_of(&self, d: &Doc) -> Option<(Option<&str>, &Arc<RenderImage>)> {
        let p = &self.setup_preview;
        let key = p.want.filter(|&k| k != d.rendered_key)?;
        let setup = self.setup(&p.pointed.as_ref()?.id)?;
        let image = p.image(d.id, key).filter(|_| self.setups_on_screen())?;
        Some(((!p.applied).then_some(setup.name.as_str()), image))
    }

    /// Draws the preview over the image at `rect`, with the setup's name while it is not applied.
    pub(super) fn setup_preview_layer(
        &self,
        v: Stateful<Div>,
        (name, image): (Option<&str>, &Arc<RenderImage>),
        (x, y, w, h): (f32, f32, f32, f32),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        v.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .child(img(ImageSource::Render(image.clone())).size_full()),
        )
        .children(name.map(|name| {
            div()
                .absolute()
                .top(px(10.))
                .left_0()
                .w_full()
                .flex()
                .justify_center()
                .child(tid(
                    "setup-preview",
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded(px(5.))
                        .bg(gpui_kit::black().opacity(0.6))
                        .text_role(TextRole::Caption, cx)
                        .text_color(gpui_kit::white())
                        .child(t!("setups-preview", name = name)),
                ))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{KEPT, SetupPreview, render};

    #[test]
    fn the_newest_renders_are_kept() {
        let img = || render::new_image(image::RgbaImage::new(1, 1));
        let mut p = SetupPreview::default();
        for k in 0..6 {
            p.keep(1, k, img());
        }
        assert_eq!(p.renders.len(), KEPT);
        assert!(p.image(1, 1).is_none() && p.image(1, 5).is_some());
        assert!(p.image(2, 5).is_none(), "another picture's");
    }
}
