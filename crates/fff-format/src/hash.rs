//! The two hashes a scan library keeps of a scan file: SHA-256 of the whole file, and SHA-256 of
//! its scan data alone (the strips of IFD0, as a digest over the digest of each strip in order,
//! so moving the strips around in the file, as a metadata editor may, does not change it).
//!
//! [`FileHasher`] takes the file's bytes in order, so the hashes come out the same whether they
//! are made while the file is written ([`crate::tiff::write_hashed`]) or read back from disk.

use sha2::{Digest, Sha256};

/// A file's hashes, as hex.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHashes {
    /// SHA-256 of the whole file.
    pub content: String,
    /// SHA-256 over the digests of IFD0's strips, for a TIFF whose strips are known.
    pub scan_data: Option<String>,
    /// Bytes hashed: the file's size.
    pub size: u64,
}

/// From this many bytes at once, the two hashes run side by side on the pool.
const PARALLEL_BYTES: usize = 1 << 18;

/// Hashes a file's bytes as they stream past, in file order.
pub struct FileHasher {
    whole: Sha256,
    strip: Sha256,
    /// IFD0's strips (offset, byte count) in logical order; `None` when not hashed.
    strips: Option<Vec<(u64, u64)>>,
    /// Indexes of the non-empty strips, sorted by place in the file.
    order: Vec<usize>,
    digests: Vec<Option<[u8; 32]>>,
    /// Index into `order` of the strip being hashed.
    at: usize,
    /// File position of the next byte.
    pos: u64,
}

impl FileHasher {
    /// `strips`: IFD0's strips (offset, byte count) in logical order. Strips that overlap, or
    /// none at all, leave the scan data unhashed.
    pub fn new(strips: Option<Vec<(u64, u64)>>) -> FileHasher {
        let strips = strips.filter(|r| {
            let mut by_pos: Vec<_> = r.iter().filter(|s| s.1 > 0).collect();
            by_pos.sort();
            !r.is_empty() && by_pos.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0)
        });
        let mut order = Vec::new();
        if let Some(r) = &strips {
            order = (0..r.len()).filter(|&i| r[i].1 > 0).collect();
            order.sort_by_key(|&i| r[i].0);
        }
        FileHasher {
            whole: Sha256::new(),
            strip: Sha256::new(),
            digests: vec![None; strips.as_ref().map_or(0, Vec::len)],
            strips,
            order,
            at: 0,
            pos: 0,
        }
    }

    /// The next bytes of the file.
    pub fn update(&mut self, buf: &[u8]) {
        if self.strips.is_none() || buf.len() < PARALLEL_BYTES {
            self.whole.update(buf);
            self.update_strips(buf);
            return;
        }
        let mut whole = std::mem::take(&mut self.whole);
        let jobs: [Box<dyn FnOnce() + Send + '_>; 2] = [
            Box::new(|| whole.update(buf)),
            Box::new(|| self.update_strips(buf)),
        ];
        flexdrum_pool::map(jobs, |job| job());
        self.whole = whole;
    }

    /// The scan data's side of [`update`](Self::update).
    fn update_strips(&mut self, buf: &[u8]) {
        if let Some(r) = &self.strips {
            let (chunk_start, chunk_end) = (self.pos, self.pos + buf.len() as u64);
            while self.at < self.order.len() {
                let (off, cnt) = r[self.order[self.at]];
                if off >= chunk_end {
                    break;
                }
                let from = off.max(chunk_start);
                let to = (off + cnt).min(chunk_end);
                if to > from {
                    self.strip
                        .update(&buf[(from - chunk_start) as usize..(to - chunk_start) as usize]);
                }
                if off + cnt <= chunk_end {
                    self.digests[self.order[self.at]] = Some(self.strip.finalize_reset().into());
                    self.at += 1;
                } else {
                    break;
                }
            }
        }
        self.pos += buf.len() as u64;
    }

    pub fn finish(self) -> FileHashes {
        let scan_data = self.strips.map(|_| {
            let mut all = Sha256::new();
            for d in &self.digests {
                all.update(d.unwrap_or([0; 32]));
            }
            hex(&all.finalize())
        });
        FileHashes {
            content: hex(&self.whole.finalize()),
            scan_data,
            size: self.pos,
        }
    }
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(b: &[u8]) -> [u8; 32] {
        Sha256::digest(b).into()
    }

    #[test]
    fn chunking_does_not_change_the_hashes() {
        let file: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
        // Logical order differs from file order; one strip is empty.
        let strips = vec![(3000, 1500), (100, 900), (2000, 0)];
        let whole = {
            let mut h = FileHasher::new(Some(strips.clone()));
            h.update(&file);
            h.finish()
        };
        for step in [1, 7, 64, 999, 4096] {
            let mut h = FileHasher::new(Some(strips.clone()));
            for c in file.chunks(step) {
                h.update(c);
            }
            assert_eq!(h.finish(), whole, "chunks of {step}");
        }
        let mut all = Sha256::new();
        all.update(sha(&file[3000..4500]));
        all.update(sha(&file[100..1000]));
        all.update([0; 32]);
        assert_eq!(whole.scan_data, Some(hex(&all.finalize())));
        assert_eq!(whole.content, hex(&sha(&file)));
        assert_eq!(whole.size, 5000);
    }

    /// Pieces large enough for the two hashes to run side by side give the same hashes, with
    /// strips that start and end inside a piece.
    #[test]
    fn large_pieces_do_not_change_the_hashes() {
        let n = 3 * PARALLEL_BYTES + 777;
        let file: Vec<u8> = (0..n).map(|i| (i * 7 % 251) as u8).collect();
        let (a, b) = (PARALLEL_BYTES + 5, PARALLEL_BYTES / 2);
        let strips = vec![(a, n - a - 10), (100, b)];
        let mut all = Sha256::new();
        for &(at, len) in &strips {
            all.update(sha(&file[at..at + len]));
        }
        let want = FileHashes {
            content: hex(&sha(&file)),
            scan_data: Some(hex(&all.finalize())),
            size: n as u64,
        };
        let strips: Vec<_> = strips
            .iter()
            .map(|&(at, len)| (at as u64, len as u64))
            .collect();
        for step in [1000, PARALLEL_BYTES, PARALLEL_BYTES + 1, n] {
            let mut h = FileHasher::new(Some(strips.clone()));
            for c in file.chunks(step) {
                h.update(c);
            }
            assert_eq!(h.finish(), want, "chunks of {step}");
        }
    }

    #[test]
    fn overlapping_or_missing_strips_leave_the_scan_data_unhashed() {
        for strips in [None, Some(vec![]), Some(vec![(0, 10), (5, 10)])] {
            let mut h = FileHasher::new(strips);
            h.update(&[1; 32]);
            assert_eq!(h.finish().scan_data, None);
        }
    }
}
