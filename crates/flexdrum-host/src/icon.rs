//! The icon's pictures, drawn here from the app icon's shape (Lucide's "scan-line"): the corners
//! with a scan line when ready, a filled field in use, and an exclamation mark for attention.

use crate::face::Look;

/// Pixels per side; the system makes it smaller.
pub const SIZE: u32 = 64;
/// The shape's own grid.
const GRID: f32 = 24.0;
/// Half the width of a line.
const PEN: f32 = 1.0;

fn segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = (p.0 - a.0) * dx + (p.1 - a.1) * dy;
    let t = (along / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// Distance from `p` to the middle of the nearest line of the shape.
fn distance(p: (f32, f32), look: Look) -> f32 {
    // One corner, mirrored to the other three.
    let c = (p.0.min(GRID - p.0), p.1.min(GRID - p.1));
    let arc = if c.0 < 5.0 && c.1 < 5.0 {
        ((c.0 - 5.0).hypot(c.1 - 5.0) - 2.0).abs()
    } else {
        f32::MAX
    };
    let corner =
        arc.min(segment(c, (3.0, 7.0), (3.0, 5.0)))
            .min(segment(c, (5.0, 3.0), (7.0, 3.0)));
    let middle = match look {
        Look::Ready => segment(p, (7.0, 12.0), (17.0, 12.0)),
        Look::InUse => {
            let (x, y) = ((p.0 - 12.0).abs() - 4.0, (p.1 - 12.0).abs() - 4.0);
            x.max(0.0).hypot(y.max(0.0))
        }
        Look::Attention => {
            segment(p, (12.0, 7.5), (12.0, 12.5)).min((p.0 - 12.0).hypot(p.1 - 16.5) - 0.2)
        }
    };
    corner.min(middle)
}

/// How much of a pixel a shape covers whose edge is `d` grid units away (inside is negative).
fn cover(d: f32, pixel: f32) -> f32 {
    (0.5 - d / pixel).clamp(0.0, 1.0)
}

/// The shape alone, black with alpha: the macOS menu bar colors it.
pub fn template(look: Look) -> Vec<u8> {
    let pixel = GRID / SIZE as f32;
    pixels(|x, y| {
        let a = cover(
            distance(((x + 0.5) * pixel, (y + 0.5) * pixel), look) - PEN,
            pixel,
        );
        [0, 0, 0, (a * 255.0).round() as u8]
    })
}

/// The shape on a tile with a color, which shows on a light and on a dark task bar.
pub fn tile(look: Look) -> Vec<u8> {
    let (tile, pen) = match look {
        Look::Ready | Look::InUse => ([0xe6, 0xa1, 0x3b], [0x1d, 0x1a, 0x16]),
        Look::Attention => ([0xc9, 0x3c, 0x2e], [0xff, 0xff, 0xff]),
    };
    let side = SIZE as f32;
    pixels(|x, y| {
        let (x, y) = (x + 0.5, y + 0.5);
        // A rounded square to the edges.
        let round = side * 0.2;
        let half = side / 2.0 - round;
        let (dx, dy) = (
            ((x - side / 2.0).abs() - half).max(0.0),
            ((y - side / 2.0).abs() - half).max(0.0),
        );
        let back = cover(dx.hypot(dy) - round, 1.0);
        // The shape at four fifths, in the middle.
        let pixel = GRID / (side * 0.8);
        let p = (
            (x - side / 2.0) * pixel + GRID / 2.0,
            (y - side / 2.0) * pixel + GRID / 2.0,
        );
        let line = cover(distance(p, look) - PEN * 1.15, pixel);
        let mix = |i: usize| (tile[i] as f32 * (1.0 - line) + pen[i] as f32 * line).round() as u8;
        [mix(0), mix(1), mix(2), (back * 255.0).round() as u8]
    })
}

fn pixels(at: impl Fn(f32, f32) -> [u8; 4]) -> Vec<u8> {
    (0..SIZE * SIZE)
        .flat_map(|i| at((i % SIZE) as f32, (i / SIZE) as f32))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_looks_differ_without_color() {
        // The menu bar shows only the alpha.
        let all = [Look::Ready, Look::InUse, Look::Attention].map(template);
        let apart = |a: &[u8], b: &[u8]| {
            (a.chunks(4).zip(b.chunks(4)))
                .filter(|(a, b)| a[3].abs_diff(b[3]) > 128)
                .count()
        };
        let pixels = (SIZE * SIZE) as usize;
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            assert!(apart(&all[i], &all[j]) > pixels / 50, "{i} {j}");
        }
        assert_eq!(all[0].len(), pixels * 4);
        // The corners of the picture are empty, and the tile's middle is not.
        assert_eq!(tile(Look::Ready)[3], 0);
        let middle = (pixels / 2 + SIZE as usize / 2) * 4;
        assert_eq!(tile(Look::Ready)[middle + 3], 255);
    }
}
