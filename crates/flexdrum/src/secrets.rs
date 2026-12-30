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

/// A store that keeps nothing, as on a computer with no credential store.
#[cfg(feature = "ui-test")]
struct RefusingStore;

#[cfg(feature = "ui-test")]
impl SecretStore for RefusingStore {
    fn get(&self, _: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("the test store refuses".into())
    }
    fn delete(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

/// The store the app uses: the OS one, or memory only in UI-test builds (one that refuses every
/// secret with FLEXDRUM_UITEST_NO_SECRETS set).
pub fn default_store() -> &'static dyn SecretStore {
    #[cfg(feature = "ui-test")]
    {
        static MEMORY: std::sync::LazyLock<MemoryStore> =
            std::sync::LazyLock::new(Default::default);
        if std::env::var_os("FLEXDRUM_UITEST_NO_SECRETS").is_some() {
            return &RefusingStore;
        }
        &*MEMORY
    }
    #[cfg(not(feature = "ui-test"))]
    {
        &OsStore
    }
}

/// The account the secret of saved scanner `id` is kept under (#549).
pub fn scanner_account(id: u32) -> String {
    format!("{NETWORK_HOST}-{id}")
}

/// Fills each saved scanner's secret from the store. The one host of an older settings.json
/// becomes the first saved scanner, and its secret moves to that scanner's account: from plain
/// text in the file, or from the one `network-host` account. Returns true when settings.json
/// should be saved. If the store refuses a plain-text secret it stays in the file and is used as
/// is, so it is not lost.
pub fn load_network_secret(net: &mut NetworkSettings, store: &dyn SecretStore) -> bool {
    let mut save = net.migrate_legacy().is_some();
    let current = net.current;
    if !net.legacy_secret.is_empty() {
        let legacy = net.legacy_secret.trim().to_string();
        if let Some(s) = net.get_mut(current) {
            s.secret = legacy.clone();
            match store.set(&scanner_account(current), &legacy) {
                Ok(()) => {
                    net.legacy_secret.clear();
                    save = true;
                }
                Err(e) => {
                    log::warn!("could not move the network secret to the credential store: {e}")
                }
            }
        }
    }
    for s in &mut net.scanners {
        if !s.secret.is_empty() {
            continue;
        }
        match store.get(&scanner_account(s.id)) {
            Ok(Some(secret)) => s.secret = secret,
            Ok(None) => {}
            Err(e) => log::warn!("could not read the network secret: {e}"),
        }
    }
    // The secret of the one host before #549: it goes with the scanner that host became.
    if let Some(s) = net.get_mut(current)
        && s.secret.is_empty()
        && let Ok(Some(old)) = store.get(NETWORK_HOST)
    {
        match store.set(&scanner_account(current), &old) {
            Ok(()) => {
                let _ = store.delete(NETWORK_HOST);
            }
            Err(e) => log::warn!("could not move the network secret: {e}"),
        }
        s.secret = old;
    }
    save
}

/// Makes `secret` the secret of saved scanner `id`: used from now on whatever the store says,
/// kept in the store (an empty one removes it), and the plain-text copy an older settings.json
/// held is dropped, since it would otherwise come back on the next start. The error says why the
/// store did not keep it (see `save_failure_note`).
pub fn store_network_secret(
    net: &mut NetworkSettings,
    id: u32,
    secret: String,
    store: &dyn SecretStore,
) -> Result<(), String> {
    net.legacy_secret.clear();
    let account = scanner_account(id);
    let r = if secret.is_empty() {
        store.delete(&account)
    } else {
        store.set(&account, &secret)
    };
    if let Some(s) = net.get_mut(id) {
        s.secret = secret;
    }
    if let Err(e) = &r {
        log::warn!("could not keep the network secret: {e}");
    }
    r
}

/// Removes saved scanner `id` and its secret. The error says why the store kept the secret.
pub fn forget_scanner(
    net: &mut NetworkSettings,
    id: u32,
    store: &dyn SecretStore,
) -> Result<(), String> {
    net.remove(id);
    store.delete(&scanner_account(id))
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

    fn current_secret(n: &NetworkSettings) -> &str {
        n.current_scanner().map_or("", |s| s.secret.as_str())
    }

    #[test]
    fn plain_text_secret_moves_to_the_store_and_out_of_the_file() {
        let store = MemoryStore::default();
        let mut s: crate::workspace::AppSettings = serde_json::from_str(&format!(
            r#"{{"network":{{"address":"scanpc","secret":"{SECRET}"}}}}"#
        ))
        .unwrap();
        assert!(load_network_secret(&mut s.network, &store));
        let id = s.network.current;
        assert_eq!(current_secret(&s.network), SECRET);
        assert_eq!(
            store.get(&scanner_account(id)).unwrap().as_deref(),
            Some(SECRET)
        );
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains(SECRET), "{json}");
        assert!(json.contains("scanpc"));
        // The next start reads it back from the store, with nothing to migrate.
        let mut again: crate::workspace::AppSettings = serde_json::from_str(&json).unwrap();
        assert!(!load_network_secret(&mut again.network, &store));
        assert_eq!(current_secret(&again.network), SECRET);
    }

    /// Before #549 the one host's secret was in the store under `network-host`.
    #[test]
    fn the_one_host_and_its_stored_secret_become_the_first_saved_scanner() {
        let store = MemoryStore::default();
        store.set(NETWORK_HOST, SECRET).unwrap();
        let mut n: NetworkSettings = serde_json::from_str(r#"{"address":"scanpc"}"#).unwrap();
        assert!(load_network_secret(&mut n, &store));
        assert_eq!(n.scanners.len(), 1);
        assert_eq!(n.current_scanner().unwrap().address, "scanpc");
        assert_eq!(current_secret(&n), SECRET);
        assert_eq!(store.get(NETWORK_HOST).unwrap(), None);
        assert_eq!(
            store.get(&scanner_account(n.current)).unwrap().as_deref(),
            Some(SECRET)
        );
    }

    #[test]
    fn each_saved_scanner_has_its_own_secret() {
        let store = MemoryStore::default();
        let mut n = NetworkSettings::default();
        let a = n.add("a", "");
        let b = n.add("b", "");
        store_network_secret(&mut n, a, "AAA".into(), &store).unwrap();
        store_network_secret(&mut n, b, "BBB".into(), &store).unwrap();
        let mut again: NetworkSettings =
            serde_json::from_str(&serde_json::to_string(&n).unwrap()).unwrap();
        assert!(!load_network_secret(&mut again, &store));
        assert_eq!(again.get(a).unwrap().secret, "AAA");
        assert_eq!(again.get(b).unwrap().secret, "BBB");
        // Removing a scanner removes its secret only.
        forget_scanner(&mut again, a, &store).unwrap();
        assert!(again.get(a).is_none());
        assert_eq!(store.get(&scanner_account(a)).unwrap(), None);
        assert_eq!(
            store.get(&scanner_account(b)).unwrap().as_deref(),
            Some("BBB")
        );
    }

    #[test]
    fn a_refusing_store_keeps_the_old_secret_in_the_file() {
        let mut n = NetworkSettings {
            legacy_address: "h".into(),
            legacy_secret: SECRET.into(),
            ..Default::default()
        };
        load_network_secret(&mut n, &Refuse);
        assert_eq!(current_secret(&n), SECRET);
        assert!(serde_json::to_string(&n).unwrap().contains(SECRET));
    }

    /// An old plain-text secret the store refused at start is replaced by an edit, saved or
    /// not: otherwise it would come back on the next start over the new one.
    #[test]
    fn an_edit_drops_the_plain_text_secret_whatever_the_store_says() {
        let mut n = NetworkSettings {
            legacy_address: "h".into(),
            legacy_secret: SECRET.into(),
            ..Default::default()
        };
        load_network_secret(&mut n, &Refuse);
        let id = n.current;
        assert!(store_network_secret(&mut n, id, "NEW".into(), &Refuse).is_err());
        assert_eq!(current_secret(&n), "NEW");
        let json = serde_json::to_string(&n).unwrap();
        assert!(!json.contains(SECRET) && !json.contains("NEW"), "{json}");
    }

    #[test]
    fn new_settings_never_write_the_secret() {
        let mut n = NetworkSettings::default();
        let id = n.add("h", "");
        n.get_mut(id).unwrap().secret = SECRET.into();
        assert!(!serde_json::to_string(&n).unwrap().contains(SECRET));
    }

    #[test]
    fn clearing_the_field_removes_the_stored_secret() {
        let store = MemoryStore::default();
        let mut n = NetworkSettings::default();
        let id = n.add("h", "");
        store_network_secret(&mut n, id, SECRET.into(), &store).unwrap();
        assert!(store.get(&scanner_account(id)).unwrap().is_some());
        store_network_secret(&mut n, id, String::new(), &store).unwrap();
        assert_eq!(store.get(&scanner_account(id)).unwrap(), None);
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
        struct Denied;
        impl SecretStore for Denied {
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
        let id = n.add("h", "");
        let r = store_network_secret(&mut n, id, SECRET.into(), &Denied);
        assert_eq!(n.get(id).unwrap().secret, SECRET);
        let note = save_failure_note(SECRET, &r, || SecretStoreState::Ready).unwrap();
        assert!(note.contains("access denied"), "{note}");
        assert!(note.contains("until you quit"), "{note}");
        assert!(!note.contains(SECRET));
        let gone = save_failure_note(
            "",
            &store_network_secret(&mut n, id, String::new(), &Denied),
            || SecretStoreState::Ready,
        )
        .unwrap();
        assert!(gone.contains("remove"), "{gone}");
        let store = MemoryStore::default();
        assert_eq!(
            save_failure_note(
                SECRET,
                &store_network_secret(&mut n, id, SECRET.into(), &store),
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
