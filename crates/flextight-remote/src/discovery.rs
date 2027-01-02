//! Finding scanner hosts on the local network (#286). A host started with `--lan` advertises
//! itself over mDNS/DNS-SD as [`SERVICE`], with its name, protocol version and whether it is in
//! pairing mode in the TXT record; the app browses for it. The list itself ([`Found`]) is kept
//! from plain [`Seen`] values, so it tests without multicast.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use flextight::model::Model;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use super::wire::VERSION;

/// The DNS-SD service type of a Flexdrum scanner host.
pub const SERVICE: &str = "_flexdrum._tcp.local.";

/// A scanner host seen on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundHost {
    /// The name the host gave (`flexctl serve --name`, else the computer's name).
    pub name: String,
    /// Where to connect: address:port.
    pub address: String,
    /// Its network protocol version.
    pub version: Option<u16>,
    /// It is in pairing mode now.
    pub pairing: bool,
    /// The scanner it has. None when it found none yet, and from an older host.
    pub model: Option<Model>,
    /// It serves the simulator of that scanner.
    pub simulated: bool,
}

impl FoundHost {
    /// It speaks this Flexdrum's major protocol version.
    pub fn compatible(&self) -> bool {
        self.version == Some(VERSION)
    }

    /// Which end to update to use it: None when compatible or when it did not say.
    pub fn update(&self) -> Option<crate::compat::Update> {
        crate::compat::update_for(VERSION, self.version?)
    }
}

/// What the browser hears, reduced to what the list needs.
#[derive(Clone, Debug)]
pub enum Seen {
    Resolved {
        /// The service instance's full name, which identifies it.
        fullname: String,
        addresses: Vec<IpAddr>,
        port: u16,
        txt: Vec<(String, String)>,
    },
    Removed {
        fullname: String,
    },
}

/// The hosts seen so far.
#[derive(Default)]
pub struct Found {
    hosts: BTreeMap<String, FoundHost>,
    changes: u64,
}

impl Found {
    pub fn apply(&mut self, seen: Seen) {
        match seen {
            Seen::Resolved {
                fullname,
                addresses,
                port,
                txt,
            } => {
                let Some(address) = pick_address(&addresses, port) else {
                    return;
                };
                let get = |k: &str| txt.iter().find(|(key, _)| key == k).map(|(_, v)| v);
                let host = FoundHost {
                    name: get("name")
                        .filter(|n| !n.trim().is_empty())
                        .cloned()
                        .unwrap_or_else(|| mdns_sd::instance_name_unescaped(&fullname)),
                    address,
                    version: get("v").and_then(|v| v.parse().ok()),
                    pairing: get("pair").is_some_and(|v| v == "1"),
                    model: get("model").and_then(|m| Model::from_key(m)),
                    simulated: get("sim").is_some_and(|v| v == "1"),
                };
                if self.hosts.get(&fullname) != Some(&host) {
                    self.hosts.insert(fullname, host);
                    self.changes += 1;
                }
            }
            Seen::Removed { fullname } => {
                if self.hosts.remove(&fullname).is_some() {
                    self.changes += 1;
                }
            }
        }
    }

    /// The hosts, by name.
    pub fn hosts(&self) -> Vec<FoundHost> {
        let mut v: Vec<_> = self.hosts.values().cloned().collect();
        v.sort_by(|a, b| a.name.cmp(&b.name).then(a.address.cmp(&b.address)));
        v
    }

    /// Counts changes to the list, so a view can tell when to redraw.
    pub fn changes(&self) -> u64 {
        self.changes
    }
}

/// The address to connect to: a routable IPv4 address first, then IPv6 (not link-local, which
/// would need its interface), then loopback.
fn pick_address(addresses: &[IpAddr], port: u16) -> Option<String> {
    let rank = |ip: &IpAddr| match ip {
        IpAddr::V4(v4) if v4.is_loopback() => 3,
        IpAddr::V4(v4) if v4.is_link_local() => 2,
        IpAddr::V4(_) => 0,
        IpAddr::V6(v6) if v6.is_loopback() => 3,
        IpAddr::V6(v6) if v6.is_unicast_link_local() => 4,
        IpAddr::V6(_) => 1,
    };
    let ip = addresses
        .iter()
        .filter(|ip| rank(ip) < 4)
        .min_by_key(|ip| (rank(ip), **ip))?;
    Some(match ip {
        IpAddr::V4(v4) => format!("{v4}:{port}"),
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
    })
}

/// Browses the network for hosts in the background while it lives.
pub struct Browser {
    found: Arc<Mutex<Found>>,
    daemon: Option<ServiceDaemon>,
}

impl Browser {
    /// Starts browsing.
    pub fn start() -> Result<Browser, String> {
        let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
        let events = daemon.browse(SERVICE).map_err(|e| e.to_string())?;
        let found = Arc::new(Mutex::new(Found::default()));
        let f = found.clone();
        std::thread::Builder::new()
            .name("mdns-browse".into())
            .spawn(move || {
                while let Ok(e) = events.recv() {
                    let seen = match e {
                        ServiceEvent::ServiceResolved(r) => Seen::Resolved {
                            addresses: r.addresses.iter().map(|a| a.to_ip_addr()).collect(),
                            port: r.port,
                            txt: r
                                .txt_properties
                                .iter()
                                .map(|p| (p.key().to_string(), p.val_str().to_string()))
                                .collect(),
                            fullname: r.fullname,
                        },
                        ServiceEvent::ServiceRemoved(_, fullname) => Seen::Removed { fullname },
                        _ => continue,
                    };
                    f.lock().unwrap().apply(seen);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Browser {
            found,
            daemon: Some(daemon),
        })
    }

    /// A browser that hears only what is [`inject`](Browser::inject)ed (tests).
    pub fn idle() -> Browser {
        Browser {
            found: Default::default(),
            daemon: None,
        }
    }

    /// Test hook: as if `seen` came from the network.
    pub fn inject(&self, seen: Seen) {
        self.found.lock().unwrap().apply(seen);
    }

    pub fn hosts(&self) -> Vec<FoundHost> {
        self.found.lock().unwrap().hosts()
    }

    pub fn changes(&self) -> u64 {
        self.found.lock().unwrap().changes()
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        if let Some(d) = &self.daemon {
            let _ = d.shutdown();
        }
    }
}

/// A host's advertisement on the network; withdrawn when dropped.
pub struct Advertiser {
    daemon: ServiceDaemon,
    name: String,
    port: u16,
    fullname: String,
    pairing: bool,
    /// The scanner, and whether it is a simulator.
    scanner: Option<(Model, bool)>,
}

/// The name that other computers see for a host called `name`.
pub fn announced(name: &str) -> String {
    name.chars().take(60).collect()
}

impl Advertiser {
    /// Advertises a host called `name` listening on `port` on every interface.
    pub fn start(name: &str, port: u16, pairing: bool) -> Result<Advertiser, String> {
        let daemon = ServiceDaemon::new().map_err(|e| e.to_string())?;
        let mut a = Advertiser {
            daemon,
            name: announced(name),
            port,
            fullname: String::new(),
            pairing,
            scanner: None,
        };
        a.register()?;
        Ok(a)
    }

    /// Says whether the host is in pairing mode (registers the record again).
    pub fn set_pairing(&mut self, pairing: bool) -> Result<(), String> {
        self.pairing = pairing;
        self.register()
    }

    /// Says which scanner the host has, and whether it is a simulator (registers the record again).
    pub fn set_scanner(&mut self, scanner: Option<(Model, bool)>) -> Result<(), String> {
        self.scanner = scanner;
        self.register()
    }

    fn register(&mut self) -> Result<(), String> {
        let label: String = self
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let host_name = format!("flexdrum-{}.local.", label.trim_matches('-'));
        let version = VERSION.to_string();
        let mut txt = vec![
            ("v", version.as_str()),
            ("name", self.name.as_str()),
            ("pair", if self.pairing { "1" } else { "0" }),
        ];
        if let Some((model, simulated)) = self.scanner {
            txt.push(("model", model.key()));
            txt.push(("sim", if simulated { "1" } else { "0" }));
        }
        let info = ServiceInfo::new(SERVICE, &self.name, &host_name, "", self.port, &txt[..])
            .map_err(|e| e.to_string())?
            .enable_addr_auto();
        self.fullname = info.get_fullname().to_string();
        self.daemon.register(info).map_err(|e| e.to_string())
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        if let Ok(done) = self.daemon.unregister(&self.fullname) {
            let _ = done.recv_timeout(std::time::Duration::from_secs(1));
        }
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(fullname: &str, ips: &[&str], txt: &[(&str, &str)]) -> Seen {
        Seen::Resolved {
            fullname: fullname.into(),
            addresses: ips.iter().map(|i| i.parse().unwrap()).collect(),
            port: 48848,
            txt: txt
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn found_hosts_come_and_go_with_a_usable_address() {
        let mut f = Found::default();
        let v = VERSION.to_string();
        f.apply(resolved(
            "SCANPC._flexdrum._tcp.local.",
            &["fe80::1", "192.168.1.20", "::1"],
            &[("v", &v), ("name", "Scan PC"), ("pair", "1")],
        ));
        f.apply(resolved(
            "Old\\.iMac._flexdrum._tcp.local.",
            &["fe80::2", "2001:db8::5"],
            &[("v", "1")],
        ));
        let hosts = f.hosts();
        assert_eq!(hosts.len(), 2);
        assert_eq!(
            hosts[0],
            FoundHost {
                name: "Old.iMac".into(),
                address: "[2001:db8::5]:48848".into(),
                version: Some(1),
                pairing: false,
                model: None,
                simulated: false,
            }
        );
        assert!(!hosts[0].compatible());
        assert_eq!(hosts[1].name, "Scan PC");
        assert_eq!(hosts[1].address, "192.168.1.20:48848");
        assert!(hosts[1].pairing && hosts[1].compatible());

        // The same record again changes nothing; pairing mode ending does.
        let before = f.changes();
        f.apply(resolved(
            "SCANPC._flexdrum._tcp.local.",
            &["192.168.1.20"],
            &[("v", &v), ("name", "Scan PC"), ("pair", "1")],
        ));
        assert_eq!(f.changes(), before);
        f.apply(resolved(
            "SCANPC._flexdrum._tcp.local.",
            &["192.168.1.20"],
            &[("v", &v), ("name", "Scan PC"), ("pair", "0")],
        ));
        assert_eq!(f.changes(), before + 1);
        assert!(!f.hosts()[1].pairing);
        // The host found its scanner; a model that this version does not know stays out.
        for (key, model) in [("x5", Some(Model::X5)), ("x9", None)] {
            f.apply(resolved(
                "SCANPC._flexdrum._tcp.local.",
                &["192.168.1.20"],
                &[("v", &v), ("name", "Scan PC"), ("model", key)],
            ));
            assert_eq!(f.hosts()[1].model, model);
        }

        f.apply(Seen::Removed {
            fullname: "SCANPC._flexdrum._tcp.local.".into(),
        });
        assert_eq!(f.hosts().len(), 1);
        // Only link-local IPv6: nothing to connect to, so it is not listed.
        f.apply(resolved("x._flexdrum._tcp.local.", &["fe80::9"], &[]));
        assert_eq!(f.hosts().len(), 1);
    }

    #[test]
    fn an_idle_browser_lists_what_is_injected() {
        let b = Browser::idle();
        assert!(b.hosts().is_empty());
        b.inject(resolved("h._flexdrum._tcp.local.", &["10.0.0.2"], &[]));
        assert_eq!(b.hosts()[0].name, "h");
        assert_eq!(b.changes(), 1);
    }

    /// Real multicast on this machine's interfaces: run by hand with `--ignored` (a firewall or
    /// the OS's local network permission may block it).
    #[test]
    #[ignore]
    fn a_browser_finds_an_advertised_host() {
        let mut ad = Advertiser::start("Discovery Test Host", 48999, true).unwrap();
        ad.set_scanner(Some((Model::X5, true))).unwrap();
        let b = Browser::start().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        let found = loop {
            if let Some(h) = b
                .hosts()
                .into_iter()
                .find(|h| h.name == "Discovery Test Host" && h.model.is_some())
            {
                break h;
            }
            assert!(std::time::Instant::now() < deadline, "not found in 15 s");
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        assert!(found.address.ends_with(":48999"), "{found:?}");
        assert!(found.pairing && found.compatible());
        assert!(found.model == Some(Model::X5) && found.simulated);
        drop(ad);
    }
}
