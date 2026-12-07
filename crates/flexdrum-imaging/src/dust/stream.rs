//! Auto's filters on a band of the scan a row at a time, each holding only the rows it still
//! needs rather than the band. The arithmetic is the whole-band filters' own, in the same order,
//! so each row comes out the same to the bit.

use super::{boxes, lut, px_density};
use crate::image::Image;

/// Box blur of width `2r + 1` along one row, edges clamped: [`super::box_pass`]'s row.
pub(super) fn box_row(src: &[f32], out: &mut [f32], r: usize) {
    let w = src.len();
    let norm = 1.0 / (2 * r + 1) as f32;
    let r = r as isize;
    let get = |i: isize| src[i.clamp(0, w as isize - 1) as usize];
    let mut acc: f32 = (-r..=r).map(get).sum();
    for (i, o) in out.iter_mut().enumerate() {
        *o = acc * norm;
        acc += get(i as isize + r + 1) - get(i as isize - r);
    }
}

/// A band's rows in order, `w` wide.
pub(super) trait Rows: Send {
    fn next(&mut self, out: &mut [f32]);
}

/// Mean density of the three channels of rows `c0..` of a scan.
pub(super) struct Density<'a> {
    linear: &'a Image,
    y: usize,
}

impl<'a> Density<'a> {
    pub(super) fn new(linear: &'a Image, c0: usize) -> Density<'a> {
        Density { linear, y: c0 }
    }
}

impl Rows for Density<'_> {
    fn next(&mut self, out: &mut [f32]) {
        let lut = lut();
        for (o, p) in out
            .iter_mut()
            .zip(self.linear.row(self.y).as_chunks::<3>().0)
        {
            *o = px_density(lut, p);
        }
        self.y += 1;
    }
}

/// Box blur of width `2r + 1` down the columns of `h` rows, edges clamped: [`super::box_pass`]
/// down columns, holding `2r + 3` rows of its input.
struct Column {
    r: usize,
    h: usize,
    /// Input row `j` at `j % ring.len()`.
    ring: Vec<Vec<f32>>,
    got: usize,
    next: usize,
    acc: Vec<f32>,
}

impl Column {
    fn new(w: usize, h: usize, r: usize) -> Column {
        Column {
            r,
            h,
            ring: vec![vec![0.0; w]; (2 * r + 3).min(h)],
            got: 0,
            next: 0,
            acc: vec![0.0; w],
        }
    }

    /// The next row out, reading input rows with `src` as it needs them.
    fn next(&mut self, out: &mut [f32], mut src: impl FnMut(&mut [f32])) {
        let (h, i) = (self.h, self.next);
        let n = self.ring.len();
        while self.got <= (i + self.r + 1).min(h - 1) {
            src(&mut self.ring[self.got % n]);
            self.got += 1;
        }
        let ring = &self.ring;
        let row = |j: isize| &ring[j.clamp(0, h as isize - 1) as usize % n];
        let norm = 1.0 / (2 * self.r + 1) as f32;
        let r = self.r as isize;
        if i == 0 {
            for (x, a) in self.acc.iter_mut().enumerate() {
                *a = (-r..=r).map(|j| row(j)[x]).sum();
            }
        }
        let (add, sub) = (row(i as isize + r + 1), row(i as isize - r));
        for (((o, a), p), q) in out.iter_mut().zip(&mut self.acc).zip(add).zip(sub) {
            *o = *a * norm;
            *a += p - q;
        }
        self.next += 1;
    }
}

/// [`Column`] of rows that are first blurred along themselves at the same width.
struct Step {
    r: usize,
    column: Column,
    row: Vec<f32>,
}

/// [`super::gauss`] of a band's rows.
pub(super) struct Gauss<S> {
    src: S,
    steps: Vec<Step>,
}

impl<S: Rows> Gauss<S> {
    pub(super) fn new(src: S, w: usize, h: usize, sigma: f32) -> Gauss<S> {
        let steps = boxes(sigma)
            .into_iter()
            .map(|b| (b - 1) / 2)
            // A box of one pixel copies its input.
            .filter(|&r| r > 0)
            .map(|r| Step {
                r,
                column: Column::new(w, h, r),
                row: vec![0.0; w],
            })
            .collect();
        Gauss { src, steps }
    }
}

fn pull<S: Rows>(steps: &mut [Step], src: &mut S, out: &mut [f32]) {
    match steps.split_last_mut() {
        None => src.next(out),
        Some((Step { r, column, row }, before)) => column.next(out, |slot| {
            pull(before, src, row);
            box_row(row, slot, *r);
        }),
    }
}

impl<S: Rows> Rows for Gauss<S> {
    fn next(&mut self, out: &mut [f32]) {
        pull(&mut self.steps, &mut self.src, out);
    }
}

/// `f` of each row of `src`, with the row's index.
pub(super) struct Map<S, F> {
    src: S,
    f: F,
    y: usize,
}

impl<S: Rows, F: FnMut(usize, &mut [f32]) + Send> Map<S, F> {
    pub(super) fn new(src: S, f: F) -> Map<S, F> {
        Map { src, f, y: 0 }
    }
}

impl<S: Rows, F: FnMut(usize, &mut [f32]) + Send> Rows for Map<S, F> {
    fn next(&mut self, out: &mut [f32]) {
        self.src.next(out);
        (self.f)(self.y, out);
        self.y += 1;
    }
}

/// [`Column`] of `src`'s rows.
pub(super) struct Down<S> {
    src: S,
    column: Column,
}

impl<S: Rows> Down<S> {
    pub(super) fn new(src: S, w: usize, h: usize, r: usize) -> Down<S> {
        Down {
            src,
            column: Column::new(w, h, r),
        }
    }
}

impl<S: Rows> Rows for Down<S> {
    fn next(&mut self, out: &mut [f32]) {
        let src = &mut self.src;
        self.column.next(out, |slot| src.next(slot));
    }
}

/// Runs each of `streams` for `h` rows on a thread of its own, and calls `f(y, rows)` with row
/// `y` of every stream, for each row in order.
pub(super) fn zip(
    streams: Vec<Box<dyn Rows + '_>>,
    w: usize,
    h: usize,
    mut f: impl FnMut(usize, &[Vec<f32>]),
) {
    use std::sync::mpsc::{channel, sync_channel};
    // A few rows in flight per stream, so the threads rarely wait on one another. Rows go back
    // to their stream once used, so a band allocates only those.
    const AHEAD: usize = 8;
    std::thread::scope(|s| {
        let ends: Vec<_> = streams
            .into_iter()
            .map(|mut stream| {
                let (tx, rx) = sync_channel(AHEAD);
                let (back, spare) = channel::<Vec<f32>>();
                s.spawn(move || {
                    for _ in 0..h {
                        let mut row = spare.try_recv().unwrap_or_else(|_| vec![0.0; w]);
                        stream.next(&mut row);
                        if tx.send(row).is_err() {
                            return;
                        }
                    }
                });
                (rx, back)
            })
            .collect();
        let mut rows = Vec::with_capacity(ends.len());
        for y in 0..h {
            for (rx, _) in &ends {
                let Ok(row) = rx.recv() else { return };
                rows.push(row);
            }
            f(y, &rows);
            for (row, (_, back)) in rows.drain(..).zip(&ends) {
                // The stream may be done already.
                back.send(row).ok();
            }
        }
    });
}
