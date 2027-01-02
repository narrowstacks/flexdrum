//! The icon in the menu bar or the tray, and its menu.

use std::time::{Duration, Instant};

use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::face::{Act, Face, Look};
use crate::{icon, system, t};

const ACTS: [(&str, Act); 6] = [
    ("pair", Act::Pair),
    ("look", Act::Look),
    ("login", Act::StartAtLogin),
    ("open", Act::OpenApp),
    ("quit", Act::Quit { force: false }),
    ("quit-scan", Act::Quit { force: true }),
];

fn act(id: &str) -> Option<Act> {
    ACTS.iter().find(|a| a.0 == id).map(|a| a.1)
}

/// Between two tries to show the icon while the system has no tray.
const RETRY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Tray {
    icon: Option<TrayIcon>,
    shown: Option<Face>,
    /// When the system last had no tray: the panel can start after this program, and the person
    /// can install one. The host runs without the icon, and the app's Settings has all that the
    /// menu has.
    missing: Option<Instant>,
}

fn picture(look: Look) -> Option<Icon> {
    let rgba = if system::TEMPLATE_ICON {
        icon::template(look)
    } else {
        icon::tile(look)
    };
    Icon::from_rgba(rgba, icon::SIZE, icon::SIZE).ok()
}

fn menu(f: &Face) -> Result<Menu, tray_icon::menu::Error> {
    let menu = Menu::new();
    for line in &f.lines {
        menu.append(&MenuItem::new(line, false, None))?;
    }
    let item = |id: &str, text: String, on: bool| MenuItem::with_id(id, text, on, None);
    let quit: Box<dyn IsMenuItem> = if f.scans || f.kept {
        // One more click says that the scan goes too.
        let sure = if f.scans {
            t!("host-quit-scan")
        } else {
            t!("host-quit-kept")
        };
        Box::new(Submenu::with_items(
            t!("host-quit"),
            true,
            &[&item("quit-scan", sure, true)],
        )?)
    } else {
        Box::new(item("quit", t!("host-quit"), true))
    };
    if f.no_scanner {
        menu.append(&item("look", t!("action-find-scanners"), true))?;
    }
    menu.append_items(&[
        &PredefinedMenuItem::separator(),
        &item("pair", t!("host-pair"), f.pairs),
        &CheckMenuItem::with_id("login", t!("host-start-at-login"), true, f.at_login, None),
        &item("open", t!("host-open-app"), true),
        &PredefinedMenuItem::separator(),
        quit.as_ref(),
    ])?;
    Ok(menu)
}

impl Tray {
    /// Shows `f`, if it is new.
    pub fn show(&mut self, f: Face) {
        let waits = self.missing.is_some_and(|m| m.elapsed() < RETRY);
        if waits || (self.missing.is_none() && self.shown.as_ref() == Some(&f)) {
            return;
        }
        if let Err(e) = self.draw(&f) {
            if self.missing.is_none() {
                log::warn!("no icon in the tray: {e}");
            }
            self.missing = self.icon.is_none().then(Instant::now);
        } else {
            self.missing = None;
        }
        self.shown = Some(f);
    }

    fn draw(&mut self, f: &Face) -> Result<(), Box<dyn std::error::Error>> {
        let menu = Box::new(menu(f)?);
        let Some(icon) = &self.icon else {
            let mut b = TrayIconBuilder::new()
                .with_id("flexdrum-host")
                .with_tooltip(f.tooltip())
                .with_menu(menu);
            if let Some(title) = system::TITLE {
                b = b.with_title(title);
            }
            if let Some(i) = picture(f.look) {
                b = system::with_icon(b, i);
            }
            self.icon = Some(b.build()?);
            return Ok(());
        };
        icon.set_menu(Some(menu));
        icon.set_tooltip(Some(f.tooltip()))?;
        if self.shown.as_ref().map(|s| s.look) != Some(f.look) {
            system::set_icon(icon, picture(f.look))?;
        }
        Ok(())
    }

    /// Waits at most `time` for a click in the menu.
    pub fn next(&mut self, time: Duration) -> Option<Act> {
        let chosen = system::next_event(MenuEvent::receiver(), time);
        let clicked = TrayIconEvent::receiver().try_iter().any(|e| {
            matches!(
                e,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            )
        });
        match chosen {
            Some(e) => act(&e.id.0),
            None if clicked && system::CLICK_OPENS_APP => Some(Act::OpenApp),
            None => None,
        }
    }
}
