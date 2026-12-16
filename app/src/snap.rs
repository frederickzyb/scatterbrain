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

/// Cards that list more than three steps are taller than their slot. Given
/// the slots and the real heights, return where each card's top goes so that
/// cards that did not overlap before still do not: the ones below move down,
/// and a column that would leave the screen moves up as far as it can.
pub fn make_room(slots: &[Rect], heights: &[i32], areas: &[Rect], gap: i32) -> Vec<i32> {
    let mut tops: Vec<i32> = slots.iter().map(|s| s.top).collect();
    let mut order: Vec<usize> = (0..slots.len()).collect();
    order.sort_by_key(|&i| slots[i].top);
    // the monitor a slot is mostly on
    let screen = |s: &Rect| {
        let shared = |a: &Rect| {
            let w = s.right.min(a.right) - s.left.max(a.left);
            let h = s.bottom.min(a.bottom) - s.top.max(a.top);
            w.max(0) * h.max(0)
        };
        (0..areas.len())
            .filter(|&n| shared(&areas[n]) > 0)
            .max_by_key(|&n| shared(&areas[n]))
    };
    // the space to keep between `a` and a card below it in the same column. A
    // short card fills only 168 of the 200 px of its slot, so slots may overlap
    // a little, and that stays as it is
    let between = |a: usize, b: usize| {
        let (a, b) = (&slots[a], &slots[b]);
        (a.left < b.right
            && b.left < a.right
            && a.top + a.height() * 168 / 200 <= b.top
            && screen(a) == screen(b))
            .then(|| gap.min(b.top - a.bottom))
    };
    for (n, &j) in order.iter().enumerate() {
        for &i in &order[..n] {
            if let Some(space) = between(i, j) {
                tops[j] = tops[j].max(tops[i] + heights[i] + space);
            }
        }
    }
    for (n, &i) in order.iter().enumerate().rev() {
        let area = screen(&slots[i]).map(|n| areas[n]);
        let mut limit = area
            .filter(|a| slots[i].bottom <= a.bottom)
            .map_or(i32::MAX, |a| a.bottom);
        for &j in &order[n + 1..] {
            if let Some(space) = between(i, j) {
                limit = limit.min(tops[j] - space);
            }
        }
        if tops[i] > limit - heights[i] {
            // never above the screen, then the cards overlap at the top instead
            let highest = area.map_or(i32::MIN, |a| a.top.min(slots[i].top));
            tops[i] = (limit - heights[i]).max(highest);
        }
    }
    tops
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(tops: &[i32]) -> Vec<Rect> {
        let slot = |&top: &i32| Rect {
            left: 100,
            top,
            right: 348,
            bottom: top + 200,
        };
        tops.iter().map(slot).collect()
    }

    #[test]
    fn cards_keep_their_slots_until_one_grows() {
        let c = column(&[8, 216, 424]);
        assert_eq!(make_room(&c, &[200; 3], &[AREA], 8), [8, 216, 424]);
        assert_eq!(
            make_room(&c, &[240, 200, 200], &[AREA], 8),
            [8, 256, 464],
            "the cards below move down"
        );
        // a card in another column and one placed on top of the grown one stay
        let mut c = column(&[8, 216, 100]);
        c[1].left = 600;
        c[1].right = 848;
        assert_eq!(make_room(&c, &[240, 200, 200], &[AREA], 8), [8, 216, 100]);
    }

    #[test]
    fn closely_placed_cards_make_room_too() {
        let c = column(&[8, 188]);
        assert_eq!(make_room(&c, &[200, 200], &[AREA], 8), [8, 188]);
        assert_eq!(make_room(&c, &[260, 200], &[AREA], 8), [8, 248]);
    }

    #[test]
    fn a_card_hanging_over_to_the_next_monitor_still_counts() {
        let left = Rect {
            left: -1920,
            right: 0,
            ..AREA
        };
        let mut c = column(&[100, 308]);
        c[0].left = -5;
        c[0].right = 243;
        assert_eq!(make_room(&c, &[261, 200], &[left, AREA], 8), [100, 369]);
    }

    #[test]
    fn a_grown_card_leaves_the_monitor_below_alone() {
        let below = Rect {
            top: 1040,
            bottom: 2080,
            ..AREA
        };
        let c = column(&[832, 1048]);
        assert_eq!(make_room(&c, &[248, 200], &[AREA, below], 8), [792, 1048]);
    }

    #[test]
    fn a_full_column_moves_up() {
        let c = column(&[40, 416, 624, 832]);
        // the last card would end at 1080, 40 below the work area
        assert_eq!(
            make_room(&c, &[200, 200, 200, 248], &[AREA], 8),
            [40, 376, 584, 792]
        );
    }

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
