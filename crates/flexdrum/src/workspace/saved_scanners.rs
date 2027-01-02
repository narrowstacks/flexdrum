//! Saved network scanners (#549): the rules for the list in Settings > Connect, kept apart from
//! GPUI so they test on their own. An entry is matched to a host found on the network by its
//! address, and by the name the host announced when the address no longer matches (an address
//! from DHCP can change).

use flexdrum_session::remote::wake::Mac;
use flextight::model::Model;

use super::prefs::{NetworkSettings, SavedScanner};

/// Two host addresses name the same host (case and spaces aside).
pub(in crate::workspace) fn same_host(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

impl NetworkSettings {
    /// The entry with this id.
    pub fn get(&self, id: u32) -> Option<&SavedScanner> {
        self.scanners.iter().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut SavedScanner> {
        self.scanners.iter_mut().find(|s| s.id == id)
    }

    /// The scanner used last, if it is still saved.
    pub fn current_scanner(&self) -> Option<&SavedScanner> {
        self.get(self.current)
    }

    /// The scanner in use is a `model`; whether that is new.
    pub fn note_model(&mut self, model: Model) -> bool {
        let id = self.current;
        let Some(e) = self.get_mut(id).filter(|e| e.model != model.key()) else {
            return false;
        };
        e.model = model.key().into();
        true
    }

    /// The computer of the scanner in use has the hardware address `mac`; whether that is new.
    pub fn note_mac(&mut self, mac: Mac) -> bool {
        let (id, mac) = (self.current, mac.to_string());
        let Some(e) = self.get_mut(id).filter(|e| e.mac != mac) else {
            return false;
        };
        e.mac = mac;
        true
    }

    /// Adds an entry and returns its id. Ids are never used again while the list holds a
    /// higher one, so a removed entry's secret cannot pass to a new entry.
    pub fn add(&mut self, address: &str, host_name: &str) -> u32 {
        let id = self.scanners.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.scanners.push(SavedScanner {
            id,
            address: address.trim().to_string(),
            host_name: host_name.trim().to_string(),
            ..SavedScanner::default()
        });
        id
    }

    /// Removes an entry. The scanner used last stops being one when it is removed.
    pub fn remove(&mut self, id: u32) -> Option<SavedScanner> {
        let i = self.scanners.iter().position(|s| s.id == id)?;
        if self.current == id {
            self.current = 0;
        }
        Some(self.scanners.remove(i))
    }

    /// The entry for a host found at `address` that announces `host_name`: the one with that
    /// address, else the one that host paired as (when exactly one did).
    pub fn find_for(&self, address: &str, host_name: &str) -> Option<u32> {
        if let Some(s) = self
            .scanners
            .iter()
            .find(|s| same_host(&s.address, address))
        {
            return Some(s.id);
        }
        let name = host_name.trim();
        if name.is_empty() {
            return None;
        }
        let mut by_name = self
            .scanners
            .iter()
            .filter(|s| s.host_name.trim().eq_ignore_ascii_case(name));
        match (by_name.next(), by_name.next()) {
            (Some(s), None) => Some(s.id),
            _ => None,
        }
    }

    /// The entry a pairing with the host at `address`, named `host_name`, updates: `prefer`
    /// (the entry open in Settings) if it is still there, else the matching one, else a new
    /// one. Its address and host name are set; the caller keeps the secret.
    pub fn record_pairing(&mut self, address: &str, host_name: &str, prefer: Option<u32>) -> u32 {
        let id = prefer
            .filter(|id| self.get(*id).is_some())
            .or_else(|| self.find_for(address, host_name))
            .unwrap_or_else(|| self.add(address, host_name));
        if let Some(s) = self.get_mut(id) {
            if !s.host_name.trim().eq_ignore_ascii_case(host_name.trim()) {
                s.forget_host();
            }
            s.address = address.trim().to_string();
            s.host_name = host_name.trim().to_string();
        }
        id
    }

    /// Moves the one host of an older settings.json into the list, as the scanner used last.
    /// Returns its id, or None when there was nothing to move.
    pub fn migrate_legacy(&mut self) -> Option<u32> {
        let address = std::mem::take(&mut self.legacy_address);
        if address.trim().is_empty() {
            return None;
        }
        let id = match self.find_for(&address, "") {
            Some(id) => id,
            None => self.add(&address, ""),
        };
        self.current = id;
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use flexdrum_session::remote::wake::Mac;
    use flextight::model::Model;

    use crate::workspace::prefs::NetworkSettings;

    #[test]
    fn the_scanner_model_goes_when_the_entry_pairs_with_another_host() {
        let mut n = NetworkSettings::default();
        let id = n.record_pairing("192.168.1.20", "Scan PC", None);
        n.current = id;
        assert!(n.note_model(Model::F848));
        let mac = Mac::parse("02:00:00:00:00:01").unwrap();
        assert!(n.note_mac(mac) && !n.note_mac(mac));
        // The same host at a new address (DHCP).
        n.record_pairing("192.168.1.44", "Scan PC", Some(id));
        assert_eq!(n.get(id).unwrap().model, "848");
        assert_eq!(n.get(id).unwrap().mac, mac.to_string());
        n.record_pairing("192.168.1.50", "Lab PC", Some(id));
        assert_eq!(n.get(id).unwrap().model, "");
        assert_eq!(n.get(id).unwrap().mac, "");
    }

    #[test]
    fn entries_match_by_address_then_by_the_host_name() {
        let mut n = NetworkSettings::default();
        let a = n.add("192.168.1.20:48848", "Scan PC");
        let b = n.add("lab.local", "");
        assert_ne!(a, b);
        assert_eq!(n.find_for("192.168.1.20:48848", "Other"), Some(a));
        assert_eq!(n.find_for(" LAB.local ", ""), Some(b));
        // The address changed (DHCP): the host's name still finds the entry.
        assert_eq!(n.find_for("192.168.1.44:48848", "scan pc"), Some(a));
        // Two entries with that host name: no guess.
        n.add("10.0.0.5", "Scan PC");
        assert_eq!(n.find_for("192.168.1.44:48848", "Scan PC"), None);
        assert_eq!(n.find_for("192.168.1.44:48848", ""), None);
    }

    #[test]
    fn a_pairing_updates_the_entry_or_adds_one() {
        let mut n = NetworkSettings::default();
        let a = n.record_pairing("192.168.1.20:48848", "Scan PC", None);
        assert_eq!(n.scanners.len(), 1);
        // The same host at a new address: same entry, new address.
        assert_eq!(n.record_pairing("192.168.1.21:48848", "Scan PC", None), a);
        assert_eq!(n.get(a).unwrap().address, "192.168.1.21:48848");
        // Another host: a new entry, named from the host until the person names it.
        let b = n.record_pairing("10.0.0.5", "Lab", None);
        assert_ne!(a, b);
        assert_eq!(n.get(b).unwrap().display_name(), "Lab");
        // From Settings, the open entry takes the pairing whatever its address was.
        let c = n.add("", "");
        assert_eq!(n.record_pairing("10.0.0.9", "Spare", Some(c)), c);
        assert_eq!(n.scanners.len(), 3);
    }

    #[test]
    fn removing_the_current_entry_clears_it_and_ids_are_not_reused() {
        let mut n = NetworkSettings::default();
        let a = n.add("a", "");
        let b = n.add("b", "");
        n.current = b;
        assert!(n.remove(b).is_some());
        assert_eq!(n.current, 0);
        assert!(n.remove(b).is_none());
        // a is left; a new entry gets a fresh id (b's secret is gone with it anyway).
        let c = n.add("c", "");
        assert!(c > a);
    }

    #[test]
    fn the_shown_name_falls_back_to_the_host_then_the_address() {
        let mut n = NetworkSettings::default();
        let a = n.add("192.168.1.20", "");
        assert_eq!(n.get(a).unwrap().display_name(), "192.168.1.20");
        n.get_mut(a).unwrap().host_name = "Scan PC".into();
        assert_eq!(n.get(a).unwrap().display_name(), "Scan PC");
        n.get_mut(a).unwrap().name = "Darkroom 848".into();
        assert_eq!(n.get(a).unwrap().display_name(), "Darkroom 848");
    }

    #[test]
    fn an_older_settings_file_becomes_the_first_entry() {
        let old: NetworkSettings =
            serde_json::from_str(r#"{"address":"scanpc.local","secret":"S"}"#).unwrap();
        let mut n = old;
        let id = n.migrate_legacy().unwrap();
        assert_eq!(n.current, id);
        assert_eq!(n.get(id).unwrap().address, "scanpc.local");
        assert!(n.legacy_address.is_empty());
        // The secret is for `secrets` to move; it is not written back as plain text once moved.
        assert_eq!(n.legacy_secret, "S");
        assert!(n.migrate_legacy().is_none());
        let v = serde_json::to_value(NetworkSettings {
            legacy_secret: String::new(),
            ..n
        })
        .unwrap();
        assert!(v.get("address").is_none(), "{v}");
        assert!(v.get("secret").is_none(), "{v}");
        assert!(!v.to_string().contains("\"secret\""), "{v}");
    }
}
