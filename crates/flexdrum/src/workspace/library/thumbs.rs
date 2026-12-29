//! The thumbnails of the Library's scans in memory. They load when their cells come into view,
//! a few at a time off the main thread, and the ones not seen for longest leave again, so a
//! library of any size holds [`KEPT`] of them at most.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::*;

use super::{Workspace, thumb_image};

/// Thumbnails kept in memory: about 100 MB, and more than a large screen shows at once.
const KEPT: usize = 600;
/// Thumbnails loaded before the grid draws again.
const BATCH: usize = 24;
/// Thumbnails that wait to be loaded: a fast scroll drops those it passed.
const WAITING: usize = 400;

struct Held<T> {
    image: T,
    /// The view that last showed it.
    seen: u64,
}

/// The images in memory (`T`) by scan id, and the ones to load.
pub(super) struct Thumbs<T = Arc<RenderImage>> {
    held: HashMap<i64, Held<T>>,
    /// Asked for and not in memory: being loaded, or none is stored.
    asked: HashSet<i64>,
    /// To load, the most wanted last.
    waiting: Vec<i64>,
    loading: bool,
    /// Counts the times the grid was drawn.
    view: u64,
}

impl<T> Default for Thumbs<T> {
    fn default() -> Self {
        Thumbs {
            held: HashMap::new(),
            asked: HashSet::new(),
            waiting: Vec::new(),
            loading: false,
            view: 0,
        }
    }
}

impl<T> Thumbs<T> {
    pub fn get(&self, scan: i64) -> Option<&T> {
        self.held.get(&scan).map(|h| &h.image)
    }

    /// The grid is drawn anew: what it does not show now may leave memory.
    pub fn next_view(&mut self) {
        self.view += 1;
    }

    /// `scans` show: keeps their thumbnails and queues the ones not in memory, the first of
    /// them to load first.
    pub fn want(&mut self, scans: &[i64]) {
        for &scan in scans.iter().rev() {
            if let Some(h) = self.held.get_mut(&scan) {
                h.seen = self.view;
            } else if !self.asked.contains(&scan) && !self.waiting.contains(&scan) {
                self.waiting.push(scan);
            }
        }
        let extra = self.waiting.len().saturating_sub(WAITING);
        self.waiting.drain(..extra);
    }

    /// The next ones to load; empty when there are none.
    fn take(&mut self) -> Vec<i64> {
        let at = self.waiting.len().saturating_sub(BATCH);
        let next: Vec<i64> = self.waiting.drain(at..).rev().collect();
        self.asked.extend(&next);
        next
    }

    /// Keeps the loaded images. One forgotten since it was asked for is out of date.
    fn keep(&mut self, loaded: Vec<(i64, T)>) {
        for (scan, image) in loaded {
            if self.asked.remove(&scan) {
                let seen = self.view;
                self.held.insert(scan, Held { image, seen });
            }
        }
        let extra = self.held.len().saturating_sub(KEPT);
        if extra == 0 {
            return;
        }
        // Never one that shows now: it would load again at once.
        let mut old: Vec<(u64, i64)> = (self.held.iter())
            .filter(|(_, h)| h.seen < self.view)
            .map(|(&scan, h)| (h.seen, scan))
            .collect();
        old.sort_unstable();
        for (_, scan) in old.into_iter().take(extra) {
            self.held.remove(&scan);
        }
    }

    /// The scan's thumbnail changed: it loads again when it shows.
    pub fn forget(&mut self, scan: i64) {
        self.held.remove(&scan);
        self.asked.remove(&scan);
    }
}

impl Workspace {
    /// Loads the thumbnails of `scans`, which show now, unless they are in memory.
    pub(in crate::workspace) fn want_thumbs(&mut self, scans: &[i64], cx: &mut Context<Self>) {
        let Some(lib) = self.library.reader.clone() else {
            return;
        };
        let thumbs = &mut self.library.thumbs;
        thumbs.want(scans);
        if thumbs.loading || thumbs.waiting.is_empty() {
            return;
        }
        thumbs.loading = true;
        cx.spawn(async move |this, cx| {
            loop {
                let next = this.update(cx, |w, _| {
                    let next = w.library.thumbs.take();
                    w.library.thumbs.loading = !next.is_empty();
                    next
                });
                let Some(next) = next.ok().filter(|n| !n.is_empty()) else {
                    return;
                };
                let lib = lib.clone();
                let loaded = cx
                    .background_executor()
                    .spawn(async move {
                        next.into_iter()
                            .filter_map(|id| Some((id, thumb_image(&lib.thumbnail(id).ok()??))))
                            .collect::<Vec<_>>()
                    })
                    .await;
                let _ = this.update(cx, |w, cx| {
                    w.library.thumbs.keep(loaded);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{BATCH, KEPT, Thumbs, WAITING};

    fn load(t: &mut Thumbs<i64>) -> usize {
        let mut n = 0;
        loop {
            let next = t.take();
            if next.is_empty() {
                return n;
            }
            n += next.len();
            t.keep(next.into_iter().map(|s| (s, s)).collect());
        }
    }

    #[test]
    fn the_first_in_view_loads_first_and_once() {
        let mut t = Thumbs::<i64>::default();
        t.want(&(0..100).collect::<Vec<_>>());
        assert_eq!(t.take(), (0..BATCH as i64).collect::<Vec<_>>());
        // Being loaded, or with none stored: not asked for again.
        t.want(&[0, 1]);
        assert_eq!(t.take()[0], BATCH as i64);
    }

    #[test]
    fn a_fast_scroll_drops_what_it_passed() {
        let mut t = Thumbs::<i64>::default();
        for k in 0..100 {
            t.want(&(k * 10..k * 10 + 10).collect::<Vec<_>>());
        }
        assert_eq!(t.take()[0], 990);
        assert_eq!(load(&mut t), WAITING - BATCH);
        assert_eq!(t.get(0), None);
    }

    #[test]
    fn the_longest_unseen_leave_and_what_shows_stays() {
        let mut t = Thumbs::<i64>::default();
        for k in 0..(KEPT as i64 / 100 + 2) {
            t.next_view();
            // Scan -1 (the selected one) shows in every view.
            t.want(&[-1]);
            t.want(&(k * 100..k * 100 + 100).collect::<Vec<_>>());
            load(&mut t);
        }
        assert_eq!(t.held.len(), KEPT);
        assert_eq!(t.get(-1), Some(&-1));
        assert_eq!(t.get(0), None);
        // It loads again when it shows again.
        t.want(&[0]);
        assert_eq!(load(&mut t), 1);
    }

    #[test]
    fn an_image_forgotten_while_it_loads_is_not_kept() {
        let mut t = Thumbs::<i64>::default();
        t.want(&[7]);
        let old = t.take();
        t.forget(7);
        t.keep(old.into_iter().map(|s| (s, 0)).collect());
        assert_eq!(t.get(7), None);
        t.want(&[7]);
        assert_eq!(t.take(), [7]);
    }
}
