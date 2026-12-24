//! Changes a copy of a photo: light and colours, a turn, a crop, and marks on
//! top. It gets pixels and gives new ones, and never sees a file. The same
//! [`Edit`] works on a small copy for the screen and on the photo itself.

use std::num::NonZeroU32;

use image::RgbImage;
use tiny_skia::{Color, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

/// What to change. The default changes nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edit {
    /// -50 to 50, like the next three.
    pub light: f64,
    pub contrast: f64,
    pub colour: f64,
    pub warmth: f64,
    /// Balance light and colour by what is in the photo.
    pub auto: bool,
    /// Turns to the right, each a quarter.
    pub quarters: u8,
    pub mirror: bool,
    pub flip: bool,
    /// Degrees to the right, -15 to 15.
    pub straighten: f64,
    /// Width by height of the result, or that of the photo.
    pub ratio: Option<f64>,
    /// 0 shows as much as fits, 1 is twice as close.
    pub closer: f64,
    /// How far the middle of the crop is from the middle of the photo, as
    /// parts of its width and height when it's turned.
    pub shift: (f64, f64),
    pub marks: Vec<Mark>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Arrow,
    Box,
    /// Nobody can see what is below it.
    Cover,
}

/// Drawn on the photo, in parts of its own width and height: it stays where it
/// is when the photo turns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub shape: Shape,
    pub from: (f64, f64),
    pub to: (f64, f64),
    pub colour: [u8; 3],
}

/// What [`Edit::auto`] does for one photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Balance {
    low: f64,
    high: f64,
    gamma: f64,
    /// For red, green and blue.
    gain: [f64; 3],
}

/// Changes nothing.
impl Default for Balance {
    fn default() -> Balance {
        Balance { low: 0.0, high: 1.0, gamma: 1.0, gain: [1.0; 3] }
    }
}

impl Balance {
    /// Look at a photo. A small copy is enough.
    pub fn of(img: &RgbImage) -> Balance {
        let mut count = [0u64; 256];
        let mut sums = [0.0; 3];
        let mut grey_ones = 0.0;
        for p in img.pixels() {
            count[luma(p.0.map(f64::from)).round().min(255.0) as usize] += 1;
            let (most, least) = (p.0.iter().max().unwrap_or(&0), p.0.iter().min().unwrap_or(&0));
            // Only what is nearly grey says which colour the light has.
            if *most > 40 && *most < 250 && most - least < most / 5 {
                p.0.iter().zip(&mut sums).for_each(|(v, s)| *s += f64::from(*v));
                grey_ones += 1.0;
            }
        }
        let all: u64 = count.iter().sum::<u64>().max(1);
        let at = |part: f64| {
            let mut n = 0;
            count.iter().position(|c| { n += c; n as f64 >= all as f64 * part }).unwrap_or(255) as f64 / 255.0
        };
        // Not further than this, or fog becomes noise.
        let (low, high) = (at(0.004).min(0.15), at(0.996).max(0.75));
        let middle = ((at(0.5) - low) / (high - low)).clamp(0.02, 0.98);
        let gamma = (0.46f64.ln() / middle.ln()).clamp(0.7, 1.15);
        let mut gain = [1.0; 3];
        if grey_ones > all as f64 * 0.05 {
            let mean = sums.iter().sum::<f64>() / 3.0;
            // Half of the way: a warm evening stays warm.
            gain = sums.map(|s| (1.0 + (mean / s - 1.0) * 0.5).clamp(0.93, 1.07));
        }
        Balance { low, high, gamma, gain }
    }
}

fn luma([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Where each pixel of the result comes from.
struct Frame {
    width: u32,
    height: u32,
    /// Half of the crop, in pixels of the photo.
    half: (f64, f64),
    middle: (f64, f64),
}

impl Edit {
    pub fn is_nothing(&self) -> bool {
        *self == Edit::default()
    }

    /// All but the marks, for another program to read.
    pub fn numbers(&self) -> String {
        let yes = |b: bool| f64::from(u8::from(b));
        let all = [
            self.light, self.contrast, self.colour, self.warmth, yes(self.auto), f64::from(self.quarters), yes(self.mirror), yes(self.flip),
            self.straighten, self.ratio.unwrap_or(0.0), self.closer, self.shift.0, self.shift.1,
        ];
        all.map(|n| n.to_string()).join(" ")
    }

    pub fn from_numbers(text: &str) -> Option<Edit> {
        let n: Vec<f64> = text.split(' ').map(|n| n.parse().ok().filter(|n: &f64| n.is_finite())).collect::<Option<_>>()?;
        let [light, contrast, colour, warmth, auto, quarters, mirror, flip, straighten, ratio, closer, x, y] = n[..] else { return None };
        Some(Edit {
            light, contrast, colour, warmth, auto: auto != 0.0, quarters: quarters as u8, mirror: mirror != 0.0, flip: flip != 0.0,
            straighten, ratio: (ratio > 0.0).then_some(ratio), closer, shift: (x, y), marks: Vec::new(),
        })
    }

    fn turned(&self, (w, h): (u32, u32)) -> (f64, f64) {
        let (w, h) = (f64::from(w), f64::from(h));
        if self.quarters % 2 == 1 { (h, w) } else { (w, h) }
    }

    /// How large the result is for a photo of this size.
    pub fn size(&self, photo: (u32, u32)) -> (u32, u32) {
        let f = self.frame(photo);
        (f.width, f.height)
    }

    /// The largest crop that has no empty corners.
    fn frame(&self, photo: (u32, u32)) -> Frame {
        let (w, h) = self.turned(photo);
        let ratio = self.ratio.unwrap_or(w / h).clamp(0.05, 20.0);
        let (sin, cos) = self.straighten.to_radians().sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        let tall = (w / 2.0 / (ratio * cos + sin)).min(h / 2.0 / (ratio * sin + cos)) / (1.0 + self.closer.max(0.0));
        // Whole pixels, so that a photo that isn't turned stays as sharp.
        let (width, height) = ((2.0 * tall * ratio).round().max(1.0), (2.0 * tall).round().max(1.0));
        let half = (width / 2.0, height / 2.0);
        let room = (w / 2.0 - half.0 * cos - half.1 * sin, h / 2.0 - half.0 * sin - half.1 * cos);
        let shift = |by: f64, all: f64, room: f64, half: f64| {
            let at = all / 2.0 + (by * all).clamp(-room.max(0.0), room.max(0.0));
            if sin == 0.0 { (at - half).round() + half } else { at }
        };
        let middle = (shift(self.shift.0, w, room.0, half.0), shift(self.shift.1, h, room.1, half.1));
        Frame { width: width as u32, height: height as u32, half, middle }
    }

    /// Keep the crop inside the photo, for one who drags it further.
    pub fn settle(&mut self, photo: (u32, u32)) {
        let (w, h) = self.turned(photo);
        let f = self.frame(photo);
        self.shift = (f.middle.0 / w - 0.5, f.middle.1 / h - 0.5);
    }

    /// Move the crop by a part of what is seen.
    pub fn drag(&mut self, by: (f64, f64), photo: (u32, u32)) {
        let (w, h) = self.turned(photo);
        let f = self.frame(photo);
        let (sin, cos) = self.straighten.to_radians().sin_cos();
        let x = by.0 * f.half.0 * 2.0 * if self.mirror { -1.0 } else { 1.0 };
        let y = by.1 * f.half.1 * 2.0 * if self.flip { -1.0 } else { 1.0 };
        self.shift.0 -= (x * cos + y * sin) / w;
        self.shift.1 -= (y * cos - x * sin) / h;
        self.settle(photo);
    }

    /// From a point of the result to one of the photo, both in parts of their
    /// width and height.
    pub fn back(&self, (x, y): (f64, f64), photo: (u32, u32)) -> (f64, f64) {
        let f = self.frame(photo);
        let (w, h) = self.turned(photo);
        let (sin, cos) = self.straighten.to_radians().sin_cos();
        let x = (x * 2.0 - 1.0) * f.half.0 * if self.mirror { -1.0 } else { 1.0 };
        let y = (y * 2.0 - 1.0) * f.half.1 * if self.flip { -1.0 } else { 1.0 };
        let (x, y) = ((x * cos + y * sin + f.middle.0) / w, (y * cos - x * sin + f.middle.1) / h);
        match self.quarters % 4 {
            0 => (x, y),
            1 => (y, 1.0 - x),
            2 => (1.0 - x, 1.0 - y),
            _ => (1.0 - y, x),
        }
    }

    /// From a point of the photo to one of the result.
    pub fn there(&self, at: (f64, f64), photo: (u32, u32)) -> (f64, f64) {
        let f = self.frame(photo);
        let (w, h) = self.turned(photo);
        let (x, y) = match self.quarters % 4 {
            0 => at,
            1 => (1.0 - at.1, at.0),
            2 => (1.0 - at.0, 1.0 - at.1),
            _ => (at.1, 1.0 - at.0),
        };
        let (sin, cos) = self.straighten.to_radians().sin_cos();
        let (x, y) = (x * w - f.middle.0, y * h - f.middle.1);
        let (x, y) = ((x * cos - y * sin) / f.half.0, (x * sin + y * cos) / f.half.1);
        ((x * if self.mirror { -1.0 } else { 1.0 } + 1.0) / 2.0, (y * if self.flip { -1.0 } else { 1.0 } + 1.0) / 2.0)
    }

    /// The new photo. `balance` is for [`Edit::auto`]: the same for the small
    /// copy and the large one.
    pub fn apply(&self, img: &RgbImage, balance: Balance) -> RgbImage {
        let photo = img.dimensions();
        let f = self.frame(photo);
        let mut out = RgbImage::new(f.width, f.height);
        let (w, h) = (f64::from(photo.0), f64::from(photo.1));
        // The way back is a straight line for each row: two points say it all.
        let (fw, fh) = (f64::from(f.width), f64::from(f.height));
        let at = |x: f64, y: f64| {
            let p = self.back(((x + 0.5) / fw, (y + 0.5) / fh), photo);
            (p.0 * w - 0.5, p.1 * h - 0.5)
        };
        let (o, r, d) = (at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0));
        let (right, down) = ((r.0 - o.0, r.1 - o.1), (d.0 - o.0, d.1 - o.1));
        let straight = self.straighten == 0.0;
        let paint = Colours::new(self, balance);
        let row_bytes = f.width as usize * 3;
        let hands = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
        let rows = (f.height as usize).div_ceil(hands);
        std::thread::scope(|s| {
            for (n, part) in out.chunks_mut(rows * row_bytes).enumerate() {
                let paint = &paint;
                s.spawn(move || {
                    for (row, line) in part.chunks_exact_mut(row_bytes).enumerate() {
                        let y = (n * rows + row) as f64;
                        for (x, to) in line.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                            let (px, py) = (o.0 + right.0 * x as f64 + down.0 * y, o.1 + right.1 * x as f64 + down.1 * y);
                            *to = paint.on(if straight { nearest(img, px, py) } else { between(img, px, py) });
                        }
                    }
                });
            }
        });
        self.draw(&mut out, photo);
        out
    }

    fn draw(&self, out: &mut RgbImage, photo: (u32, u32)) {
        if self.marks.is_empty() {
            return;
        }
        let (w, h) = out.dimensions();
        let Some(mut map) = Pixmap::new(w, h) else { return };
        for (to, from) in map.pixels_mut().iter_mut().zip(out.pixels()) {
            *to = tiny_skia::ColorU8::from_rgba(from[0], from[1], from[2], 255).premultiply();
        }
        // As thick as in the photo, however close the crop is.
        let f = self.frame(photo);
        let unit = f64::from(photo.1) / 100.0 * f64::from(h) / (f.half.1 * 2.0);
        for m in &self.marks {
            let point = |x: f64, y: f64| {
                let p = self.there((x, y), photo);
                ((p.0 * f64::from(w)) as f32, (p.1 * f64::from(h)) as f32)
            };
            let mut b = PathBuilder::new();
            if m.shape == Shape::Arrow {
                let (a, z) = (point(m.from.0, m.from.1), point(m.to.0, m.to.1));
                let way = (z.1 - a.1).atan2(z.0 - a.0);
                let side = |turn: f32| (z.0 - 5.0 * unit as f32 * (way + turn).cos(), z.1 - 5.0 * unit as f32 * (way + turn).sin());
                let (l, r) = (side(0.55), side(-0.55));
                b.move_to(a.0, a.1);
                b.line_to(z.0, z.1);
                b.move_to(l.0, l.1);
                b.line_to(z.0, z.1);
                b.line_to(r.0, r.1);
            } else {
                let corners = [(m.from.0, m.from.1), (m.to.0, m.from.1), (m.to.0, m.to.1), (m.from.0, m.to.1)].map(|c| point(c.0, c.1));
                b.move_to(corners[0].0, corners[0].1);
                corners[1..].iter().for_each(|c| b.line_to(c.0, c.1));
                b.close();
            }
            let Some(path) = b.finish() else { continue };
            let mut paint = Paint { anti_alias: true, ..Paint::default() };
            let cover = m.shape == Shape::Cover;
            let c = if cover { [17; 3] } else { m.colour };
            paint.set_color(Color::from_rgba8(c[0], c[1], c[2], 255));
            if cover {
                map.fill_path(&path, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
            }
            let width = ((if cover { 0.6 } else { 1.1 }) * unit) as f32;
            let stroke = Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
            map.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
        for (to, from) in out.pixels_mut().zip(map.pixels()) {
            to.0 = [from.red(), from.green(), from.blue()];
        }
    }
}

/// Hides what is in these places, as left, top, width and height from 0 to 1.
/// So little is left of a face that nobody can bring it back.
pub fn blur(img: &mut RgbImage, places: &[[f64; 4]]) {
    const CELLS: u32 = 5;
    let (w, h) = (f64::from(img.width()), f64::from(img.height()));
    for &[x, y, wide, tall] in places {
        // A little more than the face, with its hair and chin.
        let (rx, ry) = (wide * w * 0.65, tall * h * 0.68);
        let (cx, cy) = ((x + wide / 2.0) * w, (y + tall / 2.0) * h);
        let (left, top) = ((cx - rx).max(0.0), (cy - ry).max(0.0));
        let (right, bottom) = ((cx + rx).min(w), (cy + ry).min(h));
        if right - left < 1.0 || bottom - top < 1.0 {
            continue;
        }
        let (dx, dy) = ((right - left) / f64::from(CELLS), (bottom - top) / f64::from(CELLS));
        let few = RgbImage::from_fn(CELLS, CELLS, |i, j| {
            let from = |c: u32, d: f64, start: f64| (start + f64::from(c) * d) as u32;
            let (x0, y0) = (from(i, dx, left), from(j, dy, top));
            let (x1, y1) = (from(i + 1, dx, left).max(x0 + 1).min(img.width()), from(j + 1, dy, top).max(y0 + 1).min(img.height()));
            let (mut sum, mut n) = ([0u64; 3], 0);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = img.get_pixel(x, y).0;
                    (0..3).for_each(|c| sum[c] += u64::from(p[c]));
                    n += 1;
                }
            }
            image::Rgb(sum.map(|s| (s / n.max(1)) as u8))
        });
        for y in top as u32..bottom.ceil() as u32 {
            for x in left as u32..right.ceil() as u32 {
                let (fx, fy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let far = ((fx - cx) / rx).hypot((fy - cy) / ry);
                let much = ((1.0 - far) / 0.12).clamp(0.0, 1.0);
                if much == 0.0 {
                    continue;
                }
                let new = between(&few, (fx - left) / dx - 0.5, (fy - top) / dy - 0.5);
                let p = img.get_pixel_mut(x, y);
                (0..3).for_each(|c| p.0[c] = (f64::from(p.0[c]) * (1.0 - much) + new[c] * much).round() as u8);
            }
        }
    }
}

fn nearest(img: &RgbImage, x: f64, y: f64) -> [f64; 3] {
    let x = (x.round().max(0.0) as u32).min(img.width() - 1);
    let y = (y.round().max(0.0) as u32).min(img.height() - 1);
    img.get_pixel(x, y).0.map(f64::from)
}

/// A mean of the four pixels around a point.
fn between(img: &RgbImage, x: f64, y: f64) -> [f64; 3] {
    let (x, y) = (x.clamp(0.0, f64::from(img.width() - 1)), y.clamp(0.0, f64::from(img.height() - 1)));
    let (x0, y0) = (x as u32, y as u32);
    let (x1, y1) = ((x0 + 1).min(img.width() - 1), (y0 + 1).min(img.height() - 1));
    let (dx, dy) = (x - f64::from(x0), y - f64::from(y0));
    let p = |x, y| img.get_pixel(x, y).0;
    let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
    std::array::from_fn(|i| {
        let line = |l: u8, r: u8| f64::from(l) * (1.0 - dx) + f64::from(r) * dx;
        line(a[i], b[i]) * (1.0 - dy) + line(c[i], d[i]) * dy
    })
}

/// The colours of an edit, worked out before the first pixel.
struct Colours {
    /// For each of red, green and blue, in steps of a quarter.
    curves: [Vec<f32>; 3],
    strength: f32,
    same: bool,
}

impl Colours {
    fn new(e: &Edit, b: Balance) -> Colours {
        let light = 2f64.powf(e.light.clamp(-50.0, 50.0) / 40.0);
        let contrast = e.contrast.clamp(-50.0, 50.0) / 50.0;
        let warmth = e.warmth.clamp(-50.0, 50.0) / 50.0;
        let warm = [1.0 + 0.14 * warmth, 1.0 + 0.02 * warmth, 1.0 - 0.16 * warmth];
        let curve = |i: usize| {
            (0..=1020)
                .map(|n| {
                    let mut v = f64::from(n) / 1020.0;
                    if e.auto {
                        v = ((v * b.gain[i] - b.low) / (b.high - b.low)).clamp(0.0, 1.0).powf(b.gamma);
                    }
                    // Bright parts come closer to white, and don't reach it.
                    v = v * light / (1.0 + v * (light - 1.0));
                    v = if contrast >= 0.0 {
                        let s = v * v * (3.0 - 2.0 * v);
                        v + (s - v) * contrast * 1.2
                    } else {
                        0.5 + (v - 0.5) * (1.0 + contrast * 0.6)
                    };
                    (v * warm[i]).clamp(0.0, 1.0) as f32 * 255.0
                })
                .collect()
        };
        let strength = (1.0 + e.colour.clamp(-50.0, 50.0) / 50.0) * if e.auto { 1.08 } else { 1.0 };
        let same = !e.auto && [e.light, e.contrast, e.colour, e.warmth].iter().all(|v| *v == 0.0);
        Colours { curves: [curve(0), curve(1), curve(2)], strength: strength as f32, same }
    }

    fn on(&self, p: [f64; 3]) -> [u8; 3] {
        if self.same {
            return p.map(|v| v.round() as u8);
        }
        let c: [f32; 3] = std::array::from_fn(|i| self.curves[i][(p[i] * 4.0) as usize]);
        let grey = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        c.map(|v| (grey + (v - grey) * self.strength).round().clamp(0.0, 255.0) as u8)
    }
}

/// A crop with the subject off its middle: how much closer, and where. `None`
/// when the whole photo is about as good. `keep` are parts that must stay
/// whole, such as faces: x, y, width and height, as parts of the photo.
pub fn best_crop(img: &RgbImage, ratio: f64, keep: &[[f64; 4]]) -> Option<(f64, (f64, f64))> {
    let (w, h) = img.dimensions();
    let tall = (f64::from(w) / ratio).min(f64::from(h));
    let (want_w, want_h) = (NonZeroU32::new((tall * ratio) as u32)?, NonZeroU32::new(tall as u32)?);
    let best = smartcrop::find_best_crop(img, want_w, want_h).ok()?.crop;
    let (cw, ch) = (f64::from(best.width), f64::from(best.height));
    let (w, h) = (f64::from(w), f64::from(h));
    let (mut x, mut y) = (f64::from(best.x), f64::from(best.y));
    // Move it as little as needed for the faces.
    for k in keep {
        x = x.min(k[0] * w).max((k[0] + k[2]) * w - cw);
        y = y.min(k[1] * h).max((k[1] + k[3]) * h - ch);
    }
    if keep.iter().any(|k| k[0] * w < x - 1.0 || k[1] * h < y - 1.0) {
        return None;
    }
    let (x, y) = (x.clamp(0.0, w - cw), y.clamp(0.0, h - ch));
    let closer = (tall / ch - 1.0).max(0.0);
    let shift = ((x + cw / 2.0) / w - 0.5, (y + ch / 2.0) / h - 0.5);
    // Nobody would see that.
    (cw / w < 0.96 || ch / h < 0.96).then_some((closer, shift))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo() -> RgbImage {
        RgbImage::from_fn(60, 40, |x, y| image::Rgb([(x * 4) as u8, (y * 6) as u8, 90]))
    }

    #[test]
    fn nothing_changes_nothing() {
        assert_eq!(Edit::default().apply(&photo(), Balance::default()), photo());
    }

    #[test]
    fn turns_without_a_loss() {
        let turn = |e: Edit| e.apply(&photo(), Balance::default());
        assert_eq!(turn(Edit { quarters: 1, ..Edit::default() }), image::imageops::rotate90(&photo()));
        assert_eq!(turn(Edit { quarters: 3, ..Edit::default() }), image::imageops::rotate270(&photo()));
        assert_eq!(turn(Edit { quarters: 2, ..Edit::default() }), image::imageops::rotate180(&photo()));
        assert_eq!(turn(Edit { mirror: true, ..Edit::default() }), image::imageops::flip_horizontal(&photo()));
        assert_eq!(turn(Edit { flip: true, ..Edit::default() }), image::imageops::flip_vertical(&photo()));
    }

    #[test]
    fn crops_inside_the_photo() {
        let mut e = Edit { ratio: Some(1.0), ..Edit::default() };
        assert_eq!(e.size((60, 40)), (40, 40));
        e.shift = (9.0, 0.0);
        e.settle((60, 40));
        let out = e.apply(&photo(), Balance::default());
        assert_eq!((out.get_pixel(0, 0)[0], out.get_pixel(39, 0)[0]), (80, 236), "the right end");
        e.drag((1.0, 0.0), (60, 40));
        assert_eq!(e.apply(&photo(), Balance::default()).get_pixel(0, 0)[0], 0, "and the left one");
        e.closer = 1.0;
        assert_eq!(e.size((60, 40)), (20, 20));
        // No corner is outside, however it is turned.
        for turn in [-15.0, -4.0, 7.5, 15.0] {
            let e = Edit { straighten: turn, shift: (0.4, -0.3), quarters: 1, ratio: Some(1.8), ..Edit::default() };
            for corner in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let (x, y) = e.back(corner, (6000, 4000));
                assert!((-0.001..=1.001).contains(&x) && (-0.001..=1.001).contains(&y), "{turn} {corner:?} {x} {y}");
            }
        }
    }

    #[test]
    fn goes_there_and_back() {
        for quarters in 0..4 {
            let e = Edit { quarters, mirror: true, straighten: 9.0, ratio: Some(0.8), closer: 0.3, shift: (0.1, 0.05), ..Edit::default() };
            let (x, y) = e.there(e.back((0.2, 0.7), (600, 400)), (600, 400));
            assert!((x - 0.2).abs() < 1e-9 && (y - 0.7).abs() < 1e-9);
        }
    }

    #[test]
    fn goes_through_text() {
        let e = Edit { light: -3.5, quarters: 3, flip: true, ratio: Some(4.0 / 5.0), shift: (0.1, -1.0 / 3.0), ..Edit::default() };
        assert_eq!(Edit::from_numbers(&e.numbers()), Some(e));
        assert_eq!(Edit::from_numbers("1 2"), None);
    }

    #[test]
    fn changes_colours_the_right_way() {
        let grey = RgbImage::from_pixel(4, 4, image::Rgb([120, 120, 120]));
        let on = |e: Edit| e.apply(&grey, Balance::default()).get_pixel(0, 0).0;
        assert!(on(Edit { light: 30.0, ..Edit::default() })[0] > 140);
        assert!(on(Edit { light: -30.0, ..Edit::default() })[0] < 100);
        let warm = on(Edit { warmth: 40.0, ..Edit::default() });
        assert!(warm[0] > 125 && warm[2] < 115);
        let red = RgbImage::from_pixel(2, 2, image::Rgb([200, 80, 80]));
        let none = Edit { colour: -50.0, ..Edit::default() }.apply(&red, Balance::default()).get_pixel(0, 0).0;
        assert!(none[0] == none[1] && none[1] == none[2], "no colour is left: {none:?}");
        // White stays white, and black black.
        let ends = RgbImage::from_fn(2, 1, |x, _| image::Rgb([x as u8 * 255; 3]));
        let e = Edit { light: 50.0, contrast: 50.0, ..Edit::default() }.apply(&ends, Balance::default());
        assert_eq!((e.get_pixel(0, 0)[0], e.get_pixel(1, 0)[0]), (0, 255));
    }

    #[test]
    fn balances_a_dull_photo() {
        let dull = RgbImage::from_fn(200, 10, |x, _| image::Rgb([(60 + x / 2) as u8; 3]));
        let e = Edit { auto: true, ..Edit::default() }.apply(&dull, Balance::of(&dull));
        let (l, r) = (e.get_pixel(0, 0)[0], e.get_pixel(199, 0)[0]);
        assert!(r - l > 135, "it was 99 before: {l} {r}");
    }

    #[test]
    fn a_cover_leaves_nothing_below_it() {
        let mark = Mark { shape: Shape::Cover, from: (0.2, 0.2), to: (0.6, 0.8), colour: [0; 3] };
        for quarters in 0..4 {
            let e = Edit { quarters, light: 40.0, marks: vec![mark], ..Edit::default() };
            let photo = RgbImage::from_pixel(200, 100, image::Rgb([255; 3]));
            let out = e.apply(&photo, Balance::default());
            let at = |x: f64, y: f64| {
                let p = e.there((x, y), (200, 100));
                out.get_pixel((p.0 * f64::from(out.width())) as u32, (p.1 * f64::from(out.height())) as u32).0
            };
            for p in [(0.21, 0.22), (0.4, 0.5), (0.59, 0.78)] {
                assert_eq!(at(p.0, p.1), [17; 3]);
            }
            assert_eq!(at(0.8, 0.5), [255; 3]);
        }
    }

    #[test]
    fn finds_a_crop_with_the_subject() {
        let img = RgbImage::from_fn(300, 200, |x, y| {
            let busy = (220..270).contains(&x) && (60..150).contains(&y) && (x + y) % 6 < 3;
            image::Rgb(if busy { [230, 60, 40] } else { [90, 120, 150] })
        });
        let (closer, shift) = best_crop(&img, 1.25, &[]).unwrap();
        let e = Edit { ratio: Some(1.25), closer, shift, ..Edit::default() };
        let (l, r) = (e.back((0.0, 0.5), (300, 200)).0, e.back((1.0, 0.5), (300, 200)).0);
        assert!(l < 0.74 && r > 0.89, "{l} {r}");
        // A face at the other end has to stay.
        let kept = best_crop(&img, 1.25, &[[0.0, 0.4, 0.1, 0.2]]);
        assert!(kept.is_none_or(|(c, s)| Edit { ratio: Some(1.25), closer: c, shift: s, ..Edit::default() }.back((0.0, 0.5), (300, 200)).0 < 0.01));
    }

    #[test]
    fn a_blurred_face_is_gone() {
        // Stripes, so that anything left of it would be seen.
        let mut img = RgbImage::from_fn(200, 200, |x, _| image::Rgb(if x % 4 < 2 { [255; 3] } else { [0; 3] }));
        let was = img.clone();
        blur(&mut img, &[[0.3, 0.3, 0.4, 0.4], [0.95, 0.95, 0.3, 0.3], [0.5, 0.5, 0.0, 0.0]]);
        let row: Vec<u8> = (70..130).map(|x| img.get_pixel(x, 100).0[0]).collect();
        assert!(row.iter().all(|v| (90..166).contains(v)), "{row:?}");
        assert_eq!(img.get_pixel(20, 100), was.get_pixel(20, 100));
    }
}
