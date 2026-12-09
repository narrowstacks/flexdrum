//! Scans a host finished for a client whose connection dropped, kept until that client reconnects
//! and collects them, or until they expire. Past a memory bound their rows wait in a file, so a
//! host short of RAM can keep a whole 848 scan.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use flexdrum_imaging::image::Image;

use super::ClientId;
use super::wire::{WireEvent, WireJobFailure};
use crate::spill::{self, HeldImage};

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
            memory: spill::MEMORY_BOUND,
            dir: spill::folder("host"),
        }
    }
}

/// Clients whose scans are kept at once; one more replaces the one kept longest.
const MAX_CLIENTS: usize = 4;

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
    pub image: HeldImage,
    pub event: WireEvent,
    pub failed: Option<WireJobFailure>,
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
            .map(|s| s.image.in_memory())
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
            self.in_memory() + scans.iter().map(|s| s.image.in_memory()).sum::<usize>();
        for k in results {
            let over = memory + k.image.data.len() * 2 > self.config.memory;
            let image = HeldImage::hold(k.image, over.then_some(self.config.dir.as_path()));
            memory += image.in_memory();
            log::info!("keeping scan {} for client {client:?}", k.job);
            scans.push(Arc::new(HeldScan {
                job: k.job,
                image,
                event: k.event,
                failed: k.failed,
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
            .map(|s| (s.job, s.image.file().map(Path::to_path_buf)))
            .collect();
        v.sort_by_key(|(j, _)| *j);
        v
    }
}
