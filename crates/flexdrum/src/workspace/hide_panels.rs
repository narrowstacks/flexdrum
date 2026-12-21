//! View > Hide Panels, Tab (issue 758): hides the inspector, the filmstrip, History, docked
//! Help and the histogram together, to see the picture at full size; the next Tab shows the
//! same panels again.

use gpui_kit::*;

use super::Workspace;

/// Which panels show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Panels {
    pub right: bool,
    pub filmstrip: bool,
    pub history: bool,
    pub help: bool,
    pub histogram: bool,
}

impl Panels {
    fn or(self, o: Panels) -> Panels {
        Panels {
            right: self.right || o.right,
            filmstrip: self.filmstrip || o.filmstrip,
            history: self.history || o.history,
            help: self.help || o.help,
            histogram: self.histogram || o.histogram,
        }
    }

    fn any(self) -> bool {
        self.right || self.filmstrip || self.history || self.help || self.histogram
    }
}

/// What Tab does: with nothing kept, hide what shows and keep it; with panels kept, show them
/// again, and keep any that the user opened since. Returns (the panels to show now, the
/// panels to keep). When nothing shows, the first Tab does nothing.
pub(super) fn toggle(now: Panels, kept: Option<Panels>) -> (Panels, Option<Panels>) {
    match kept {
        Some(k) => (k.or(now), None),
        None if now.any() => (Panels::default(), Some(now)),
        None => (now, None),
    }
}

impl Workspace {
    fn panels_now(&self) -> Panels {
        let s = &self.settings;
        Panels {
            right: s.show_right,
            filmstrip: s.show_filmstrip,
            history: s.show_history,
            help: self.help_docked(),
            histogram: s.show_histogram,
        }
    }

    /// Tab: hides the panels, or shows again the ones it hid.
    pub(super) fn toggle_hidden_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (show, kept) = toggle(self.panels_now(), self.hidden_panels.take());
        self.hidden_panels = kept;
        let s = &mut self.settings;
        s.show_right = show.right;
        s.show_filmstrip = show.filmstrip;
        s.show_history = show.history;
        s.show_histogram = show.histogram;
        self.set_docked_help(show.help, window, cx);
        if self.hidden_panels.is_some() {
            let key = super::shortcuts::shortcut_hint("HidePanels", cx);
            self.status = crate::t!("status-panels-hidden", key = key);
        }
        self.save_settings(cx);
        self.refresh_menus(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Panels, toggle};

    #[test]
    fn tab_hides_what_shows_and_brings_back_the_same_set() {
        let now = Panels {
            right: true,
            filmstrip: true,
            history: false,
            help: true,
            histogram: true,
        };
        let (shown, kept) = toggle(now, None);
        assert_eq!(shown, Panels::default());
        assert_eq!(kept, Some(now));
        assert_eq!(toggle(shown, kept), (now, None));
        // A panel opened while hidden stays open.
        let filmstrip = Panels {
            filmstrip: true,
            ..Panels::default()
        };
        assert!(toggle(filmstrip, kept).0.filmstrip);
        // Nothing showing and nothing kept: Tab does nothing.
        assert_eq!(toggle(Panels::default(), None), (Panels::default(), None));
    }
}
