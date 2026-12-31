//! Messages in the status bar about one place in the app: they go away when the user goes to
//! another mode or picture, where they would tell about something that is not in view.
//!
//! A message about a result also has a mark (a green check, an amber triangle or a red cross).

use super::{Mode, Workspace};
use crate::widgets::status::Status;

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

/// The mark of one message. It belongs to the text, not to the status bar: the next message has
/// no mark unless it gets its own.
pub(super) struct Marked {
    text: String,
    status: Status,
}

impl Marked {
    /// The mark, while `shown` is this message, also with notes after it.
    fn on(&self, shown: &str) -> Option<Status> {
        (!self.text.is_empty() && shown.starts_with(&self.text)).then_some(self.status)
    }
}

/// The mark for the end of a job.
pub(super) fn outcome<T, E>(result: &Result<T, E>) -> Status {
    match result {
        Ok(_) => Status::Ok,
        Err(_) => Status::Error,
    }
}

impl Workspace {
    /// Marks the message in the status bar.
    pub(super) fn mark_status(&mut self, status: Status) {
        self.marked_status = Some(Marked {
            text: self.status.clone(),
            status,
        });
    }

    /// Shows that a job the user waited for is complete. Routine feedback ("Undone", "Copied")
    /// stays plain, so that a green check keeps its meaning.
    pub(super) fn tell_done(&mut self, text: String) {
        self.status = text;
        self.mark_status(Status::Ok);
    }

    /// Shows something that the user must look at, or that stopped before it did any harm.
    pub(super) fn tell_warning(&mut self, text: String) {
        self.status = text;
        self.mark_status(Status::Warn);
    }

    /// Shows that something failed.
    pub(super) fn tell_failed(&mut self, text: String) {
        self.status = text;
        self.mark_status(Status::Error);
    }

    /// The mark of the message that the status bar shows now.
    pub(super) fn status_mark(&self) -> Option<Status> {
        (self.marked_status.as_ref())
            .filter(|_| !self.status_is_elsewhere())
            .and_then(|m| m.on(&self.status))
    }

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
    use super::{Here, Marked, Mode, Place, Status, outcome};

    #[test]
    fn a_mark_belongs_to_its_message() {
        let failed = Marked {
            text: "Export failed.".into(),
            status: outcome(&Err::<(), _>("full")),
        };
        assert_eq!(failed.on("Export failed."), Some(Status::Error));
        assert_eq!(
            failed.on("Export failed. See the log."),
            Some(Status::Error)
        );
        assert_eq!(failed.on("Undone"), None);
        // A cleared message has no mark, and neither has what comes after it.
        let empty = Marked {
            text: String::new(),
            status: outcome(&Ok::<_, ()>(())),
        };
        assert_eq!(empty.on("Undone"), None);
    }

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
