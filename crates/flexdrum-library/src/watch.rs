//! Follows the imported folders while the app runs: the OS reports what changes in them
//! (`notify`), and [`Library::sync_paths`] brings the library in step. A folder is read as a
//! whole when it starts to be followed, so what changed while the app was closed, or while its
//! drive was not connected, is found too.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use notify::event::{EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher as _};

use crate::import::{disk_is_there, is_scan_file};
use crate::{Library, SyncReport};

/// A path is looked at once nothing happened to it for this long.
const QUIET: Duration = Duration::from_secs(2);
/// Changes this close together are looked at as one. Windows and Linux report a rename as two
/// changes, the old name and the new one: apart, the scan would be missing for a moment.
const TOGETHER: Duration = Duration::from_millis(500);
/// A file that is still being written, or locked, is looked at less and less often.
const MAX_WAIT: Duration = Duration::from_secs(60);
/// How often it checks whether a folder came back or went away.
const CHECK_FOLDERS: Duration = Duration::from_secs(15);
/// How often it reads a folder that the OS cannot report changes of.
const READ_AGAIN: Duration = Duration::from_secs(600);

enum Msg {
    Changed(notify::Result<notify::Event>),
    Folders,
    Stop,
}

/// The paths to look at, and when.
#[derive(Default)]
struct Pending(HashMap<PathBuf, (Instant, Duration)>);

impl Pending {
    /// Something happened to `path` at `now`.
    fn changed(&mut self, path: PathBuf, now: Instant) {
        self.0.insert(path, (now + QUIET, QUIET));
    }

    /// `path` was looked at after `waited` and cannot be read yet.
    fn again(&mut self, path: PathBuf, waited: Duration, now: Instant) {
        let wait = (waited * 2).min(MAX_WAIT);
        self.0.entry(path).or_insert((now + wait, wait));
    }

    /// Takes the paths that are due, with how long each one waited. Those due `TOGETHER` with
    /// them come too.
    fn due(&mut self, now: Instant) -> Vec<(PathBuf, Duration)> {
        if self.next().is_none_or(|at| at > now) {
            return Vec::new();
        }
        let due: Vec<_> = (self.0.iter())
            .filter(|(_, (at, _))| *at <= now + TOGETHER)
            .map(|(p, (_, wait))| (p.clone(), *wait))
            .collect();
        for (p, _) in &due {
            self.0.remove(p);
        }
        due
    }

    fn next(&self) -> Option<Instant> {
        self.0.values().map(|(at, _)| *at).min()
    }
}

/// The paths of `e` that can matter to the library.
fn changed_paths(e: notify::Event) -> Vec<PathBuf> {
    // A change of a folder's own data says nothing that its files' events do not.
    let data = match e.kind {
        EventKind::Access(_) => return Vec::new(),
        EventKind::Modify(ModifyKind::Name(_)) => false,
        EventKind::Modify(_) => true,
        _ => false,
    };
    let matters = |p: &PathBuf| is_scan_file(p) || (!data && !p.is_file());
    e.paths.into_iter().filter(matters).collect()
}

/// Follows the imported folders on a thread of its own until it is dropped.
pub struct FolderWatch {
    tx: Sender<Msg>,
}

impl FolderWatch {
    /// `now` gives the time that changes are recorded with; `changed` gets each report that
    /// changes what the library shows, on the watcher's thread.
    pub fn start(
        library: Arc<Library>,
        now: impl Fn() -> i64 + Send + 'static,
        changed: impl Fn(SyncReport) + Send + 'static,
    ) -> std::io::Result<FolderWatch> {
        let (tx, rx) = channel();
        let events = tx.clone();
        std::thread::Builder::new()
            .name("library-folders".into())
            .spawn(move || {
                let os = notify::recommended_watcher(move |e| {
                    let _ = events.send(Msg::Changed(e));
                })
                .map_err(|e| log::warn!("changes in library folders are not reported: {e}"))
                .ok();
                Follower {
                    library,
                    os,
                    followed: HashMap::new(),
                    pending: Pending::default(),
                    lost: false,
                }
                .run(&rx, &now, &changed)
            })?;
        Ok(FolderWatch { tx })
    }

    /// The imported folders changed: follow the new ones now.
    pub fn folders_changed(&self) {
        let _ = self.tx.send(Msg::Folders);
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

struct Follower {
    library: Arc<Library>,
    os: Option<notify::RecommendedWatcher>,
    /// The folders followed now. For one that the OS does not report on: when it was read last.
    followed: HashMap<PathBuf, Option<Instant>>,
    pending: Pending,
    /// A followed folder is gone: possibly renamed.
    lost: bool,
}

impl Follower {
    fn run(mut self, rx: &Receiver<Msg>, now: &dyn Fn() -> i64, changed: &dyn Fn(SyncReport)) {
        self.check_folders();
        let mut check_at = Instant::now() + CHECK_FOLDERS;
        loop {
            let wake = self.pending.next().map_or(check_at, |t| t.min(check_at));
            match rx.recv_timeout(wake.saturating_duration_since(Instant::now())) {
                Ok(Msg::Changed(Ok(e))) => self.event(e),
                Ok(Msg::Changed(Err(e))) => {
                    log::warn!("watching library folders: {e}");
                    self.follow_again(&e.paths);
                    self.read_all();
                }
                Ok(Msg::Folders) => self.check_folders(),
                Err(RecvTimeoutError::Timeout) => {}
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            }
            if Instant::now() >= check_at {
                self.check_folders();
                check_at = Instant::now() + CHECK_FOLDERS;
            }
            self.sync(now, changed);
        }
    }

    fn event(&mut self, e: notify::Event) {
        // The OS dropped some events.
        if e.need_rescan() {
            return self.read_all();
        }
        // A followed folder went away. Its watch ended with it, also when the folder (or its
        // drive) is back already.
        if matches!(
            e.kind,
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
        ) {
            self.follow_again(&e.paths);
        }
        let now = Instant::now();
        for p in changed_paths(e) {
            self.pending.changed(p, now);
        }
    }

    /// Starts to follow those of `paths` that are followed folders from the beginning.
    fn follow_again(&mut self, paths: &[PathBuf]) {
        let mut any = false;
        for p in paths {
            if self.followed.contains_key(p) {
                self.unfollow(p);
                any = true;
            }
        }
        if any {
            self.check_folders();
        }
    }

    fn unfollow(&mut self, folder: &Path) {
        if self.followed.remove(folder).flatten().is_none()
            && let Some(os) = &mut self.os
        {
            // Fails when the folder is gone, and its watch with it.
            let _ = os.unwatch(folder);
        }
        self.lost |= !folder.is_dir() && disk_is_there(folder);
        self.pending.changed(folder.to_path_buf(), Instant::now());
    }

    fn read_all(&mut self) {
        let now = Instant::now();
        for f in self.followed.keys() {
            self.pending.changed(f.clone(), now);
        }
    }

    /// Follows the imported folders that are there now and drops the others. A folder that
    /// came or went is read as a whole.
    fn check_folders(&mut self) {
        let all = self.library.folders();
        let now = Instant::now();
        let here: HashSet<&PathBuf> = all.iter().filter(|f| f.is_dir()).collect();
        let gone: Vec<PathBuf> = (self.followed.keys())
            .filter(|f| !here.contains(f))
            .cloned()
            .collect();
        for f in gone {
            self.unfollow(&f);
        }
        for f in here {
            match self.followed.get(f) {
                None => {
                    let reported = self.watch(f);
                    self.followed.insert(f.clone(), (!reported).then_some(now));
                }
                Some(Some(read)) if now.duration_since(*read) >= READ_AGAIN => {
                    self.followed.insert(f.clone(), Some(now));
                }
                Some(_) => continue,
            }
            self.pending.changed(f.clone(), now);
        }
    }

    fn watch(&mut self, folder: &Path) -> bool {
        let Some(os) = &mut self.os else { return false };
        os.watch(folder, RecursiveMode::Recursive)
            .map_err(|e| log::warn!("changes in {} are not reported: {e}", folder.display()))
            .is_ok()
    }

    fn sync(&mut self, now: &dyn Fn() -> i64, changed: &dyn Fn(SyncReport)) {
        let due = self.pending.due(Instant::now());
        if due.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = due.iter().map(|(p, _)| p.clone()).collect();
        let mut rep = match self.library.sync_paths(&paths, now()) {
            Ok(r) => r,
            Err(e) => {
                // The database is busy, for example.
                log::warn!("library folders: {e}");
                for (p, waited) in due {
                    self.pending.again(p, waited, Instant::now());
                }
                return;
            }
        };
        if std::mem::take(&mut self.lost) {
            match self.library.relink_nearby(now()) {
                Ok(r) => {
                    rep.gone = rep.gone.saturating_sub(r.relinked.len());
                    rep.relinked.extend(r.relinked);
                }
                Err(e) => log::warn!("library folders: {e}"),
            }
        }
        let waited: HashMap<_, _> = due.into_iter().collect();
        for p in &rep.busy {
            let w = waited.get(p).copied().unwrap_or(QUIET / 2);
            self.pending.again(p.clone(), w, Instant::now());
        }
        if !rep.relinked.is_empty() {
            // An imported folder may have moved.
            self.check_folders();
        }
        if rep.changed() {
            changed(rep);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_waits_until_nothing_happened_to_it_for_a_while() {
        let t = Instant::now();
        let a = PathBuf::from("/s/a.fff");
        let mut p = Pending::default();
        p.changed(a.clone(), t);
        p.changed(a.clone(), t + Duration::from_secs(1));
        assert!(p.due(t + QUIET).is_empty(), "it was written again");
        let due = p.due(t + QUIET + Duration::from_secs(1));
        assert_eq!(due, [(a.clone(), QUIET)]);
        assert_eq!(p.next(), None);
        // Still being written: it waits longer each time.
        p.again(a.clone(), QUIET, t);
        assert!(p.due(t + QUIET).is_empty());
        assert_eq!(p.due(t + QUIET * 2), [(a.clone(), QUIET * 2)]);
        p.again(a.clone(), MAX_WAIT, t);
        assert_eq!(p.due(t + MAX_WAIT), [(a, MAX_WAIT)]);
    }

    #[test]
    fn both_names_of_a_rename_are_looked_at_together() {
        let t = Instant::now();
        let (old, new) = (PathBuf::from("/s/roll"), PathBuf::from("/s/Roll 7"));
        let mut p = Pending::default();
        p.changed(old.clone(), t);
        p.changed(new.clone(), t + Duration::from_millis(20));
        p.changed(PathBuf::from("/s/later.fff"), t + QUIET / 2);
        let mut due: Vec<_> = p.due(t + QUIET).into_iter().map(|(p, _)| p).collect();
        due.sort();
        assert_eq!(due, [new, old]);
        assert_eq!(p.next(), Some(t + QUIET / 2 + QUIET));
    }

    #[test]
    fn only_scans_and_folders_matter() {
        use notify::event::{AccessKind, CreateKind, DataChange};
        let dir = crate::test_util::temp_dir("watch-paths");
        let (scan, note) = (dir.join("a.fff"), dir.join("a.txt"));
        std::fs::write(&scan, b"x").unwrap();
        std::fs::write(&note, b"x").unwrap();
        let of = |kind| {
            let mut e = notify::Event::new(kind);
            e.paths = vec![scan.clone(), note.clone(), dir.clone()];
            changed_paths(e)
        };
        assert_eq!(
            of(EventKind::Create(CreateKind::Any)),
            [scan.clone(), dir.clone()]
        );
        assert_eq!(
            of(EventKind::Modify(ModifyKind::Data(DataChange::Any))),
            std::slice::from_ref(&scan)
        );
        assert!(of(EventKind::Access(AccessKind::Any)).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
