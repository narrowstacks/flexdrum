//! Secrets kept in the OS credential store instead of settings.json (#287). The store sits
//! behind [`SecretStore`] so the rules (migration, clearing) test without touching the real
//! keychain. Secrets are keyed by account name; #286's pairing writes the paired host's secret
//! through [`SecretStore::set`] under its own account.

use crate::platform::SecretStoreState;
use crate::workspace::NetworkSettings;

/// The account the network scanner host's secret is kept under.
pub const NETWORK_HOST: &str = "network-host";

/// A place secrets are kept by account name.
pub trait SecretStore: Sync {
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    /// Removing a secret that is not there is not an error.
    fn delete(&self, account: &str) -> Result<(), String>;
}

/// The OS credential store (`platform::secret_*`).
pub struct OsStore;

impl SecretStore for OsStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        crate::platform::secret_get(account)
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        crate::platform::secret_set(account, secret)
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        crate::platform::secret_delete(account)
    }
}

/// Secrets held in memory only: the unit tests' store, and the UI tests' (so they never touch
/// the user's keychain).
#[derive(Default)]
pub struct MemoryStore(std::sync::Mutex<std::collections::HashMap<String, String>>);

impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .insert(account.to_string(), secret.to_string());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

/// The store the app uses: the OS one, or memory only in UI-test builds.
pub fn default_store() -> &'static dyn SecretStore {
    #[cfg(feature = "ui-test")]
    {
        static MEMORY: std::sync::LazyLock<MemoryStore> =
            std::sync::LazyLock::new(Default::default);
        &*MEMORY
    }
    #[cfg(not(feature = "ui-test"))]
    {
        &OsStore
    }
}

/// Fills `net.secret` from the store. A plain-text secret from an older settings.json is moved
/// into the store first; returns true when that happened and settings.json should be saved (the
/// secret is no longer written to it). If the store refuses the old secret it stays in the file
/// and is used as is, so it is not lost.
pub fn load_network_secret(net: &mut NetworkSettings, store: &dyn SecretStore) -> bool {
    if !net.legacy_secret.is_empty() {
        let legacy = net.legacy_secret.trim().to_string();
        match store.set(NETWORK_HOST, &legacy) {
            Ok(()) => {
                net.legacy_secret.clear();
                net.secret = legacy;
                return true;
            }
            Err(e) => {
                log::warn!("could not move the network secret to the credential store: {e}");
                net.secret = legacy;
                return false;
            }
        }
    }
    match store.get(NETWORK_HOST) {
        Ok(s) => net.secret = s.unwrap_or_default(),
        Err(e) => log::warn!("could not read the network secret: {e}"),
    }
    false
}

/// Makes `secret` the network host's secret: used from now on whatever the store says, kept in
/// the store (an empty one removes it), and the plain-text copy an older settings.json held is
/// dropped, since it would otherwise come back on the next start. The error says why the store
/// did not keep it (see `save_failure_note`).
pub fn store_network_secret(
    net: &mut NetworkSettings,
    secret: String,
    store: &dyn SecretStore,
) -> Result<(), String> {
    net.legacy_secret.clear();
    let r = if secret.is_empty() {
        store.delete(NETWORK_HOST)
    } else {
        store.set(NETWORK_HOST, &secret)
    };
    net.secret = secret;
    if let Err(e) = &r {
        log::warn!("could not keep the network secret: {e}");
    }
    r
}

/// The line under the Secret field in Settings when the last save failed: what failed and what
/// it means. None when the save worked, which clears an earlier message. `store_state` is asked
/// only after a failed save (`platform::secret_store_state`): with no store, or one with no
/// default keyring, the line says what to install or set up (#469).
pub fn save_failure_note(
    secret: &str,
    r: &Result<(), String>,
    store_state: impl FnOnce() -> SecretStoreState,
) -> Option<String> {
    let why = r.as_ref().err()?;
    Some(if secret.is_empty() {
        crate::t!("secret-remove-failed", why = why.as_str())
    } else {
        match store_state() {
            SecretStoreState::Missing => crate::t!("secret-no-store"),
            SecretStoreState::NoDefault => crate::t!("secret-no-keyring"),
            SecretStoreState::Ready => crate::t!("secret-save-failed", why = why.as_str()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "ABCDE-FGHIJ-KLMNO-PQRST-UVWXY";

    #[test]
    fn plain_text_secret_moves_to_the_store_and_out_of_the_file() {
        let store = MemoryStore::default();
        let mut s: crate::workspace::AppSettings = serde_json::from_str(&format!(
            r#"{{"network":{{"address":"scanpc","secret":"{SECRET}"}}}}"#
        ))
        .unwrap();
        assert!(load_network_secret(&mut s.network, &store));
        assert_eq!(s.network.secret, SECRET);
        assert_eq!(store.get(NETWORK_HOST).unwrap().as_deref(), Some(SECRET));
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains(SECRET), "{json}");
        assert!(json.contains("scanpc"));
        // The next start reads it back from the store, with nothing to migrate.
        let mut again: crate::workspace::AppSettings = serde_json::from_str(&json).unwrap();
        assert!(!load_network_secret(&mut again.network, &store));
        assert_eq!(again.network.secret, SECRET);
    }

    #[test]
    fn a_refusing_store_keeps_the_old_secret_in_the_file() {
        struct Refuse;
        impl SecretStore for Refuse {
            fn get(&self, _: &str) -> Result<Option<String>, String> {
                Err("no".into())
            }
            fn set(&self, _: &str, _: &str) -> Result<(), String> {
                Err("no".into())
            }
            fn delete(&self, _: &str) -> Result<(), String> {
                Err("no".into())
            }
        }
        let mut n = NetworkSettings {
            legacy_secret: SECRET.into(),
            ..Default::default()
        };
        assert!(!load_network_secret(&mut n, &Refuse));
        assert_eq!(n.secret, SECRET);
        assert!(serde_json::to_string(&n).unwrap().contains(SECRET));
    }

    /// An old plain-text secret the store refused at start is replaced by an edit, saved or
    /// not: otherwise it would come back on the next start over the new one.
    #[test]
    fn an_edit_drops_the_plain_text_secret_whatever_the_store_says() {
        struct Refuse;
        impl SecretStore for Refuse {
            fn get(&self, _: &str) -> Result<Option<String>, String> {
                Err("no".into())
            }
            fn set(&self, _: &str, _: &str) -> Result<(), String> {
                Err("no".into())
            }
            fn delete(&self, _: &str) -> Result<(), String> {
                Err("no".into())
            }
        }
        let mut n = NetworkSettings {
            legacy_secret: SECRET.into(),
            ..Default::default()
        };
        assert!(!load_network_secret(&mut n, &Refuse));
        assert!(store_network_secret(&mut n, "NEW".into(), &Refuse).is_err());
        assert_eq!(n.secret, "NEW");
        let json = serde_json::to_string(&n).unwrap();
        assert!(!json.contains(SECRET) && !json.contains("NEW"), "{json}");
    }

    #[test]
    fn new_settings_never_write_the_secret() {
        let n = NetworkSettings {
            address: "h".into(),
            secret: SECRET.into(),
            ..Default::default()
        };
        assert!(!serde_json::to_string(&n).unwrap().contains(SECRET));
    }

    #[test]
    fn clearing_the_field_removes_the_stored_secret() {
        let store = MemoryStore::default();
        let mut n = NetworkSettings::default();
        store_network_secret(&mut n, SECRET.into(), &store).unwrap();
        assert!(store.get(NETWORK_HOST).unwrap().is_some());
        store_network_secret(&mut n, String::new(), &store).unwrap();
        assert_eq!(store.get(NETWORK_HOST).unwrap(), None);
    }

    #[test]
    fn with_no_store_running_the_note_says_what_to_install() {
        let r = Err("no Secret Service is running".to_string());
        let note = save_failure_note(SECRET, &r, || SecretStoreState::Missing).unwrap();
        assert!(note.contains("GNOME Keyring"), "{note}");
        assert!(note.contains("until you quit"), "{note}");
        // A store with no default keyring (GNOME Keyring without PAM, KeePassXC with no group)
        // says how to make one.
        let note = save_failure_note(SECRET, &r, || SecretStoreState::NoDefault).unwrap();
        assert!(note.contains("no default keyring"), "{note}");
        assert!(note.contains("KeePassXC"), "{note}");
        // A store that runs but refuses keeps the reason, and a removal never asks.
        assert!(
            save_failure_note(SECRET, &r, || SecretStoreState::Ready)
                .unwrap()
                .contains("no Secret Service")
        );
        let removed = save_failure_note("", &r, || panic!("not asked")).unwrap();
        assert!(removed.contains("remove"), "{removed}");
    }

    #[test]
    fn a_failed_save_says_what_failed_and_a_good_one_clears_it() {
        struct Refuse;
        impl SecretStore for Refuse {
            fn get(&self, _: &str) -> Result<Option<String>, String> {
                Ok(None)
            }
            fn set(&self, _: &str, _: &str) -> Result<(), String> {
                Err("access denied".into())
            }
            fn delete(&self, _: &str) -> Result<(), String> {
                Err("access denied".into())
            }
        }
        let mut n = NetworkSettings::default();
        let r = store_network_secret(&mut n, SECRET.into(), &Refuse);
        assert_eq!(n.secret, SECRET);
        let note = save_failure_note(SECRET, &r, || SecretStoreState::Ready).unwrap();
        assert!(note.contains("access denied"), "{note}");
        assert!(note.contains("until you quit"), "{note}");
        assert!(!note.contains(SECRET));
        let gone = save_failure_note(
            "",
            &store_network_secret(&mut n, String::new(), &Refuse),
            || SecretStoreState::Ready,
        )
        .unwrap();
        assert!(gone.contains("remove"), "{gone}");
        let store = MemoryStore::default();
        assert_eq!(
            save_failure_note(
                SECRET,
                &store_network_secret(&mut n, SECRET.into(), &store),
                || SecretStoreState::Ready
            ),
            None
        );
    }

    /// Touches the real OS store: run by hand with `--ignored` on macOS, Windows or Linux (with a
    /// Secret Service running).
    #[test]
    #[ignore]
    fn os_store_round_trip() {
        let store = OsStore;
        let account = "test-round-trip";
        store.delete(account).unwrap();
        assert_eq!(store.get(account).unwrap(), None);
        store.set(account, SECRET).unwrap();
        store.set(account, "second").unwrap();
        assert_eq!(store.get(account).unwrap().as_deref(), Some("second"));
        store.delete(account).unwrap();
        assert_eq!(store.get(account).unwrap(), None);
    }
}
