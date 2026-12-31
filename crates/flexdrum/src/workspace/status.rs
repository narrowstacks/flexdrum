//! Messages in the status bar about one place in the app: they go away when the user goes to
//! another mode or picture, where they would tell about something that is not in view.

use super::{Mode, Workspace};

/// Where a message belongs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    mode: Mode,
    /// The selected picture. None in the Library, whose messages are not about one.
    doc: Option<u64>,
}

/// A message about one place.
pub(super) struct Here {
    text: String,
    place: Place,
}

impl Here {
    /// Whether `status` is this message, also with notes after it, while the user is in another
    /// place.
    fn hides(&self, status: &str, now: Place) -> bool {
        status.starts_with(&self.text) && self.place != now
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
        self.here = Some(Here {
            text: text.clone(),
            place: self.place_now(),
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
        let here = Here {
            text: "Preview ready.".into(),
            place: place(Mode::Scan, Some(1)),
        };
        let shown = |status: &str, p| !here.hides(status, p);
        assert!(shown("Preview ready.", place(Mode::Scan, Some(1))));
        assert!(!shown("Preview ready.", place(Mode::Edit, Some(1))));
        assert!(!shown("Preview ready.", place(Mode::Scan, Some(2))));
        // Its notes go with it. Any other message shows everywhere.
        assert!(!shown("Preview ready. Slide.", place(Mode::Library, None)));
        assert!(shown("Export failed.", place(Mode::Library, None)));
    }
}
