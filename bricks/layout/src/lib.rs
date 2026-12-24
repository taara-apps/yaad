//! Lays photos out to fill the width, each in its own shape and in order.
//! Only arithmetic.
//!
//! A wall is made of bands. In a band the photos stand side by side, or one of
//! them stands tall with two short rows beside it. Which band comes where
//! follows from the photos: a tall one gets height, a favourite gets room, and
//! no gap is left at the end of a row.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy, Debug)]
pub struct Photo {
    /// Width / height.
    pub shape: f64,
    /// Worth more room than the others.
    pub large: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub item: usize,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub places: Vec<Place>,
    pub height: i32,
}

/// Something in a band, whose width follows from the height of the band:
/// `width = grow * height + add`.
struct Column {
    above: Range<usize>,
    /// Empty when there is one row.
    below: Range<usize>,
    grow: f64,
    add: f64,
}

/// How a band is put together.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Row,
    /// The place of the tall photo.
    Tall(usize),
    /// The last photos, when there are too few to fill the width.
    Short,
}

/// How high a band may be, in times the height to aim for.
const ROW: Range<f64> = 0.55..2.1;
const TALL: Range<f64> = 1.3..2.6;

struct Wall<'a> {
    photos: &'a [Photo],
    width: f64,
    tall: f64,
    gap: f64,
    /// The shapes of all photos before each one, added up.
    sums: Vec<f64>,
    /// How far each photo would be from its best size in a row one point high:
    /// logarithms, so that twice as much counts like half as much.
    wants: Vec<f64>,
}

/// `tall` is the height to aim for in a row.
pub fn wall(photos: &[Photo], width: i32, tall: f64, gap: i32) -> Vec<Band> {
    let mut w =
        Wall { photos, width: f64::from(width.max(1)), tall: tall.max(1.0), gap: f64::from(gap), sums: vec![0.0], wants: vec![] };
    let usual = 1.4 * w.tall * w.tall;
    for (i, p) in photos.iter().enumerate() {
        let shape = w.shape(i);
        w.sums.push(w.sums[i] + shape);
        let want = if p.large || shape > 2.4 { 2.2 } else { 1.0 };
        w.wants.push((shape / (usual * want)).ln());
    }
    // More than fit in two rows, or in one, needn't be tried.
    let across = ((w.width / w.tall / 0.6).ceil() as usize).clamp(3, 14);
    // The cheapest way to place the first `n` photos.
    let mut best: Vec<(f64, usize, Kind)> = vec![(f64::INFINITY, 0, Kind::Row); photos.len() + 1];
    best[0].0 = 0.0;
    for start in 0..photos.len() {
        let (so_far, _, before) = best[start];
        for n in 1..=(across * 2).min(photos.len() - start) {
            let mut offer = |kind: Kind, cost: f64| {
                let same = match (before, kind) {
                    // Not the same picture twice in a row.
                    (Kind::Tall(a), Kind::Tall(b)) => if (a == 0) == (b == 0) { 0.9 } else { 0.3 },
                    (Kind::Row, Kind::Tall(_)) => -0.4,
                    _ => 0.0,
                };
                let cost = so_far + cost + same;
                if cost < best[start + n].0 {
                    best[start + n] = (cost, start, kind);
                }
            };
            let items = start..start + n;
            if n <= across {
                if ROW.contains(&(w.width / w.sum(&items) / w.tall)) {
                    offer(Kind::Row, w.cost(&items, Kind::Row));
                }
                if items.end == photos.len() {
                    offer(Kind::Short, 4.0);
                }
            }
            // At a side, or about in the middle.
            for at in (0..n).filter(|at| *at == 0 || at + 1 == n || (n / 3..=n * 2 / 3).contains(at)) {
                // Beside it there are at least two photos: one above, one below.
                let fits = n >= 3 && at != 1 && at + 2 != n && TALL.contains(&(w.about(&items, start + at) / w.tall));
                if fits && w.may_be_tall(start + at, at == 0 || at + 1 == n) {
                    offer(Kind::Tall(at), w.cost(&items, Kind::Tall(at)));
                }
            }
        }
    }
    let mut cuts = Vec::new();
    let mut end = photos.len();
    while end > 0 {
        let (_, start, kind) = best[end];
        cuts.push((start..end, kind));
        end = start;
    }
    cuts.into_iter().rev().map(|(items, kind)| w.band(items, kind)).collect()
}

/// Several walls, for months or days that don't touch each other. A long list
/// is shared by up to `hands` threads, so that nobody waits for it.
pub fn walls(lists: &[Vec<Photo>], width: i32, tall: f64, gap: i32, hands: usize) -> Vec<Vec<Band>> {
    let photos: usize = lists.iter().map(Vec::len).sum();
    // Starting a thread takes as long as placing some hundred photos.
    let hands = hands.clamp(1, 8).min(photos / 1000 + 1).min(lists.len());
    if hands < 2 {
        return lists.iter().map(|l| wall(l, width, tall, gap)).collect();
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some((i, l)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, lists.get(i)?))) {
            done.push((i, wall(l, width, tall, gap)));
        }
        done
    };
    let mut all = vec![Vec::new(); lists.len()];
    std::thread::scope(|s| {
        let others: Vec<_> = (1..hands).map(|_| s.spawn(work)).collect();
        let mine = work();
        let others = others.into_iter().flat_map(|t| t.join().expect("only arithmetic"));
        for (i, bands) in mine.into_iter().chain(others) {
            all[i] = bands;
        }
    });
    all
}

impl Wall<'_> {
    fn shape(&self, i: usize) -> f64 {
        self.photos[i].shape.clamp(0.4, 4.0)
    }

    fn may_be_tall(&self, i: usize, at_side: bool) -> bool {
        let s = self.shape(i);
        s < 1.0 || self.photos[i].large || (at_side && s < 1.9)
    }

    fn sum(&self, items: &Range<usize>) -> f64 {
        self.sums[items.end] - self.sums[items.start]
    }

    /// Roughly the height of a band, as if the rows beside the tall photo
    /// were perfectly even. Quick, to skip what can't fit.
    fn about(&self, items: &Range<usize>, tall: usize) -> f64 {
        self.width / (self.shape(tall) + (self.sum(items) - self.shape(tall)) / 4.0)
    }

    /// One row.
    fn row(&self, items: Range<usize>) -> Column {
        let add = self.gap * (items.len() - 1) as f64;
        Column { grow: self.sum(&items), add, below: items.end..items.end, above: items }
    }

    /// Two rows on top of each other, as even as they can be.
    fn two(&self, items: Range<usize>) -> Column {
        let all = self.sum(&items);
        let (mut cut, mut above) = (items.start + 1, self.shape(items.start));
        while cut + 1 < items.end && (above + self.shape(cut) - all / 2.0).abs() < (above - all / 2.0).abs() {
            above += self.shape(cut);
            cut += 1;
        }
        let below = all - above;
        let gaps = |r: &Range<usize>| self.gap * (r.len() - 1) as f64;
        let rows = [items.start..cut, cut..items.end];
        let grow = 1.0 / (1.0 / above + 1.0 / below);
        let add = grow * (gaps(&rows[0]) / above + gaps(&rows[1]) / below - self.gap);
        let [above, below] = rows;
        Column { above, below, grow, add }
    }

    /// What stands beside each other: one row, or the tall photo with two rows
    /// before it, after it, or both.
    fn columns(&self, items: &Range<usize>, kind: Kind) -> [Option<Column>; 3] {
        let Kind::Tall(at) = kind else { return [Some(self.row(items.clone())), None, None] };
        let at = items.start + at;
        let two = |r: Range<usize>| (!r.is_empty()).then(|| self.two(r));
        [two(items.start..at), Some(self.row(at..at + 1)), two(at + 1..items.end)]
    }

    /// The height at which the band is as wide as the wall.
    fn height(&self, columns: &[Option<Column>; 3]) -> f64 {
        let c = columns.iter().flatten();
        let (grow, add) = c.fold((0.0, -self.gap), |(g, a), c| (g + c.grow, a + c.add + self.gap));
        (self.width - add) / grow
    }

    /// How far the photos are from the room they should get.
    fn cost(&self, items: &Range<usize>, kind: Kind) -> f64 {
        let columns = self.columns(items, kind);
        let height = self.height(&columns);
        let good = if kind == Kind::Row { ROW } else { TALL };
        if !good.contains(&(height / self.tall)) {
            return f64::INFINITY;
        }
        // Slightly small is worse than slightly large.
        let far = |off: f64| off * off * if off < 0.0 { 1.4 } else { 1.0 };
        let mut cost = 0.0;
        for c in columns.iter().flatten() {
            if matches!(kind, Kind::Tall(at) if c.above.start == items.start + at) {
                let i = c.above.start;
                cost += far((self.shape(i) * height * height / (1.4 * 3.6 * self.tall * self.tall)).ln());
                continue;
            }
            let wide = c.grow * height + c.add;
            for row in [&c.above, &c.below] {
                if !row.is_empty() {
                    let high = self.high(row, wide).max(1.0).ln() * 2.0;
                    cost += self.wants[row.clone()].iter().map(|w| far(high + w)).sum::<f64>();
                }
            }
        }
        cost
    }

    /// The height of a row that is this wide.
    fn high(&self, row: &Range<usize>, wide: f64) -> f64 {
        (wide - self.gap * (row.len() - 1) as f64) / self.sum(row)
    }

    /// Item, left, top, width and height of every photo in the band.
    fn each(&self, columns: &[Option<Column>; 3], height: f64, mut f: impl FnMut(usize, f64, f64, f64, f64)) {
        let mut left = 0.0;
        for c in columns.iter().flatten() {
            let wide = c.grow * height + c.add;
            let mut top = 0.0;
            for row in [&c.above, &c.below] {
                if row.is_empty() {
                    continue;
                }
                let high = self.high(row, wide);
                let mut x = left;
                for i in row.clone() {
                    let w = self.shape(i) * high;
                    f(i, x, top, w, high);
                    x += w + self.gap;
                }
                top += high + self.gap;
            }
            left += wide + self.gap;
        }
    }

    fn band(&self, items: Range<usize>, kind: Kind) -> Band {
        let columns = self.columns(&items, kind);
        let mut height = self.height(&columns);
        if kind == Kind::Short {
            height = height.min(self.tall * if items.len() == 1 { 1.6 } else { 1.3 });
        }
        let mut places = Vec::with_capacity(items.len());
        // Both edges are rounded, not the size, so that nothing drifts.
        let edge = |a: f64, size: f64| (a.round() as i32, ((a + size).round() - a.round()).max(1.0) as i32);
        self.each(&columns, height, |item, x, y, w, h| {
            let ((x, width), (y, height)) = (edge(x, w), edge(y, h));
            places.push(Place { item, x, y, width, height });
        });
        Band { places, height: height.round().max(1.0) as i32 }
    }
}

/// Same-size boxes in columns: which ones are in each row.
pub fn columns(count: usize, across: usize) -> Vec<Range<usize>> {
    (0..count).step_by(across.max(1)).map(|s| s..(s + across.max(1)).min(count)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photos(shapes: &[f64]) -> Vec<Photo> {
        shapes.iter().map(|&shape| Photo { shape, large: false }).collect()
    }

    fn mixed(n: usize) -> Vec<Photo> {
        (0..n)
            .map(|i| Photo { shape: [1.5, 0.667, 1.0, 1.778, 0.5, 9.0, 1.333][i * 5 % 7], large: i % 11 == 3 })
            .collect()
    }

    #[test]
    fn every_photo_is_there_once_and_none_overlap() {
        let all = mixed(200);
        for (width, tall, gap) in [(340, 125.0, 3), (801, 172.0, 4), (1003, 120.0, 4), (1920, 232.0, 4), (3400, 172.0, 4)] {
            let bands = wall(&all, width, tall, gap);
            let order: Vec<usize> = bands.iter().flat_map(|b| b.places.iter().map(|p| p.item)).collect();
            assert_eq!(order, (0..200).collect::<Vec<_>>());
            for (n, b) in bands.iter().enumerate() {
                let right = b.places.iter().map(|p| p.x + p.width).max().unwrap();
                assert!(right == width || (n + 1 == bands.len() && right < width), "{right} in {width}");
                for (i, a) in b.places.iter().enumerate() {
                    assert!(a.x >= 0 && a.y >= 0 && (a.y + a.height - b.height) < 2, "{a:?} in {}", b.height);
                    for c in &b.places[..i] {
                        let apart = a.x >= c.x + c.width + gap - 1
                            || c.x >= a.x + a.width + gap - 1
                            || a.y >= c.y + c.height + gap - 1
                            || c.y >= a.y + a.height + gap - 1;
                        assert!(apart, "{a:?} {c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn photos_keep_their_shape() {
        let all = mixed(90);
        for p in wall(&all, 1000, 172.0, 4).iter().flat_map(|b| &b.places) {
            let shape = all[p.item].shape.clamp(0.4, 4.0);
            let off = f64::from(p.width) / f64::from(p.height) / shape;
            assert!((0.96..1.04).contains(&off), "{p:?} {shape}");
        }
    }

    #[test]
    fn a_tall_photo_gets_height() {
        let b = wall(&photos(&[0.667, 1.5, 1.5, 1.5, 1.5]), 800, 172.0, 4);
        let first = b[0].places[0];
        assert!(first.height > 250, "{b:?}");
        assert!(b[0].places.iter().any(|p| p.y > 0), "{b:?}");
    }

    #[test]
    fn a_favourite_gets_room() {
        let mut all = photos(&[1.5; 12]);
        all[4].large = true;
        let size = |b: &[Band], i: usize| b.iter().flat_map(|b| &b.places).find(|p| p.item == i).unwrap().width;
        let b = wall(&all, 1000, 172.0, 4);
        assert!(size(&b, 4) > size(&b, 3), "{b:?}");
    }

    #[test]
    fn one_photo_does_not_fill_the_page() {
        let b = wall(&photos(&[1.5]), 1000, 172.0, 4);
        assert_eq!((b.len(), b[0].height), (1, 275));
        assert!(wall(&[], 1000, 172.0, 4).is_empty());
    }

    #[test]
    fn many_walls_are_the_same_as_one_by_one() {
        let lists: Vec<Vec<Photo>> = (0..200).map(|n| mixed(n % 37)).collect();
        let one: Vec<_> = lists.iter().map(|l| wall(l, 1200, 180.0, 4)).collect();
        assert_eq!(walls(&lists, 1200, 180.0, 4, 4), one);
        assert_eq!(walls(&[], 1200, 180.0, 4, 4), Vec::<Vec<Band>>::new());
    }

    #[test]
    fn columns_wrap() {
        assert_eq!(columns(7, 3), [0..3, 3..6, 6..7]);
    }
}
