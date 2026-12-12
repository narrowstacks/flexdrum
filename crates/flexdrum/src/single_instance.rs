//! One running copy of Flexdrum per config folder. A second launch (a double-click on a scan
//! while the app runs, `flexdrum FILE` in a terminal) hands its files to the running copy, which
//! opens them and comes to the front, and then exits.
//!
//! macOS already does this for app bundles (Launch Services sends Open With to the running app),
//! but the same check runs on every OS so a terminal launch behaves the same everywhere.
//!
//! The copies are keyed by the config folder, so a copy with its own `FLEXDRUM_CONFIG_DIR` (tests,
//! a second scanner some day) runs beside the usual one. [`NEW_INSTANCE_FLAG`] skips the check
//! for one launch. The OS side (a Unix socket, a Windows named pipe) is in `platform`; this file
//! has the rules and the message format, which test without either.

use std::path::{Path, PathBuf};

use crate::platform::{self, InstanceClaim};

/// Command-line flag that starts a copy even when one already runs.
pub const NEW_INSTANCE_FLAG: &str = "--new-instance";

/// First bytes of every message; a message without them is ignored.
const MAGIC: &[u8] = b"FLEXDRUM-OPEN 1\n";

/// Claims the one running copy for this config folder, or hands `files` to the copy that has it.
/// True when this process goes on to run the app (it is the first copy, or the check could not
/// run); false when the running copy took the files and this process should exit. `deliver` is
/// called on a background thread with each later launch's files (empty for a launch with none).
pub fn claim(
    files: &[PathBuf],
    config_root: &Path,
    deliver: impl Fn(Vec<PathBuf>) + Send + Sync + 'static,
) -> bool {
    // The running copy can have another working folder.
    let files: Vec<PathBuf> = files
        .iter()
        .map(|f| std::path::absolute(f).unwrap_or_else(|_| f.clone()))
        .collect();
    let on_message = move |msg: Vec<u8>| match decode(&msg) {
        Some(paths) => deliver(paths),
        None => log::warn!("one running copy: ignored a message that is not a launch request"),
    };
    match platform::claim_instance(
        &instance_name(config_root),
        config_root,
        &encode(&files),
        Box::new(on_message),
    ) {
        InstanceClaim::First => true,
        InstanceClaim::Forwarded => {
            log::info!("Flexdrum already runs; sent it {} file(s)", files.len());
            false
        }
        InstanceClaim::Unavailable(why) => {
            log::warn!("one running copy: cannot check for another copy ({why}); starting");
            true
        }
    }
}

/// The socket or pipe name for the copy that uses `config_root`: the same folder always gives
/// the same name, a different folder another.
pub fn instance_name(config_root: &Path) -> String {
    // FNV-1a: stable across Rust versions, unlike `DefaultHasher`.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in platform::path_to_bytes(config_root) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("flexdrum-{h:016x}")
}

/// A launch request: [`MAGIC`], then each path as a little-endian u32 length and its bytes.
pub fn encode(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    for p in paths {
        let bytes = platform::path_to_bytes(p);
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out
}

/// The paths in a launch request, or None when `msg` is not one.
pub fn decode(msg: &[u8]) -> Option<Vec<PathBuf>> {
    let mut rest = msg.strip_prefix(MAGIC)?;
    let mut paths = Vec::new();
    while !rest.is_empty() {
        let (len, tail) = rest.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        if len == 0 || len > tail.len() {
            return None;
        }
        let (bytes, tail) = tail.split_at(len);
        paths.push(platform::path_from_bytes(bytes)?);
        rest = tail;
    }
    Some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trips() {
        let paths = vec![
            PathBuf::from("/scans/roll 12/frame 01.fff"),
            PathBuf::from("/scans/ünïcödé/frame.3f"),
        ];
        assert_eq!(decode(&encode(&paths)), Some(paths));
        assert_eq!(decode(&encode(&[])), Some(Vec::new()));
    }

    #[test]
    fn rejects_other_messages() {
        assert_eq!(decode(b""), None);
        assert_eq!(decode(b"GET / HTTP/1.1\r\n"), None);
        let mut cut = encode(&[PathBuf::from("/a/b.fff")]);
        cut.pop();
        assert_eq!(decode(&cut), None);
        let mut empty = MAGIC.to_vec();
        empty.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(decode(&empty), None);
    }

    #[test]
    fn name_follows_the_config_folder() {
        let a = instance_name(Path::new("/home/a/.config/Flexdrum"));
        assert_eq!(a, instance_name(Path::new("/home/a/.config/Flexdrum")));
        assert_ne!(a, instance_name(Path::new("/tmp/test-config")));
        assert!(a.starts_with("flexdrum-") && a.len() == "flexdrum-".len() + 16);
    }

    #[test]
    fn second_launch_reaches_the_first() {
        let dir = std::env::temp_dir().join(format!("flexdrum-si-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        assert!(claim(&[], &dir, move |p| {
            let _ = tx.lock().unwrap().send(p);
        }));
        let file = dir.join("frame.fff");
        assert!(!claim(std::slice::from_ref(&file), &dir, |_| {}));
        let got = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(got, vec![file]);
        // A launch with no files still reaches it (to bring the window to the front).
        assert!(!claim(&[], &dir, |_| {}));
        let got = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(got.is_empty());
    }
}
