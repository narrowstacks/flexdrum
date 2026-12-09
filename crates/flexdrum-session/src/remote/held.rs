//! Scans a host finished for a client whose connection dropped, kept until that client reconnects
//! and collects them, or until they expire. Past a memory bound their rows wait in a file, so a
//! host short of RAM can keep a whole 848 scan.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use flexdrum_imaging::image::Image;

use super::ClientId;
use super::wire::{self, WireEvent, WireJobFailure};

/// How long a host keeps scans for a client that dropped, how many bytes of them it keeps in
/// memory, and where the rest wait.
#[derive(Clone, Debug)]
pub struct HoldConfig {
    pub keep_for: Duration,
    pub memory: usize,
    pub dir: PathBuf,
}

impl Default for HoldConfig {
    fn default() -> HoldConfig {
        HoldConfig {
            keep_for: Duration::from_secs(12 * 3600),
            memory: 256 << 20,
            dir: std::env::temp_dir().join("flexdrum-host"),
        }
    }
}

/// Clients whose scans are kept at once; one more replaces the one kept longest.
const MAX_CLIENTS: usize = 4;
const PREFIX: &str = "flexdrum-held-";
const EXT: &str = "rows";

/// A job's result as the session sent it: the image, the event that carries it (Scanned or
/// Partial, without pixels) and, after a partial scan, the job's failure.
pub(super) struct Kept {
    pub job: u64,
    pub image: Image,
    pub event: WireEvent,
    pub failed: Option<WireJobFailure>,
}

/// A kept result, its rows in memory or in a file.
pub(super) struct HeldScan {
    pub job: u64,
    pub width: u32,
    pub height: u32,
    pub event: WireEvent,
    pub failed: Option<WireJobFailure>,
    rows: Rows,
}

enum Rows {
    Memory(Vec<u16>),
    /// Little-endian samples, as they travel.
    File(Spill),
}

/// A file of rows, deleted when dropped.
struct Spill(PathBuf);

impl Drop for Spill {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_file(&self.0) {
            log::warn!("removing {}: {e}", self.0.display());
        }
    }
}

impl HeldScan {
    fn bytes_in_memory(&self) -> usize {
        match &self.rows {
            Rows::Memory(d) => d.len() * 2,
            Rows::File(_) => 0,
        }
    }

    /// The spill file, if the rows wait in one.
    pub fn file(&self) -> Option<&Path> {
        match &self.rows {
            Rows::File(s) => Some(&s.0),
            Rows::Memory(_) => None,
        }
    }

    /// Rows `first..first + n` as little-endian bytes.
    pub fn row_bytes(&self, first: usize, n: usize) -> io::Result<Vec<u8>> {
        let row = self.width as usize * 3;
        let (a, b) = (first * row, (first + n).min(self.height as usize) * row);
        match &self.rows {
            Rows::Memory(d) => Ok(wire::sample_bytes(&d[a..b])),
            Rows::File(s) => {
                let mut f = File::open(&s.0)?;
                f.seek(SeekFrom::Start(a as u64 * 2))?;
                let mut buf = vec![0u8; (b - a) * 2];
                f.read_exact(&mut buf)?;
                Ok(buf)
            }
        }
    }
}

/// Writes `image`'s samples to a new file in `dir`.
fn spill(image: &Image, dir: &Path) -> io::Result<Spill> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    fs::create_dir_all(dir)?;
    let name = format!(
        "{PREFIX}{}-{}.{EXT}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let spill = Spill(dir.join(name));
    let mut w = BufWriter::new(File::create(&spill.0)?);
    for row in image.data.chunks(1 << 16) {
        w.write_all(&wire::sample_bytes(row))?;
    }
    w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(spill)
}

struct Batch {
    scans: Vec<Arc<HeldScan>>,
    until: Instant,
}

/// The kept scans, by client: the results of the last connection each client lost.
pub(super) struct Store {
    config: HoldConfig,
    by_client: HashMap<ClientId, Batch>,
}

impl Store {
    pub fn new(config: HoldConfig) -> Store {
        Store {
            config,
            by_client: HashMap::new(),
        }
    }

    fn in_memory(&self) -> usize {
        self.by_client
            .values()
            .flat_map(|b| &b.scans)
            .map(|s| s.bytes_in_memory())
            .sum()
    }

    /// Keeps `results` for `client`, with what is still kept for it (a job kept again replaces
    /// its older result), and starts its time again. Rows past the
    /// memory bound go to a file (or stay in memory, with a warning, when it cannot be written).
    pub fn keep(&mut self, client: ClientId, results: Vec<Kept>) {
        if results.is_empty() {
            return;
        }
        let mut scans = self
            .by_client
            .remove(&client)
            .map_or_else(Vec::new, |b| b.scans);
        scans.retain(|s| !results.iter().any(|k| k.job == s.job));
        if self.by_client.len() >= MAX_CLIENTS
            && let Some(oldest) = self
                .by_client
                .iter()
                .min_by_key(|(_, b)| b.until)
                .map(|(c, _)| *c)
        {
            log::info!("dropping the scans kept for client {oldest:?}: too many clients");
            self.by_client.remove(&oldest);
        }
        let mut memory =
            self.in_memory() + scans.iter().map(|s| s.bytes_in_memory()).sum::<usize>();
        for k in results {
            let bytes = k.image.data.len() * 2;
            let rows = if memory + bytes > self.config.memory {
                match spill(&k.image, &self.config.dir) {
                    Ok(s) => Rows::File(s),
                    Err(e) => {
                        log::warn!("keeping scan {} in memory: {e}", k.job);
                        memory += bytes;
                        Rows::Memory(k.image.data)
                    }
                }
            } else {
                memory += bytes;
                Rows::Memory(k.image.data)
            };
            log::info!("keeping scan {} for client {client:?}", k.job);
            scans.push(Arc::new(HeldScan {
                job: k.job,
                width: k.image.width as u32,
                height: k.image.height as u32,
                event: k.event,
                failed: k.failed,
                rows,
            }));
        }
        let until = Instant::now() + self.config.keep_for;
        self.by_client.insert(client, Batch { scans, until });
    }

    /// What is kept for `client` (it stays kept until the client says it arrived).
    pub fn for_client(&mut self, client: ClientId) -> Vec<Arc<HeldScan>> {
        self.expire(Instant::now());
        self.by_client
            .get(&client)
            .map_or_else(Vec::new, |b| b.scans.clone())
    }

    /// `client` received job `job`'s result.
    pub fn received(&mut self, client: ClientId, job: u64) {
        if let Some(b) = self.by_client.get_mut(&client) {
            b.scans.retain(|s| s.job != job);
            if b.scans.is_empty() {
                self.by_client.remove(&client);
            }
        }
    }

    /// Drops what was kept past its time.
    pub fn expire(&mut self, now: Instant) {
        self.by_client.retain(|c, b| {
            let keep = now < b.until;
            if !keep {
                log::info!("the scans kept for client {c:?} expired");
            }
            keep
        });
    }

    pub fn clear(&mut self) {
        self.by_client.clear();
    }

    /// Kept scans and their spill files, for tests.
    pub fn list(&self) -> Vec<(u64, Option<PathBuf>)> {
        let mut v: Vec<_> = self
            .by_client
            .values()
            .flat_map(|b| &b.scans)
            .map(|s| (s.job, s.file().map(Path::to_path_buf)))
            .collect();
        v.sort_by_key(|(j, _)| *j);
        v
    }
}

/// Deletes spill files in `dir` older than `age`: left by a host that did not end cleanly.
pub(super) fn remove_stale(dir: &Path, age: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for e in entries.flatten() {
        let path = e.path();
        let ours = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(PREFIX) && n.ends_with(EXT));
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|d| d >= age);
        if ours && old {
            log::info!("removing a stale spill file {}", path.display());
            let _ = fs::remove_file(&path);
        }
    }
}
