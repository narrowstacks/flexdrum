//! Waking a scanner host that sleeps (Wake-on-LAN, #963). A connected host tells the client the
//! hardware address of the network adapter the client reached it on (`Welcome.mac`), and the
//! client keeps it. To wake the host, the client broadcasts a magic packet with that address.
//!
//! No answer comes back, and nothing tells whether the host's adapter listens while it sleeps:
//! its operating system and firmware decide that. So a client sends the packet, then tries to
//! connect until [`WAKE_TIME`] is over.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How long a client keeps trying to connect after the first packet: a computer that wakes needs
/// some seconds for its network, and more when it starts from off.
pub const WAKE_TIME: Duration = Duration::from_secs(90);

/// The discard port, which Wake-on-LAN senders use by custom. The adapter looks only at the bytes.
const PORT: u16 = 9;

/// A network adapter's hardware address.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Mac([u8; 6]);

impl Mac {
    /// None for the addresses no adapter has (all zeros, all ones).
    pub fn new(bytes: [u8; 6]) -> Option<Mac> {
        (bytes != [0; 6] && bytes != [0xff; 6]).then_some(Mac(bytes))
    }

    /// An address as [`Mac`] shows it, or with dashes.
    pub fn parse(s: &str) -> Option<Mac> {
        let mut bytes = [0u8; 6];
        let mut parts = s.trim().split([':', '-']);
        for b in &mut bytes {
            let part = parts.next()?;
            if part.len() != 2 || !part.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            *b = u8::from_str_radix(part, 16).ok()?;
        }
        if parts.next().is_some() {
            return None;
        }
        Mac::new(bytes)
    }

    /// Six bytes of ones, then the address 16 times.
    fn magic_packet(self) -> Vec<u8> {
        let mut p = vec![0xff; 6];
        for _ in 0..16 {
            p.extend(self.0);
        }
        p
    }
}

impl std::fmt::Display for Mac {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}")
    }
}

impl std::fmt::Debug for Mac {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Mac({self})")
    }
}

impl From<Mac> for String {
    fn from(m: Mac) -> String {
        m.to_string()
    }
}

impl TryFrom<String> for Mac {
    type Error = String;

    fn try_from(s: String) -> Result<Mac, String> {
        Mac::parse(&s).ok_or_else(|| format!("{s:?} is not a hardware address"))
    }
}

/// Where one packet goes: from each local network (a broadcast leaves on one adapter only), and to
/// `host` itself, which a router or VPN can still pass on.
fn targets(local: &[(Ipv4Addr, Option<Ipv4Addr>)], host: Option<IpAddr>) -> Vec<(IpAddr, IpAddr)> {
    let any = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
    let mut out = BTreeSet::new();
    for (ip, broadcast) in local {
        out.insert((IpAddr::V4(*ip), IpAddr::V4(Ipv4Addr::BROADCAST)));
        if let Some(b) = broadcast {
            out.insert((IpAddr::V4(*ip), IpAddr::V4(*b)));
        }
    }
    if out.is_empty() {
        out.insert((any, IpAddr::V4(Ipv4Addr::BROADCAST)));
    }
    if let Some(h @ IpAddr::V4(_)) = host {
        out.insert((any, h));
    }
    out.into_iter().collect()
}

/// Broadcasts the packet that wakes the computer with adapter `mac`, whose last address was
/// `address` (host or host:port). An error only when no packet could be sent at all.
pub fn wake(mac: Mac, address: &str) -> std::io::Result<()> {
    let local: Vec<_> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v) if !v.ip.is_loopback() => Some((v.ip, v.broadcast)),
            _ => None,
        })
        .collect();
    // A typed address needs no lookup; a name can take seconds to fail, so it is left out.
    let host = crate::socket_address(address)
        .parse::<SocketAddr>()
        .ok()
        .map(|a| a.ip());
    let packet = mac.magic_packet();
    let mut sent = false;
    let mut last = None;
    for (from, to) in targets(&local, host) {
        match send(&packet, from, to) {
            Ok(()) => sent = true,
            Err(e) => {
                log::debug!("wake packet from {from} to {to}: {e}");
                last = Some(e);
            }
        }
    }
    match last {
        Some(e) if !sent => Err(e),
        _ => Ok(()),
    }
}

fn send(packet: &[u8], from: IpAddr, to: IpAddr) -> std::io::Result<()> {
    let s = UdpSocket::bind((from, 0))?;
    s.set_broadcast(true)?;
    let to = (to, PORT).to_socket_addrs()?.next().expect("an address");
    s.send_to(packet, to).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_addresses_read_as_they_show() {
        let m = Mac::parse("A4-83-e7-00-12-ff").unwrap();
        assert_eq!(m.to_string(), "a4:83:e7:00:12:ff");
        assert_eq!(Mac::parse(&m.to_string()), Some(m));
        for bad in [
            "",
            "a4:83:e7:00:12",
            "a4:83:e7:00:12:ff:00",
            "a4:83:e7:00:12:+f",
            "00:00:00:00:00:00",
            "ff:ff:ff:ff:ff:ff",
        ] {
            assert_eq!(Mac::parse(bad), None, "{bad}");
        }
        let json = serde_json::to_string(&m).unwrap();
        assert_eq!(json, r#""a4:83:e7:00:12:ff""#);
        assert_eq!(serde_json::from_str::<Mac>(&json).unwrap(), m);
    }

    #[test]
    fn the_packet_is_ones_then_the_address_sixteen_times() {
        let m = Mac::parse("01:02:03:04:05:06").unwrap();
        let p = m.magic_packet();
        assert_eq!(p.len(), 102);
        assert_eq!(p[..6], [0xff; 6]);
        assert!(p[6..].chunks(6).all(|c| c == [1, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn each_network_gets_the_packet() {
        let v4 = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let local = [
            (v4("192.168.1.5"), Some(v4("192.168.1.255"))),
            (v4("10.0.0.2"), None),
        ];
        let t = targets(&local, Some(ip("192.168.1.20")));
        for want in [
            ("192.168.1.5", "255.255.255.255"),
            ("192.168.1.5", "192.168.1.255"),
            ("10.0.0.2", "255.255.255.255"),
            ("0.0.0.0", "192.168.1.20"),
        ] {
            assert!(t.contains(&(ip(want.0), ip(want.1))), "{want:?} in {t:?}");
        }
        assert_eq!(t.len(), 4);
        assert_eq!(targets(&[], None).len(), 1);
    }
}
