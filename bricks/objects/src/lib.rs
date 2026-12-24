//! Finds people, animals and things in a photo, with their outlines, and
//! makes the mask to take one out or to cut one from its background.
//!
//! This is only the thinking around two networks. Whoever uses it runs them:
//! RF-DETR Seg gets [`numbers`] and its answer goes to [`objects`]; MI-GAN
//! gets a [`Hole`] and fills it.

/// The width and height of what the network sees.
pub const SEES: usize = 312;
/// How sure it has to be.
const SURE: f32 = 0.45;
/// It knows this many kinds, some of them without a name.
const KINDS: usize = 91;
/// Its numbers for the kinds go from 1 to 90, with gaps.
const NAMES: [(usize, &str); 80] = [
    (1, "Person"), (2, "Bicycle"), (3, "Car"), (4, "Motorcycle"), (5, "Aeroplane"), (6, "Bus"), (7, "Train"), (8, "Lorry"),
    (9, "Boat"), (10, "Traffic light"), (11, "Hydrant"), (13, "Sign"), (14, "Parking meter"), (15, "Bench"), (16, "Bird"),
    (17, "Cat"), (18, "Dog"), (19, "Horse"), (20, "Sheep"), (21, "Cow"), (22, "Elephant"), (23, "Bear"), (24, "Zebra"),
    (25, "Giraffe"), (27, "Backpack"), (28, "Umbrella"), (31, "Bag"), (32, "Tie"), (33, "Suitcase"), (34, "Frisbee"),
    (35, "Skis"), (36, "Snowboard"), (37, "Ball"), (38, "Kite"), (39, "Bat"), (40, "Glove"), (41, "Skateboard"),
    (42, "Surfboard"), (43, "Racket"), (44, "Bottle"), (46, "Glass"), (47, "Cup"), (48, "Fork"), (49, "Knife"), (50, "Spoon"),
    (51, "Bowl"), (52, "Banana"), (53, "Apple"), (54, "Sandwich"), (55, "Orange"), (56, "Broccoli"), (57, "Carrot"),
    (58, "Hot dog"), (59, "Pizza"), (60, "Doughnut"), (61, "Cake"), (62, "Chair"), (63, "Sofa"), (64, "Plant"), (65, "Bed"),
    (67, "Table"), (70, "Toilet"), (72, "Screen"), (73, "Laptop"), (74, "Mouse"), (75, "Remote"), (76, "Keyboard"),
    (77, "Phone"), (78, "Microwave"), (79, "Oven"), (80, "Toaster"), (81, "Sink"), (82, "Fridge"), (84, "Book"), (85, "Clock"),
    (86, "Vase"), (87, "Scissors"), (88, "Teddy bear"), (89, "Hair dryer"), (90, "Toothbrush"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub name: &'static str,
    /// 0 to 1.
    pub sure: f32,
    /// x, y, width and height, as parts of the photo.
    pub place: [f64; 4],
    /// How likely each part of the photo belongs to it: above 0 it does.
    likely: Vec<f32>,
    side: usize,
}

/// The network's input, `[1, 3, SEES, SEES]`, from a picture of that size: the
/// photo is squeezed into it.
pub fn numbers(rgb: &[u8]) -> Vec<f32> {
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];
    (0..3).flat_map(|c| rgb.iter().skip(c).step_by(3).map(move |v| (f32::from(*v) / 255.0 - MEAN[c]) / SPREAD[c])).collect()
}

/// What it saw, the surest first: from its outputs `logits`, `pred_boxes` and
/// `pred_masks`.
pub fn objects(kinds: &[f32], boxes: &[f32], masks: &[f32]) -> Vec<Object> {
    let count = kinds.len() / KINDS;
    if count == 0 || boxes.len() != count * 4 || !masks.len().is_multiple_of(count) {
        return Vec::new();
    }
    let side = (masks.len() / count).isqrt();
    let mut out: Vec<Object> = Vec::new();
    for n in 0..count {
        let row = &kinds[n * KINDS..][..KINDS];
        let Some((kind, most)) = row.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)) else { continue };
        let sure = 1.0 / (1.0 + (-most).exp());
        let Some((_, name)) = NAMES.iter().find(|k| k.0 == kind).filter(|_| sure >= SURE) else { continue };
        let b: [f64; 4] = std::array::from_fn(|i| f64::from(boxes[n * 4 + i]));
        let (x, y) = ((b[0] - b[2] / 2.0).clamp(0.0, 1.0), (b[1] - b[3] / 2.0).clamp(0.0, 1.0));
        let place = [x, y, b[2].min(1.0 - x), b[3].min(1.0 - y)];
        out.push(Object { name, sure, place, likely: masks[n * side * side..][..side * side].to_vec(), side });
    }
    out.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    // One thing seen as two kinds is one.
    let mut kept: Vec<Object> = Vec::new();
    for o in out {
        if kept.iter().all(|k| k.shared(&o) < 0.7) {
            kept.push(o);
        }
    }
    kept
}

impl Object {
    fn shared(&self, b: &Object) -> f32 {
        let both = self.likely.iter().zip(&b.likely).filter(|(a, b)| **a > 0.0 && **b > 0.0).count();
        let any = self.likely.iter().zip(&b.likely).filter(|(a, b)| **a > 0.0 || **b > 0.0).count();
        both as f32 / any.max(1) as f32
    }

    /// The part of the photo that it covers.
    pub fn share(&self) -> f64 {
        self.likely.iter().filter(|l| **l > 0.0).count() as f64 / self.likely.len().max(1) as f64
    }

    /// Is this point of the photo on it?
    pub fn is_at(&self, x: f64, y: f64) -> bool {
        (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y) && self.at(x, y) > 0.0
    }

    fn at(&self, x: f64, y: f64) -> f32 {
        let s = self.side;
        let (x, y) = ((x * s as f64 - 0.5).clamp(0.0, s as f64 - 1.0), (y * s as f64 - 0.5).clamp(0.0, s as f64 - 1.0));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(s - 1), (y0 + 1).min(s - 1));
        let (dx, dy) = ((x - x0 as f64) as f32, (y - y0 as f64) as f32);
        let line = |y: usize| self.likely[y * s + x0] * (1.0 - dx) + self.likely[y * s + x1] * dx;
        line(y0) * (1.0 - dy) + line(y1) * dy
    }

    /// How much of each pixel of a `width` × `height` photo belongs to it: 255
    /// is all. The network sees only rough outlines; the photo has fine ones.
    pub fn cut(&self, rgb: &[u8], width: usize, height: usize) -> Vec<u8> {
        let mut rough = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let l = self.at((x as f64 + 0.5) / width as f64, (y as f64 + 0.5) / height as f64);
                rough.push(1.0 / (1.0 + (-2.5 * l).exp()));
            }
        }
        let grey: Vec<f32> = rgb.as_chunks::<3>().0.iter().map(|p| (0.3 * f32::from(p[0]) + 0.59 * f32::from(p[1]) + 0.11 * f32::from(p[2])) / 255.0).collect();
        if grey.len() != rough.len() {
            return rough.iter().map(|v| (v * 255.0) as u8).collect();
        }
        // One step of the mask's own pixels to each side.
        let fine = follow(&grey, &rough, width, (width.max(height) / self.side).max(1));
        // Nearly all is all, and nearly nothing is nothing.
        let ends = |v: f32| ((v - 0.15) / 0.7).clamp(0.0, 1.0);
        // Where the network is sure, it's right: only the edge needs the photo.
        let sure = |v: f32| ((v - 0.9) / 0.09).clamp(0.0, 1.0);
        fine.iter().zip(&rough).map(|(f, r)| ((ends(*f) * (1.0 - sure(*r)) + sure(*r)) * 255.0).round() as u8).collect()
    }

    /// Where it stands in the photo, with some of what is around it.
    pub fn hole(&self, width: usize, height: usize) -> Option<Hole> {
        let (w, h) = (width as f64, height as f64);
        // The mask can go past the box, and says more than it.
        let s = self.side;
        let on = || self.likely.iter().enumerate().filter(|l| *l.1 > 0.0).map(|(i, _)| (i % s, i / s));
        let ends = |a: usize, b: usize, long: f64| (a as f64 / s as f64 * long, (b + 1) as f64 / s as f64 * long);
        let (l, r) = ends(on().map(|p| p.0).min()?, on().map(|p| p.0).max()?, w);
        let (t, b) = ends(on().map(|p| p.1).min()?, on().map(|p| p.1).max()?, h);
        // The soft edge and the shadow go with it.
        let grow = (w.max(h) * 0.006 + (r - l).max(b - t) * 0.02).max(2.0);
        let around = (r - l).max(b - t) * 0.6 + grow * 2.0 + 32.0;
        let (x, y) = ((l - around).max(0.0) as usize, (t - around).max(0.0) as usize);
        let (wide, tall) = (((r + around) as usize).min(width) - x, ((b + around) as usize).min(height) - y);
        let mut mask = vec![false; wide * tall];
        for (i, m) in mask.iter_mut().enumerate() {
            *m = self.at(((x + i % wide) as f64 + 0.5) / w, ((y + i / wide) as f64 + 0.5) / h) > -0.5;
        }
        let mask = wider(&wider(&mask, wide, grow as usize, true), wide, grow as usize, false);
        Some(Hole { x, y, width: wide, height: tall, mask })
    }
}

/// A part of a photo with something to fill in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    /// True where the photo gets new pixels.
    mask: Vec<bool>,
}

impl Hole {
    /// The picture and the mask that the network wants: all reds, all greens,
    /// all blues, and 0 for what it has to fill.
    pub fn numbers(&self, rgb: &[u8], width: usize) -> (Vec<u8>, Vec<u8>) {
        let picture = (0..3).flat_map(|c| (0..self.mask.len()).map(move |i| self.of(i, width) + c)).map(|i| rgb[i]).collect();
        (picture, self.mask.iter().map(|m| if *m { 0 } else { 255 }).collect())
    }

    /// Where pixel `i` of this part is in the bytes of the photo.
    fn of(&self, i: usize, width: usize) -> usize {
        ((self.y + i / self.width) * width + self.x + i % self.width) * 3
    }

    /// Put the network's answer into the photo. False when it's no answer to
    /// this.
    pub fn fill(&self, rgb: &mut [u8], width: usize, answer: &[u8]) -> bool {
        let all = self.mask.len();
        if answer.len() != all * 3 {
            return false;
        }
        for i in (0..all).filter(|i| self.mask[*i]) {
            let to = self.of(i, width);
            (0..3).for_each(|c| rgb[to + c] = answer[c * all + i]);
        }
        true
    }
}

/// Give `rough` the edges of the picture `grey`: a guided filter (He, Sun and
/// Tang, 2010).
fn follow(grey: &[f32], rough: &[f32], wide: usize, by: usize) -> Vec<f32> {
    let of = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).collect::<Vec<f32>>();
    let mean = |v: &[f32]| soft(v, wide, by);
    let (mg, mr) = (mean(grey), mean(rough));
    let (gg, gr) = (mean(&of(grey, grey)), mean(&of(grey, rough)));
    let a: Vec<f32> = (0..grey.len()).map(|i| (gr[i] - mg[i] * mr[i]) / (gg[i] - mg[i] * mg[i] + 1e-4)).collect();
    let b: Vec<f32> = (0..grey.len()).map(|i| mr[i] - a[i] * mg[i]).collect();
    let (a, b) = (mean(&a), mean(&b));
    (0..grey.len()).map(|i| a[i] * grey[i] + b[i]).collect()
}

/// The mean of the pixels up to `by` away.
fn soft(v: &[f32], wide: usize, by: usize) -> Vec<f32> {
    let line = |from: &dyn Fn(usize) -> f32, long: usize, to: &mut dyn FnMut(usize, f32)| {
        let mut sum: f64 = (0..by.min(long)).map(|i| f64::from(from(i))).sum();
        for i in 0..long {
            if i + by < long {
                sum += f64::from(from(i + by));
            }
            if i > by {
                sum -= f64::from(from(i - by - 1));
            }
            let count = (i + by).min(long - 1) + 1 - i.saturating_sub(by);
            to(i, (sum / count as f64) as f32);
        }
    };
    let tall = v.len() / wide;
    let (mut across, mut out) = (vec![0.0; v.len()], vec![0.0; v.len()]);
    for y in 0..tall {
        line(&|i| v[y * wide + i], wide, &mut |i, n| across[y * wide + i] = n);
    }
    for x in 0..wide {
        line(&|i| across[i * wide + x], tall, &mut |i, n| out[i * wide + x] = n);
    }
    out
}

/// Every true one makes those beside it true, `by` to both sides.
fn wider(mask: &[bool], wide: usize, by: usize, across: bool) -> Vec<bool> {
    let tall = mask.len() / wide;
    let (lines, long) = if across { (tall, wide) } else { (wide, tall) };
    let at = |line: usize, i: usize| if across { line * wide + i } else { i * wide + line };
    let mut out = vec![false; mask.len()];
    for line in 0..lines {
        let mut last: Option<usize> = None;
        for i in 0..long + by {
            if i < long && mask[at(line, i)] {
                last = Some(i);
            }
            // The newest true one before `i` reaches `i - by`, if it's near.
            if i >= by && last.is_some_and(|l| l + 2 * by >= i) {
                out[at(line, i - by)] = true;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dog in the middle of the right half, on a 10 × 10 mask.
    fn seen() -> Vec<Object> {
        let mut kinds = vec![-9.0; 3 * KINDS];
        kinds[18] = 3.0;
        kinds[KINDS + 17] = 1.0;
        kinds[2 * KINDS + 12] = 5.0;
        let boxes = [0.75, 0.5, 0.2, 0.2, 0.75, 0.5, 0.2, 0.2, 0.5, 0.5, 1.0, 1.0];
        let one: Vec<f32> = (0..100).map(|i| if (7..9).contains(&(i % 10)) && (4..6).contains(&(i / 10)) { 4.0 } else { -4.0 }).collect();
        objects(&kinds, &boxes, &[one.clone(), one.clone(), one].concat())
    }

    #[test]
    fn says_what_it_is_once() {
        let o = seen();
        assert_eq!(o.iter().map(|o| o.name).collect::<Vec<_>>(), ["Dog"], "not a cat, too, and nothing without a name");
        assert!(o[0].is_at(0.8, 0.5) && !o[0].is_at(0.2, 0.5));
        assert!((o[0].share() - 0.04).abs() < 1e-9);
        assert!(objects(&[1.0], &[], &[]).is_empty());
    }

    #[test]
    fn fills_only_the_hole() {
        let (w, h) = (400, 300);
        let mut rgb = vec![7u8; w * h * 3];
        let hole = seen()[0].hole(w, h).unwrap();
        assert!(hole.x > 100 && hole.x + hole.width <= w);
        let (picture, mask) = hole.numbers(&rgb, w);
        assert_eq!((picture.len(), mask.len()), (hole.width * hole.height * 3, hole.width * hole.height));
        assert!(mask.contains(&0) && mask[0] == 255);
        assert!(hole.fill(&mut rgb, w, &vec![200; picture.len()]));
        let at = |x: usize, y: usize| rgb[(y * w + x) * 3];
        assert_eq!((at(320, 150), at(278, 150), at(200, 150), at(320, 60)), (200, 200, 7, 7));
        assert!(!hole.fill(&mut rgb, w, &[1, 2, 3]));
    }

    #[test]
    fn grows_to_both_sides() {
        let mut m = vec![false; 21];
        m[10] = true;
        let w = wider(&m, 7, 2, true);
        assert_eq!(w.iter().enumerate().filter(|x| *x.1).map(|x| x.0).collect::<Vec<_>>(), [8, 9, 10, 11, 12].map(|i: usize| i));
        let w = wider(&m, 7, 1, false);
        assert_eq!(w.iter().filter(|x| **x).count(), 3);
    }

    #[test]
    fn cuts_with_soft_edges() {
        let cut = seen()[0].cut(&[90; 30_000], 100, 100);
        assert!(cut[50 * 100 + 80] > 250 && cut[50 * 100 + 20] < 5, "{}", cut[50 * 100 + 80]);
        assert!(cut.iter().any(|v| (40..215).contains(v)));
        // The dog is dark, and a little wider than the network says.
        let photo: Vec<u8> = (0..10_000).flat_map(|i| [if (66..94).contains(&(i % 100)) && (36..64).contains(&(i / 100)) { 20 } else { 230 }; 3]).collect();
        let cut = seen()[0].cut(&photo, 100, 100);
        assert!(cut[50 * 100 + 67] > cut[50 * 100 + 64] + 60, "{} {}", cut[50 * 100 + 67], cut[50 * 100 + 64]);
        assert_eq!(soft(&[0.0, 3.0, 0.0, 0.0], 4, 1), [1.5, 1.0, 1.0, 0.0]);
    }
}
