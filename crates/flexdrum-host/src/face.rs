//! What the icon and its menu show for a host's status. Plain data, so it tests without a tray.

use flexdrum_session::remote::control::{Problem, Status};
use flextight::model::Model;

use crate::t;

/// The icon's three looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Ready,
    InUse,
    Attention,
}

/// What a menu entry does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Pair,
    Look,
    StartAtLogin,
    OpenApp,
    Quit { force: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub look: Look,
    /// The state lines at the top of the menu; the first is also the icon's tooltip.
    pub lines: Vec<String>,
    /// Pairing is possible now.
    pub pairs: bool,
    pub at_login: bool,
    /// A scan runs: to quit asks first.
    pub scans: bool,
    /// A finished scan waits for its computer: to quit asks first too.
    pub kept: bool,
    /// The last search found no scanner.
    pub no_scanner: bool,
}

/// A scan's progress in the menu moves in these steps, because an open menu can close on a change.
const STEP: u32 = 10;

impl Face {
    pub fn of(s: &Status, at_login: bool) -> Face {
        let client = match s.client {
            Some(ip) if s.other_client().is_some() => {
                Some(t!("host-in-use", address = ip.to_canonical().to_string()))
            }
            Some(_) => Some(t!("host-in-use-here")),
            None => None,
        };
        let problem = s.problem.as_ref().map(|p| match p {
            Problem::NoScanner => t!("host-no-scanner"),
            Problem::NoFirmware => t!("host-needs-firmware"),
            Problem::PortTaken => t!("host-port-taken"),
            Problem::Other(e) => t!("host-failed", error = e.as_str()),
        });
        // A client sees the problem itself.
        let problem = problem.filter(|_| client.is_none() && !s.busy);
        let look = match (&client, &problem) {
            (_, Some(_)) => Look::Attention,
            (Some(_), _) => Look::InUse,
            _ if s.busy => Look::InUse,
            _ => Look::Ready,
        };
        let mut lines = vec![match look {
            Look::Ready => t!("host-ready", name = s.name.as_str()),
            _ => s.name.clone(),
        }];
        if let Some(m) = s.scanner.as_deref().and_then(Model::from_key) {
            lines.push(if s.simulated {
                t!("prefs-scanner-model-simulated", model = m.name())
            } else {
                m.name().to_string()
            });
        }
        lines.extend(client);
        lines.extend(problem);
        if s.busy {
            let percent = (s.fraction * 100.0) as u32 / STEP * STEP;
            lines.push(t!("host-scanning", percent = percent));
        }
        if s.kept > 0 {
            lines.push(t!("host-kept"));
        }
        if let Some(p) = &s.pairing {
            lines.push(t!("host-pairing-code", code = p.code.as_str()));
        }
        Face {
            look,
            lines,
            pairs: s.lan && s.port != 0,
            at_login,
            scans: s.busy,
            kept: s.kept > 0,
            no_scanner: s.problem == Some(Problem::NoScanner) && s.client.is_none(),
        }
    }

    /// The icon's tooltip.
    pub fn tooltip(&self) -> String {
        format!("Flexdrum - {}", self.lines.join(" - "))
    }
}

#[cfg(test)]
mod tests {
    use flexdrum_session::remote::control::{Kind, Pairing};

    use super::*;

    fn status() -> Status {
        Status {
            kind: Kind::Helper,
            version: "1.0.0".into(),
            name: "Studio".into(),
            port: 48848,
            lan: true,
            simulated: false,
            scanner: Some("848".into()),
            client: None,
            busy: false,
            fraction: 0.0,
            pairing: None,
            paired: false,
            problem: None,
            kept: 0,
            usual_secret: true,
        }
    }

    #[test]
    fn a_ready_host_shows_its_name_and_scanner() {
        let f = Face::of(&status(), true);
        assert_eq!(f.look, Look::Ready);
        assert_eq!(f.lines, ["Studio: ready", "Flextight 848"]);
        assert!(f.pairs && f.at_login && !f.scans);
    }

    #[test]
    fn a_scan_shows_who_scans_and_how_far_it_is() {
        let f = Face::of(
            &Status {
                client: Some("192.168.1.20".parse().unwrap()),
                busy: true,
                fraction: 0.47,
                // What is wrong shows at the client while there is one.
                problem: Some(Problem::NoFirmware),
                ..status()
            },
            false,
        );
        assert_eq!(f.look, Look::InUse);
        assert!(f.scans);
        assert_eq!(f.lines[2..], ["In use by 192.168.1.20", "Scanning: 40%"]);
        let here = Face::of(
            &Status {
                client: Some("127.0.0.1".parse().unwrap()),
                ..status()
            },
            false,
        );
        assert!(here.lines[2].contains("this computer"), "{:?}", here.lines);
    }

    #[test]
    fn a_scan_that_waits_shows_and_asks_before_quit() {
        let f = Face::of(
            &Status {
                kept: 1,
                ..status()
            },
            false,
        );
        assert!(f.kept && !f.scans);
        assert_eq!(f.lines.len(), 3);
    }

    #[test]
    fn a_problem_asks_for_attention() {
        let f = Face::of(
            &Status {
                port: 0,
                scanner: None,
                problem: Some(Problem::PortTaken),
                ..status()
            },
            false,
        );
        assert_eq!(f.look, Look::Attention);
        assert!(!f.pairs);
        assert_eq!(f.lines.len(), 2);
    }

    #[test]
    fn the_pairing_code_stays_in_the_menu() {
        let f = Face::of(
            &Status {
                pairing: Some(Pairing {
                    code: "1234 5678".into(),
                    left: 300,
                }),
                ..status()
            },
            false,
        );
        assert!(f.lines.last().unwrap().contains("1234 5678"));
    }
}
