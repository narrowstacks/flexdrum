//! Bending the curve on the picture: a press finds the tone under the pointer, and a drag up or
//! down moves the shown curve there. The button in Curves turns it on, and it ends with that
//! button: nobody can bend a curve that they do not see.

use flexdrum_imaging::tone::{self, LEVEL_MAX, MAX_POINTS};
use gpui_kit::*;

use super::{CurveDrag, ToneTool};
use crate::t;
use crate::workspace::tools::Tool;
use crate::workspace::{Mode, Workspace};

/// How far (levels) from the tone a point of the curve can be and still be the one that moves.
/// With a new point so close to it, the curve would get a kink.
const NEAR: i64 = 12;
/// Pointer movement (points) that is still a click, which only marks the tone.
const CLICK: f32 = 3.0;

/// The part of a curve that a drag on the picture moves.
#[derive(Clone, Debug, PartialEq)]
struct Hold {
    others: Vec<(i64, i64)>,
    rank: usize,
    at: (i64, i64),
}

/// What of a curve with `points` a drag at the tone `x` moves: the point near it, else a new one
/// on the curve, which is at `y` there. A tone outside the ends is black or white, so its end
/// moves. None: the curve has all the points that it can have.
fn hold(points: &[(i64, i64)], x: i64, y: i64) -> Option<Hold> {
    let mut others = points.to_vec();
    let x = x.clamp(points.first()?.0, points.last()?.0);
    let near = (0..points.len())
        .filter(|&n| (points[n].0 - x).abs() <= NEAR)
        .min_by_key(|&n| (points[n].0 - x).abs());
    if let Some(rank) = near {
        let at = others.remove(rank);
        return Some(Hold { others, rank, at });
    }
    let rank = points.iter().position(|p| p.0 > x)?;
    let at = (x, y);
    (points.len() < MAX_POINTS).then_some(Hold { others, rank, at })
}

/// How the picture's tone under the pointer follows the held point: its outputs with the point at
/// the bottom and at the top (see [`tone::outputs_at`]), and its output at the press.
#[derive(Clone, Copy, Debug)]
struct Lever {
    ends: (f32, f32),
    start: f32,
}

impl Lever {
    fn new(points: &[(i64, i64)], h: &Hold, x: i64, start: i64) -> Lever {
        let mut points = points.to_vec();
        if points.len() == h.others.len() {
            points.insert(h.rank, h.at);
        }
        Lever {
            ends: tone::outputs_at(&points, h.rank, x),
            start: start as f32,
        }
    }

    /// The level of the point that puts the tone `up` levels over where it was, or as near as the
    /// curve lets it.
    fn level(&self, up: f32) -> i64 {
        let (lo, hi) = self.ends;
        let part = (self.start + up - lo) / (hi - lo).max(0.01);
        (part.clamp(0.0, 1.0) * LEVEL_MAX as f32).round() as i64
    }
}

/// A press on the picture, and the point of the curve that its drag moves.
#[derive(Clone, Debug)]
pub(super) struct Bend {
    drag: CurveDrag,
    x: i64,
    lever: Lever,
    /// Where the pointer went down, in the window.
    from: Pixels,
    moved: bool,
}

impl Workspace {
    /// Whether a press on the picture bends the curve.
    pub(in crate::workspace) fn bending(&self) -> bool {
        self.tone.tool == Some(ToneTool::Bend)
    }

    /// Esc: ends the mode, and the drag with it. False when it is off.
    pub(in crate::workspace) fn end_bend(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.bending() {
            return false;
        }
        self.end_picks();
        if self.gesture.take().is_some() {
            self.end_gesture(cx);
        }
        if !self.busy {
            self.status.clear();
        }
        cx.notify();
        true
    }

    /// Ends the mode when its button is not on the screen any more. Each frame calls it.
    pub(in crate::workspace) fn settle_bend(&mut self) {
        if self.bending() && !(self.mode() == Mode::Edit && self.tool_shown(Tool::Curves)) {
            self.end_picks();
        }
    }

    /// A press at a view point (0..1 of the shown image) and at the window's height `from`: marks
    /// the tone and takes hold of the curve there. False off the picture, and for a full curve.
    pub(in crate::workspace) fn bend_down(
        &mut self,
        view: (f32, f32),
        from: Pixels,
        cx: &mut Context<Self>,
    ) -> bool {
        self.end_nudge(cx);
        self.tone.bend = None;
        let Some((i, rect)) = self.pick_area(view) else {
            return false;
        };
        self.docs[i].end_step();
        let x = self.mark_on_curve(i, rect);
        let c = self.docs[i].setting().correction;
        let curve = self.shown_curve(i);
        // Old files can hold a curve with no points.
        let points = tone::normalize(&tone::curve(&c, curve));
        let out = tone::point_on_curve(&c, curve, x).1;
        let Some(h) = hold(&points, x, out) else {
            self.status = t!("status-curve-full", max = MAX_POINTS);
            return false;
        };
        self.tone.bend = Some(Bend {
            x: h.at.0,
            lever: Lever::new(&points, &h, x, out),
            drag: CurveDrag {
                doc: self.docs[i].id,
                curve,
                others: h.others,
                rank: h.rank,
            },
            from,
            moved: false,
        });
        true
    }

    /// The pointer went to the window's height `to`.
    pub(in crate::workspace) fn bend_move(&mut self, to: Pixels, cx: &mut Context<Self>) {
        let Some(b) = &mut self.tone.bend else { return };
        let up = f32::from(b.from - to);
        b.moved |= up.abs() > CLICK;
        if !b.moved {
            return;
        }
        let (drag, at) = (b.drag.clone(), (b.x, b.lever.level(up)));
        if self.drag_curve_point(&drag, at, cx) {
            cx.notify();
        } else {
            self.tone.bend = None;
        }
    }

    /// The button went up, or something ended the drag.
    pub(in crate::workspace) fn bend_up(&mut self) {
        self.tone.bend = None;
    }
}

#[cfg(test)]
mod tests {
    use super::{Hold, Lever, hold};
    use flexdrum_imaging::curves;

    const LINE: [(i64, i64); 2] = [(0, 0), (255, 255)];

    #[test]
    fn a_tone_between_the_points_gets_a_new_one_on_the_curve() {
        let got = hold(&LINE, 100, 104).unwrap();
        assert_eq!(
            got,
            Hold {
                others: LINE.to_vec(),
                rank: 1,
                at: (100, 104)
            }
        );
    }

    #[test]
    fn a_near_point_moves() {
        let points = [(0, 0), (100, 120), (120, 150), (255, 255)];
        let got = hold(&points, 108, 131).unwrap();
        assert_eq!((got.rank, got.at), (1, (100, 120)));
        assert_eq!(got.others, [(0, 0), (120, 150), (255, 255)]);
        assert_eq!(hold(&points, 114, 140).unwrap().at, (120, 150));
        assert_eq!(hold(&points, 140, 170).unwrap().at, (140, 170));
    }

    /// Black and white, and what the end points clip.
    #[test]
    fn the_ends_move_at_the_darkest_and_the_lightest_tones() {
        assert_eq!(hold(&LINE, 0, 0).unwrap().at, (0, 0));
        assert_eq!(hold(&LINE, 250, 250).unwrap().at, (255, 255));
        let clipped = [(60, 0), (200, 255)];
        assert_eq!(hold(&clipped, 10, 0).unwrap().rank, 0);
        assert_eq!(hold(&clipped, 255, 255).unwrap().rank, 1);
    }

    #[test]
    fn a_full_curve_takes_no_new_point_but_its_points_move() {
        let full: Vec<_> = (0..10).map(|n| (n * 28, n * 28)).collect();
        assert_eq!(hold(&full, 28 + 14, 42), None);
        assert_eq!(hold(&full, 30, 30).unwrap().rank, 1);
        assert_eq!(hold(&[], 30, 30), None);
    }

    /// One point of the pointer is one level of the tone under it, on a straight curve, on a bent
    /// one and at an end.
    #[test]
    fn the_tone_follows_the_pointer() {
        let bent = vec![(0, 0), (70, 110), (180, 160), (255, 255)];
        for points in [LINE.to_vec(), bent] {
            for x in [3, 40, 75, 128, 200, 250] {
                let out = output(&points, x);
                let h = hold(&points, x, out).unwrap();
                let lever = Lever::new(&points, &h, x, out);
                for up in [-4.0, 0.0, 3.0, 20.0] {
                    let mut p = h.others.clone();
                    p.insert(h.rank, (h.at.0, lever.level(up)));
                    let want = (out + up as i64).min(255);
                    let got = output(&p, x);
                    // Only as far as the point can go.
                    let end = matches!(lever.level(up), 0 | 255);
                    assert!(
                        end || (got - want).abs() <= 1,
                        "{x} {up}: {got}, not {want}"
                    );
                }
            }
        }
    }

    fn output(points: &[(i64, i64)], x: i64) -> i64 {
        i64::from(curves::point_curve(points)[(x << 6) as usize] >> 6)
    }
}
