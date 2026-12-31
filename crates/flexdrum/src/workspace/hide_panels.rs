//! View > Hide Panels, Tab (issue 758): hides the inspector, the filmstrip, docked
//! Help and the histogram together, to see the picture at full size; the next Tab shows the
//! same panels again.

use gpui_kit::*;

use super::Workspace;
use super::side_panel::SidePanel;

/// Which panels show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Panels {
    pub right: bool,
    pub filmstrip: bool,
    pub help: bool,
    pub histogram: bool,
    /// The tools of Edit in cards over the picture.
    pub cards: bool,
    /// Setups or History over the picture.
    pub side: Option<SidePanel>,
}

impl Panels {
    fn or(self, o: Panels) -> Panels {
        Panels {
            right: self.right || o.right,
            filmstrip: self.filmstrip || o.filmstrip,
            help: self.help || o.help,
            histogram: self.histogram || o.histogram,
            cards: self.cards || o.cards,
            side: self.side.or(o.side),
        }
    }

    /// Every panel of `o` shows in `self`.
    fn covers(self, o: Panels) -> bool {
        self.or(o) == self
    }

    fn any(self) -> bool {
        self.right
            || self.filmstrip
            || self.help
            || self.histogram
            || self.cards
            || self.side.is_some()
    }
}

/// What Tab does: with nothing kept, hide what shows and keep it; with panels kept, show them
/// again, and keep any that the user opened since. If the user already opened all of them,
/// Tab hides again. Returns (the panels to show now, the panels to keep). When nothing shows,
/// Tab does nothing.
pub(super) fn toggle(now: Panels, kept: Option<Panels>) -> (Panels, Option<Panels>) {
    match kept {
        Some(k) if !now.covers(k) => (now.or(k), None),
        _ if now.any() => (Panels::default(), Some(now)),
        _ => (now, None),
    }
}

impl Workspace {
    fn panels_now(&self) -> Panels {
        let s = &self.settings;
        Panels {
            right: s.show_right,
            filmstrip: s.show_filmstrip,
            help: self.help_docked(),
            histogram: s.show_histogram,
            cards: s.show_cards && !s.open_tools.cards.is_empty(),
            side: self.side,
        }
    }

    /// Once the user has opened every hidden panel again by hand, nothing is hidden any more:
    /// forget the kept set, so the status line and the View menu check stop saying so. Called
    /// at render; only bool checks while nothing changes.
    pub(super) fn settle_hidden_panels(&mut self, cx: &mut Context<Self>) {
        let Some(kept) = self.settings.hidden_panels else {
            return;
        };
        if !self.panels_now().covers(kept) {
            return;
        }
        self.settings.hidden_panels = None;
        self.clear_panels_status();
        self.save_settings(cx);
        self.refresh_menus(cx);
    }

    fn clear_panels_status(&mut self) {
        if let Some(shown) = self.panels_status.take()
            && self.status == shown
        {
            self.status.clear();
        }
    }

    /// Tab: hides the panels, or shows again the ones it hid.
    pub(super) fn toggle_hidden_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (show, kept) = toggle(self.panels_now(), self.settings.hidden_panels.take());
        let s = &mut self.settings;
        s.hidden_panels = kept;
        s.show_right = show.right;
        s.show_filmstrip = show.filmstrip;
        s.show_histogram = show.histogram;
        // With no card there is nothing to hide: the next one shows.
        s.show_cards = show.cards || s.open_tools.cards.is_empty();
        self.set_side(show.side, cx);
        self.set_docked_help(show.help, window, cx);
        if self.settings.hidden_panels.is_some() {
            let key = super::shortcuts::shortcut_hint("HidePanels", cx);
            self.status = crate::t!("status-panels-hidden", key = key);
            self.panels_status = Some(self.status.clone());
        } else {
            self.clear_panels_status();
        }
        self.save_settings(cx);
        self.refresh_menus(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Panels, SidePanel, toggle};

    #[test]
    fn tab_hides_what_shows_and_brings_back_the_same_set() {
        let now = Panels {
            right: true,
            filmstrip: true,
            help: true,
            histogram: true,
            cards: true,
            side: Some(SidePanel::Setups),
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
        // Another panel opened over the picture meanwhile stays, in place of the hidden one.
        let history = Panels {
            side: Some(SidePanel::History),
            ..Panels::default()
        };
        assert_eq!(toggle(history, kept).0.side, Some(SidePanel::History));
        // All kept panels opened again by hand: Tab hides them again.
        assert_eq!(toggle(now, Some(now)), (Panels::default(), Some(now)));
        // Nothing showing and nothing kept: Tab does nothing.
        assert_eq!(toggle(Panels::default(), None), (Panels::default(), None));
    }
}
