//! Where a festival's motifs go around the main window: fixed, so every start looks the same.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn right(self) -> f64 {
        self.x + self.w
    }

    fn bottom(self) -> f64 {
        self.y + self.h
    }
}

/// The main window's parts in logical pixels, from its top left corner.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Layout {
    pub width: f64,
    pub height: f64,
    pub title_height: f64,
    /// What the title and buttons take up, as left and right ends in any order.
    pub title_taken: Vec<(f64, f64)>,
    pub banner: Rect,
    pub news: Rect,
    pub login: Rect,
}

/// One motif to stroke, turned around its centre.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
    pub size: f64,
    /// Degrees, clockwise.
    pub turn: f64,
    /// Stroke width in logical pixels, whatever the size.
    pub line: f64,
    pub opacity: f64,
    /// For the part of it over a card.
    pub card_opacity: f64,
}

/// Less title bar than this for each motif looks crowded.
const TITLE_STEP: f64 = 75.0;
/// Kept clear beside a title or button, and at the window's edge.
const TITLE_SPACE: f64 = 16.0;
/// A margin narrower than this shows too little of a motif.
const MIN_MARGIN: f64 = 12.0;

/// Place within its share of the title bar, share of its height, size, turn.
const TITLE: [(f64, f64, f64, f64); 8] = [
    (0.36, 0.90, 34.0, -14.0),
    (0.50, 0.31, 20.0, 22.0),
    (0.40, 0.62, 30.0, -8.0),
    (0.56, 0.27, 16.0, 30.0),
    (0.72, 0.52, 38.0, 12.0),
    (0.76, 0.29, 18.0, -26.0),
    (0.56, 0.69, 26.0, 16.0),
    (0.36, 0.35, 22.0, -10.0),
];
/// Distance in from the window's edge, share of the banner's height, size, turn.
const BANNER_LEFT: [(f64, f64, f64, f64); 2] = [(4.0, 0.27, 26.0, 20.0), (8.0, 0.75, 46.0, -16.0)];
const BANNER_RIGHT: [(f64, f64, f64, f64); 3] = [
    (10.0, 0.18, 24.0, -20.0),
    (11.0, 0.65, 42.0, 14.0),
    (16.0, 0.93, 18.0, -30.0),
];
/// Share of the news list's width, distance from the middle of the gap, size, turn.
const UNDER_BANNER: [(f64, f64, f64, f64); 4] = [
    (0.054, 1.0, 36.0, -12.0),
    (0.264, 0.0, 18.0, 24.0),
    (0.607, -1.0, 34.0, 18.0),
    (0.875, 1.0, 20.0, -18.0),
];
/// Distance from the line, share of the login card's height, size, turn.
const LEFT_OF_NEWS: [(f64, f64, f64, f64); 2] =
    [(10.0, 0.18, 18.0, 12.0), (7.0, 0.52, 32.0, -22.0)];
const BETWEEN_CARDS: [(f64, f64, f64, f64); 2] =
    [(0.0, 0.24, 30.0, 10.0), (-1.0, 0.69, 20.0, -24.0)];
const RIGHT_OF_LOGIN: (f64, f64, f64, f64) = (2.0, 0.56, 44.0, -12.0);
/// Share of the window's width, distance below the cards, size, turn.
const BOTTOM: [(f64, f64, f64, f64); 6] = [
    (0.077, 0.0, 46.0, 16.0),
    (0.265, 12.0, 20.0, -20.0),
    (0.467, 5.0, 32.0, 8.0),
    (0.698, 12.0, 46.0, -14.0),
    (0.842, 11.0, 22.0, 20.0),
    (0.935, 6.0, 28.0, -8.0),
];

/// The large motif on the login card's corner first, then the small ones around the window.
pub fn spots(layout: &Layout) -> Vec<Spot> {
    let Layout {
        width,
        banner,
        news,
        login,
        ..
    } = *layout;
    // With a full title bar and both banner margins, all 29 motifs fit.
    let mut spots = Vec::with_capacity(29);
    spots.push(Spot {
        x: login.right() - 44.0,
        y: login.y + 44.0,
        size: 156.0,
        turn: 14.0,
        line: 2.6,
        opacity: 0.4,
        card_opacity: 0.4,
    });
    let mut add = |x, y, size, turn| {
        spots.push(Spot {
            x,
            y,
            size,
            turn,
            line: 1.5,
            opacity: 0.5,
            card_opacity: 0.2,
        })
    };

    let stretches = free_stretches(width, &layout.title_taken);
    let free: f64 = stretches.iter().map(|(start, end)| end - start).sum();
    let count = ((free / TITLE_STEP) as usize).min(TITLE.len());
    for (index, (within, down, size, turn)) in TITLE.into_iter().take(count).enumerate() {
        let along = (index as f64 + within) / count as f64 * free;
        add(
            at(&stretches, along),
            layout.title_height * down,
            size,
            turn,
        );
    }
    if banner.x >= MIN_MARGIN {
        for (inset, down, size, turn) in BANNER_LEFT {
            add(inset, banner.y + banner.h * down, size, turn);
        }
        for (inset, down, size, turn) in BANNER_RIGHT {
            add(width - inset, banner.y + banner.h * down, size, turn);
        }
    }
    let gap = (banner.bottom() + news.y) / 2.0;
    for (across, down, size, turn) in UNDER_BANNER {
        add(news.x + news.w * across, gap + down, size, turn);
    }
    for (inset, down, size, turn) in LEFT_OF_NEWS {
        add(inset, login.y + login.h * down, size, turn);
    }
    let middle = (news.right() + login.x) / 2.0;
    for (aside, down, size, turn) in BETWEEN_CARDS {
        add(middle + aside, login.y + login.h * down, size, turn);
    }
    let (aside, down, size, turn) = RIGHT_OF_LOGIN;
    add(login.right() + aside, login.y + login.h * down, size, turn);
    for (across, down, size, turn) in BOTTOM {
        add(width * across, login.bottom() + down, size, turn);
    }
    spots
}

/// The parts of the title bar wide enough for a motif, from left to right.
fn free_stretches(width: f64, taken: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut stretches = Vec::with_capacity(taken.len() + 1);
    stretches.extend_from_slice(taken);
    stretches.push((width, width));
    stretches.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut from = 0.0_f64;
    // Each occupied interval can leave at most one gap before it.
    stretches.retain_mut(|interval| {
        let (start, end) = *interval;
        *interval = (from + TITLE_SPACE, start - TITLE_SPACE);
        from = from.max(end);
        interval.1 - interval.0 >= 40.0
    });
    stretches
}

/// The place `along` the free stretches, taken end to end.
fn at(stretches: &[(f64, f64)], mut along: f64) -> f64 {
    for (start, end) in stretches {
        if along <= end - start {
            return start + along;
        }
        along -= end - start;
    }
    stretches.last().map_or(0.0, |(_, end)| *end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(width: f64, height: f64) -> Layout {
        let banner = Rect {
            x: 24.0,
            y: 48.0,
            w: width - 48.0,
            h: (width - 48.0) / 3.0,
        };
        let (top, bottom) = (banner.bottom() + 16.0, height - 24.0);
        Layout {
            width,
            height,
            title_height: 48.0,
            title_taken: vec![(width - 280.0, width), (0.0, 90.0)],
            banner,
            news: Rect {
                x: 24.0,
                y: top,
                w: width - 424.0,
                h: bottom - top,
            },
            login: Rect {
                x: width - 384.0,
                y: top,
                w: 360.0,
                h: bottom - top,
            },
        }
    }

    #[test]
    fn free_stretches_match_unoccupied_pixels() {
        // Each clear 72-pixel cell fits exactly one minimum stretch after padding.
        for mask in 0..256 {
            let mut taken = Vec::new();
            let mut clear = [true; 576];
            for cell in 0..8 {
                if mask & (1 << cell) != 0 {
                    let x = cell * 72;
                    clear[x..x + 72].fill(false);
                    taken.push((x as f64, (x + 48) as f64));
                    taken.push(((x + 24) as f64, (x + 72) as f64));
                }
            }
            taken.reverse();
            let mut expected = Vec::new();
            for (x, &free) in clear.iter().enumerate() {
                if free && (x == 0 || !clear[x - 1]) {
                    let len = clear[x..].iter().take_while(|&&pixel| pixel).count();
                    expected.push(((x + 16) as f64, (x + len - 16) as f64));
                }
            }
            assert_eq!(free_stretches(576.0, &taken), expected, "mask {mask}");
        }
        assert!(free_stretches(71.99, &[]).is_empty());
    }

    #[test]
    fn the_large_motif_leaves_the_login_card_on_two_sides() {
        let layout = layout(1200.0, 860.0);
        let large = spots(&layout)[0];
        let half = large.size / 2.0;
        assert!(large.x < layout.login.right() && large.x + half > layout.login.right());
        assert!(large.y > layout.login.y && large.y - half < layout.login.y);
    }

    #[test]
    fn motifs_stay_partly_visible_in_every_window_size() {
        for (width, height) in [(1200.0, 860.0), (960.0, 720.0), (2560.0, 1400.0)] {
            let layout = layout(width, height);
            for spot in spots(&layout) {
                assert!((0.0..=width).contains(&spot.x), "{spot:?} at {width}");
                assert!((0.0..=height).contains(&spot.y), "{spot:?} at {height}");
                // The banner is opaque, so none may lie wholly behind it.
                let (b, half) = (layout.banner, spot.size / 2.0);
                let hidden = spot.x - half >= b.x
                    && spot.x + half <= b.right()
                    && spot.y - half >= b.y
                    && spot.y + half <= b.bottom();
                assert!(!hidden, "{spot:?}");
            }
        }
    }

    #[test]
    fn title_motifs_keep_to_the_free_stretches() {
        let mut layout = layout(1200.0, 860.0);
        layout.title_taken = vec![(1016.0, 1200.0), (416.0, 784.0), (500.0, 600.0)];
        let title = |layout: &Layout| -> Vec<f64> {
            let title = spots(layout).into_iter().skip(1);
            title
                .take_while(|spot| spot.y < 48.0)
                .map(|spot| spot.x)
                .collect()
        };
        let xs = title(&layout);
        assert_eq!(xs.len(), 7);
        assert!(
            xs.iter()
                .all(|x| (16.0..=400.0).contains(x) || (800.0..=1000.0).contains(x))
        );
        assert!(xs.iter().any(|x| *x < 400.0) && xs.iter().any(|x| *x > 800.0));

        layout.title_taken = vec![(0.0, 1200.0)];
        assert_eq!(title(&layout), Vec::<f64>::new());
    }

    #[test]
    fn a_banner_without_margins_has_no_motifs_beside_it() {
        let mut layout = layout(1200.0, 860.0);
        let count = spots(&layout).len();
        assert_eq!(count, 29);
        layout.banner = Rect {
            x: 0.0,
            y: 0.0,
            w: 1200.0,
            h: 400.0,
        };
        assert_eq!(
            spots(&layout).len(),
            count - BANNER_LEFT.len() - BANNER_RIGHT.len()
        );
    }
}
