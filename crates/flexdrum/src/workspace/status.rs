//! Messages in the status bar about one place in the app: they go away when the user goes to
//! another mode or picture, where they would tell about something that is not in view.

use super::{Mode, Workspace};

/// Where a message belongs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    mode: Mode,
    /// The selected picture. A message with None is about each picture in its mode.
    doc: Option<u64>,
}

impl Place {
    fn covers(self, now: Place) -> bool {
        self.mode == now.mode && (self.doc.is_none() || self.doc == now.doc)
    }
}

/// A message about some places.
pub(super) struct Here {
    text: String,
    places: Vec<Place>,
}

impl Here {
    /// Whether `status` is this message, also with notes after it, while the user is in none of
    /// its places.
    fn hides(&self, status: &str, now: Place) -> bool {
        status.starts_with(&self.text) && !self.places.iter().any(|p| p.covers(now))
    }
}

impl Workspace {
    fn place_now(&self) -> Place {
        let mode = self.mode();
        Place {
            mode,
            doc: (self.selected)
                .filter(|_| mode != Mode::Library)
                .map(|i| self.docs[i].id),
        }
    }

    /// Shows a message about what the user does in this mode and on this picture. An error or the
    /// result of a job goes in `status`, which every place shows.
    pub(super) fn tell_here(&mut self, text: String) {
        self.tell_at(text, vec![self.place_now()]);
    }

    /// Shows a message about what the user does in this mode, whichever picture is selected.
    pub(super) fn tell_in_mode(&mut self, text: String) {
        let mode = self.mode();
        self.tell_at(text, vec![Place { mode, doc: None }]);
    }

    /// Shows a message about what the user can do in `mode`. A user who is elsewhere sees it there
    /// too, and in `mode` later, where any picture can be selected.
    pub(super) fn tell_for(&mut self, text: String, mode: Mode) {
        let mut places = vec![self.place_now()];
        if self.mode() != mode {
            places.push(Place { mode, doc: None });
        }
        self.tell_at(text, places);
    }

    fn tell_at(&mut self, text: String, places: Vec<Place>) {
        self.here = Some(Here {
            text: text.clone(),
            places,
        });
        self.status = text;
    }

    /// Whether the message in the status bar is about another place than the one in view.
    pub(super) fn status_is_elsewhere(&self) -> bool {
        let now = self.place_now();
        (self.here.as_ref()).is_some_and(|h| h.hides(&self.status, now))
    }
}

#[cfg(test)]
mod tests {
    use super::{Here, Mode, Place};

    #[test]
    fn a_message_shows_only_in_its_place() {
        let place = |mode, doc| Place { mode, doc };
        let here = |places| Here {
            text: "Preview ready.".into(),
            places,
        };
        let pick = here(vec![place(Mode::Edit, None)]);
        assert!(!pick.hides("Preview ready.", place(Mode::Edit, Some(2))));
        assert!(pick.hides("Preview ready.", place(Mode::Scan, Some(2))));
        let two = here(vec![place(Mode::Edit, Some(5)), place(Mode::Scan, None)]);
        assert!(!two.hides("Preview ready.", place(Mode::Edit, Some(5))));
        assert!(!two.hides("Preview ready.", place(Mode::Scan, Some(1))));
        assert!(two.hides("Preview ready.", place(Mode::Library, None)));
        let here = here(vec![place(Mode::Scan, Some(1))]);
        let shown = |status: &str, p| !here.hides(status, p);
        assert!(shown("Preview ready.", place(Mode::Scan, Some(1))));
        assert!(!shown("Preview ready.", place(Mode::Edit, Some(1))));
        assert!(!shown("Preview ready.", place(Mode::Scan, Some(2))));
        // Its notes go with it. Any other message shows everywhere.
        assert!(!shown("Preview ready. Slide.", place(Mode::Library, None)));
        assert!(shown("Export failed.", place(Mode::Library, None)));
    }
}
