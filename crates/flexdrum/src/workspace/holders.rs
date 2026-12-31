//! Custom holders: the holder editor, importing profiles and auto detection.

use gpui_kit::*;

use super::Workspace;
use super::pick::{PickKind, pick_path};
use super::status::outcome;
use crate::doc::Kind;
use crate::holder_editor::{Backdrop, EditorEvent, HolderEditor};
use crate::t;
use crate::widgets::status::Status;

impl Workspace {
    // ---- custom holders --------------------------------------------------------------------

    pub(super) fn open_editor(&mut self, holder: u32, window: &mut Window, cx: &mut Context<Self>) {
        self.close_survey(cx);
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
            self.preview_frame(self.detects_holder(), cx);
        }
        cx.notify();
    }

    /// The newest rendered preview, placed on the holder by its frame's offset and size.
    pub(super) fn backdrop(&self) -> Option<Backdrop> {
        self.docs.iter().find_map(|d| match d.kind() {
            // The holder editor draws in film orientation.
            Kind::Preview { frame, .. } => Some(Backdrop {
                image: d.film_image()?,
                y_offset: frame.aux[1],
                width: frame.width_mode1,
                height: frame.height,
                label: t!("holders-backdrop", name = frame.name),
            }),
            _ => None,
        })
    }

    pub(super) fn new_holder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let base = self.frame;
        let id = self.profiles.update(cx, |p, cx| {
            let n = p.store.holders.len() + 1;
            let id = p.store.create_from(&base, &t!("holders-new-name", n = n));
            p.save();
            cx.notify();
            id
        });
        self.open_editor(id, window, cx);
    }

    pub(super) fn import_holders(&mut self, cx: &mut Context<Self>) {
        pick_path(
            cx,
            PickKind::Files,
            &t!("library-import-button"),
            |w, path, cx| {
                let result = w.profiles.update(cx, |p, cx| {
                    let r = p.store.import_flexcolor(&path).map_err(|e| e.to_string());
                    p.save();
                    cx.notify();
                    // Holders that are not on the disk are gone after a restart.
                    match &p.error {
                        Some(e) => r.and(Err(e.clone())),
                        None => r,
                    }
                });
                let mark = match &result {
                    Ok(0) => Status::Warn,
                    result => outcome(result),
                };
                w.status = match result {
                    Ok(n) => t!(
                        "holders-imported",
                        count = n,
                        path = path.display().to_string()
                    ),
                    Err(e) => t!(
                        "holders-import-failed",
                        path = path.display().to_string(),
                        error = e
                    ),
                };
                w.mark_status(mark);
                cx.notify();
            },
        );
    }

    pub(super) fn toggle_auto_detect(&mut self, cx: &mut Context<Self>) {
        self.settings.auto_detect_holder = !self.settings.auto_detect_holder;
        if !self.settings.auto_detect_holder {
            self.detected = None;
        }
        self.save_settings(cx);
    }
}
