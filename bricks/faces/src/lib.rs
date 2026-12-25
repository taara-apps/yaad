//! Finds the faces in a photo, cuts them out so that the eyes are always in
//! the same place, and puts the faces of one person together.
//!
//! This is only the thinking around two networks. Whoever uses it runs them:
//! YuNet gets [`Sheet::numbers`] and its answer goes to [`Sheet::faces`]; a
//! network that knows faces apart gets a [`cut`] and gives the numbers that
//! [`group`] compares.

mod group;

pub use group::{Known, group, maybe, unit};

/// The width and height of a face that was cut out.
pub const CUT: usize = 112;
/// How sure YuNet has to be.
const SURE: f32 = 0.6;
/// Two faces that share more than this are one, found twice.
const SHARED: f32 = 0.3;
/// Where the eyes, nose and corners of the mouth go in a face that is cut out.
/// The networks have learned from faces like this.
const PLACES: [[f32; 2]; 5] =
    [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]];

/// The networks that know faces apart. Each wants its numbers in its own way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    AuraFace,
    SFace,
}

impl Kind {
    /// Its input, `[1, 3, CUT, CUT]`, from a [`cut`]: all reds, all greens, all blues.
    pub fn numbers(self, cut: &[u8]) -> Vec<f32> {
        let one = |v: &u8| match self {
            Kind::AuraFace => (f32::from(*v) - 127.5) / 127.5,
            Kind::SFace => f32::from(*v),
        };
        (0..3).flat_map(|c| cut.iter().skip(c).step_by(3)).map(one).collect()
    }
}

/// A picture: three bytes for each pixel, row by row.
#[derive(Clone, Copy)]
pub struct Picture<'a> {
    pub rgb: &'a [u8],
    pub width: usize,
    pub height: usize,
}

/// A face, in pixels of the picture that it was found in.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// 0 to 1.
    pub sure: f32,
    /// Eyes, nose, corners of the mouth; left in the picture comes first.
    pub points: [[f32; 2]; 5],
}

/// What YuNet looks at: a picture on a sheet whose sides it can divide by 32.
pub struct Sheet {
    pub width: usize,
    pub height: usize,
}

impl Sheet {
    pub fn of(p: Picture) -> Sheet {
        Sheet { width: p.width.next_multiple_of(32), height: p.height.next_multiple_of(32) }
    }

    /// Its input, `[1, 3, height, width]`: all blues, all greens, all reds.
    pub fn numbers(&self, p: Picture) -> Vec<f32> {
        let mut out = vec![0.0; 3 * self.width * self.height];
        for (c, plane) in out.chunks_exact_mut(self.width * self.height).enumerate() {
            for (to, from) in plane.chunks_exact_mut(self.width).zip(p.rgb.chunks_exact(p.width * 3)) {
                for (to, from) in to.iter_mut().zip(from.as_chunks::<3>().0) {
                    *to = f32::from(from[2 - c]);
                }
            }
        }
        out
    }

    /// Reads its answer. `part` gives an output by its name, such as `cls_8`.
    pub fn faces<'a>(&self, part: impl Fn(&str) -> Option<&'a [f32]>) -> Result<Vec<Face>, String> {
        let mut all = Vec::new();
        for step in [8, 16, 32] {
            let (across, down) = (self.width / step, self.height / step);
            let get = |name: &str, each: usize| {
                let name = format!("{name}_{step}");
                part(&name).filter(|p| p.len() == across * down * each).ok_or(format!("This isn't YuNet: no {name}"))
            };
            let (class, object, boxes, points) = (get("cls", 1)?, get("obj", 1)?, get("bbox", 4)?, get("kps", 10)?);
            let size = step as f32;
            for i in 0..across * down {
                let sure = (class[i].clamp(0.0, 1.0) * object[i].clamp(0.0, 1.0)).sqrt();
                if sure < SURE {
                    continue;
                }
                let (cx, cy) = ((i % across) as f32, (i / across) as f32);
                let (b, p) = (&boxes[i * 4..][..4], &points[i * 10..][..10]);
                let (width, height) = (b[2].exp() * size, b[3].exp() * size);
                all.push(Face {
                    x: (cx + b[0]) * size - width / 2.0,
                    y: (cy + b[1]) * size - height / 2.0,
                    width,
                    height,
                    sure,
                    points: std::array::from_fn(|n| [(p[n * 2] + cx) * size, (p[n * 2 + 1] + cy) * size]),
                });
            }
        }
        Ok(once(all))
    }
}

/// What a network says: each output, with its name.
pub type Said = Vec<(String, Vec<f32>)>;

/// All the faces in a photo, in pixels of the first picture. The others are
/// smaller ones of the same photo: a large face is easier to see in those.
/// `run` gives YuNet an input and its shape.
pub fn find(sizes: &[Picture], mut run: impl FnMut([usize; 4], Vec<f32>) -> Result<Said, String>) -> Result<Vec<Face>, String> {
    let mut all = Vec::new();
    for p in sizes {
        let sheet = Sheet::of(*p);
        let out = run([1, 3, sheet.height, sheet.width], sheet.numbers(*p))?;
        let faces = sheet.faces(|name| out.iter().find(|o| o.0 == name).map(|o| &o.1[..]))?;
        all.extend(faces.iter().map(|f| f.scaled(sizes[0].width as f32 / p.width as f32)));
    }
    Ok(once(all))
}

impl Face {
    /// The same face in a picture `times` as large.
    pub fn scaled(&self, times: f32) -> Face {
        Face {
            x: self.x * times,
            y: self.y * times,
            width: self.width * times,
            height: self.height * times,
            sure: self.sure,
            points: self.points.map(|p| p.map(|v| v * times)),
        }
    }

    fn shares(&self, o: &Face) -> f32 {
        let across = (self.x + self.width).min(o.x + o.width) - self.x.max(o.x);
        let down = (self.y + self.height).min(o.y + o.height) - self.y.max(o.y);
        let both = across.max(0.0) * down.max(0.0);
        both / (self.width * self.height + o.width * o.height - both)
    }
}

/// Each face once, the surest first. For the answers from more than one size
/// of the same photo too.
pub fn once(mut all: Vec<Face>) -> Vec<Face> {
    let whole = |f: &Face| [f.x, f.y, f.width, f.height, f.sure].iter().chain(f.points.iter().flatten()).all(|v| v.is_finite());
    all.retain(whole);
    all.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    let mut out: Vec<Face> = Vec::new();
    for f in all {
        if out.iter().all(|o| o.shares(&f) < SHARED) {
            out.push(f);
        }
    }
    out
}

/// Cuts a face out, turned and scaled so that the eyes, nose and mouth are
/// where the networks expect them: [`CUT`] × [`CUT`] pixels, three bytes each.
pub fn cut(p: Picture, points: &[[f32; 2]; 5]) -> Vec<u8> {
    // The turn and scale that bring the points nearest to their places. It's
    // looked for the other way round, from a place to the picture.
    let mean = |p: &[[f32; 2]; 5]| [0, 1].map(|i| p.iter().map(|p| p[i]).sum::<f32>() / 5.0);
    let (from, to) = (mean(&PLACES), mean(points));
    let (mut a, mut b, mut size) = (0.0, 0.0, 0.0);
    for (f, t) in PLACES.iter().zip(points) {
        let (fx, fy, tx, ty) = (f[0] - from[0], f[1] - from[1], t[0] - to[0], t[1] - to[1]);
        a += fx * tx + fy * ty;
        b += fx * ty - fy * tx;
        size += fx * fx + fy * fy;
    }
    (a, b) = (a / size, b / size);
    // For a face larger than the cut, the mean of a few points in each pixel.
    let fine = (a.hypot(b).ceil() as usize).clamp(1, 8);
    let mut out = Vec::with_capacity(CUT * CUT * 3);
    for y in 0..CUT {
        for x in 0..CUT {
            let mut sum = [0.0; 3];
            for n in 0..fine * fine {
                let at = |v: usize, n: usize| v as f32 + (n as f32 + 0.5) / fine as f32 - 0.5;
                let (fx, fy) = (at(x, n % fine) - from[0], at(y, n / fine) - from[1]);
                let c = pixel(p, a * fx - b * fy + to[0], b * fx + a * fy + to[1]);
                (0..3).for_each(|i| sum[i] += c[i]);
            }
            out.extend(sum.map(|s| (s / (fine * fine) as f32).round() as u8));
        }
    }
    out
}

/// Between four pixels. Black outside.
fn pixel(p: Picture, x: f32, y: f32) -> [f32; 3] {
    let (left, top) = (x.floor(), y.floor());
    let mut out = [0.0; 3];
    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let (px, py) = (left as i64 + dx, top as i64 + dy);
        if px < 0 || py < 0 || px >= p.width as i64 || py >= p.height as i64 {
            continue;
        }
        let part = (1.0 - (x - px as f32).abs()) * (1.0 - (y - py as f32).abs());
        let i = (py as usize * p.width + px as usize) * 3;
        (0..3).for_each(|c| out[c] += part * f32::from(p.rgb[i + c]));
    }
    out
}

#[cfg(test)]
mod tests;
