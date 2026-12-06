//! Custom holders: the holder editor, importing profiles and auto detection.

use gpui_kit::*;

use super::Workspace;
use crate::batch::Orient;
use crate::doc::Kind;
use crate::holder_editor::{Backdrop, EditorEvent, HolderEditor};

impl Workspace {
    // ---- custom holders --------------------------------------------------------------------

    pub(super) fn open_editor(&mut self, holder: u32, window: &mut Window, cx: &mut Context<Self>) {
        let profiles = self.profiles.clone();
        let editor = cx.new(|cx| HolderEditor::new(profiles, holder, window, cx));
        let sub = cx.subscribe_in(
            &editor,
            window,
            |this: &mut Self, _, ev: &EditorEvent, window, cx| match ev {
                EditorEvent::Close => {
                    this.editor = None;
                    // The editor's fields had focus; give it back so shortcuts work again.
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
                EditorEvent::Use(frame_id) => {
                    let found = this
                        .profiles
                        .read(cx)
                        .store
                        .frames()
                        .into_iter()
                        .find(|(_, f)| f.id == *frame_id);
                    if let Some((_, f)) = found {
                        this.frame = f;
                        this.editor = None;
                        window.focus(&this.focus, cx);
                        if this.can_scan() {
                            // The chosen custom frame, not whatever the holder code says.
                            this.preview_frame(false, cx);
                        }
                    }
                    cx.notify();
                }
            },
        );
        self.editor = Some((editor, sub));
        // Shown behind the apertures by default: take one if there is none yet.
        let has_preview = self.docs.iter().any(|d| d.is_preview());
        if !has_preview && self.can_scan() {
            self.preview_frame(self.settings.auto_detect_holder, cx);
        }
        cx.notify();
    }

    /// The newest rendered preview, placed on the holder by its frame's offset and size.
    pub(super) fn backdrop(&self) -> Option<Backdrop> {
        self.docs
            .iter()
            .find_map(|d| match (d.kind(), &d.rendered) {
                // The holder editor draws in film orientation.
                (Kind::Preview { frame, display, .. }, Some(image))
                    if *display == Orient::IDENTITY =>
                {
                    Some(Backdrop {
                        image: image.clone(),
                        y_offset: frame.aux[1],
                        width: frame.width_mode1,
                        height: frame.height,
                        label: format!("Preview: {}", frame.name),
                    })
                }
                _ => None,
            })
    }

    pub(super) fn new_holder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.frame;
        let id = self.profiles.update(cx, |p, cx| {
            let n = p.store.holders.len() + 1;
            let id = p.store.create_from(&base, &format!("Custom holder {n}"));
            p.save();
            cx.notify();
            id
        });
        self.open_editor(id, window, cx);
    }

    pub(super) fn import_holders(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |w, cx| {
                let result = w.profiles.update(cx, |p, cx| {
                    let r = p.store.import_flexcolor(&path);
                    p.save();
                    cx.notify();
                    r
                });
                w.status = match result {
                    Ok(n) => format!("Imported {n} custom holder(s) from {}", path.display()),
                    Err(e) => format!("Could not import {}: {e}", path.display()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn toggle_auto_detect(&mut self, cx: &mut Context<Self>) {
        self.settings.auto_detect_holder = !self.settings.auto_detect_holder;
        if !self.settings.auto_detect_holder {
            self.detected = None;
        }
        self.save_settings(cx);
    }
}
