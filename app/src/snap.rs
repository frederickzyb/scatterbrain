//! Window placement maths: first run layout, edge snapping and keeping
//! windows on a visible monitor. Pure functions, unit tested.

use crate::win::Rect;

pub const SNAP: i32 = 12;

/// Lay out `n` cards of `w` by `h` in tidy columns along the right edge of
/// `area`, wrapping to the next column to the left when one is full.
pub fn first_run_positions(area: &Rect, n: usize, w: i32, h: i32, gap: i32) -> Vec<(i32, i32)> {
    let per_col = ((area.height() - gap) / (h + gap)).max(1) as usize;
    (0..n)
        .map(|i| {
            let col = (i / per_col) as i32;
            let row = (i % per_col) as i32;
            (
                area.right - (col + 1) * (w + gap),
                area.top + gap + row * (h + gap),
            )
        })
        .collect()
}

/// Snap a proposed top-left `(x, y)` of a `w` by `h` window to screen edges and
/// to the edges of `others` (rects), within `SNAP` px. Nearest candidate wins.
pub fn snap(x: i32, y: i32, w: i32, h: i32, area: &Rect, others: &[Rect]) -> (i32, i32) {
    let mut xs = vec![area.left, area.right - w];
    let mut ys = vec![area.top, area.bottom - h];
    for o in others {
        // flush with the same edge, or butted against the opposite edge
        xs.extend([o.left, o.right - w, o.right, o.left - w]);
        ys.extend([o.top, o.bottom - h, o.bottom, o.top - h]);
    }
    (nearest(x, &xs), nearest(y, &ys))
}

fn nearest(v: i32, candidates: &[i32]) -> i32 {
    candidates
        .iter()
        .map(|&c| (c, (c - v).abs()))
        .filter(|&(_, d)| d <= SNAP)
        .min_by_key(|&(_, d)| d)
        .map(|(c, _)| c)
        .unwrap_or(v)
}

/// Keep a `w` by `h` window at `(x, y)` on screen: if it does not overlap any
/// work area, move it to the nearest spot inside the closest one.
pub fn keep_visible(x: i32, y: i32, w: i32, h: i32, areas: &[Rect]) -> (i32, i32) {
    let me = Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    // mostly visible already: at least half the card on some monitor
    for a in areas {
        let ix = (me.right.min(a.right) - me.left.max(a.left)).max(0);
        let iy = (me.bottom.min(a.bottom) - me.top.max(a.top)).max(0);
        if ix * iy * 2 >= w * h {
            return (x, y);
        }
    }
    let a = areas
        .iter()
        .min_by_key(|a| {
            let cx = (a.left + a.right) / 2 - (x + w / 2);
            let cy = (a.top + a.bottom) / 2 - (y + h / 2);
            cx as i64 * cx as i64 + cy as i64 * cy as i64
        })
        .copied()
        .unwrap_or(Rect {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        });
    (
        x.clamp(a.left, (a.right - w).max(a.left)),
        y.clamp(a.top, (a.bottom - h).max(a.top)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };

    #[test]
    fn first_run_is_a_right_edge_column() {
        let p = first_run_positions(&AREA, 5, 248, 192, 8);
        assert_eq!(p[0], (1920 - 256, 8));
        assert_eq!(p[1], (1920 - 256, 8 + 200));
        assert_eq!(p[4].0, 1920 - 256);
    }

    #[test]
    fn first_run_wraps_to_a_second_column() {
        let small = Rect {
            left: 0,
            top: 0,
            right: 1024,
            bottom: 700,
        };
        let p = first_run_positions(&small, 5, 248, 192, 8);
        assert_eq!(p[2].1, 8 + 2 * 200);
        assert_eq!(p[3], (1024 - 2 * 256, 8));
        assert_eq!(p[4], (1024 - 2 * 256, 208));
    }

    #[test]
    fn snaps_to_screen_edges_within_threshold() {
        assert_eq!(snap(9, 500, 248, 192, &AREA, &[]), (0, 500));
        assert_eq!(snap(13, 500, 248, 192, &AREA, &[]), (13, 500));
        assert_eq!(
            snap(1920 - 248 - 5, 1040 - 192 + 3, 248, 192, &AREA, &[]),
            (1920 - 248, 1040 - 192)
        );
    }

    #[test]
    fn snaps_to_other_windows() {
        let other = Rect {
            left: 600,
            top: 300,
            right: 848,
            bottom: 492,
        };
        // butt against its right edge, align tops
        assert_eq!(snap(855, 305, 248, 192, &AREA, &[other]), (848, 300));
        // stack below it, align lefts
        assert_eq!(snap(604, 500, 248, 192, &AREA, &[other]), (600, 492));
    }

    #[test]
    fn nearest_candidate_wins() {
        let other = Rect {
            left: 100,
            top: 0,
            right: 348,
            bottom: 192,
        };
        // 105 is 5 from 100 (other.left) and 105 from 0 (screen left)
        assert_eq!(snap(105, 400, 248, 192, &AREA, &[other]).0, 100);
    }

    #[test]
    fn offscreen_window_comes_back() {
        assert_eq!(
            keep_visible(3000, 200, 248, 192, &[AREA]),
            (1920 - 248, 200)
        );
        assert_eq!(keep_visible(-500, -500, 248, 192, &[AREA]), (0, 0));
        assert_eq!(keep_visible(100, 100, 248, 192, &[AREA]), (100, 100));
        // half visible at the bottom edge stays put
        assert_eq!(
            keep_visible(100, 1040 - 96, 248, 192, &[AREA]),
            (100, 1040 - 96)
        );
    }

    #[test]
    fn picks_the_closest_monitor() {
        let second = Rect {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        assert_eq!(
            keep_visible(4000, 100, 248, 192, &[AREA, second]),
            (3840 - 248, 100)
        );
    }
}
