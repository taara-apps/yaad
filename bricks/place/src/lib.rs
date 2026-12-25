//! Says where a photo was taken, and has the outlines of the world. Nothing
//! is asked from the internet: 145,000 towns come with it.
//!
//! The towns are from GeoNames (CC BY 4.0, geonames.org), the outlines from
//! Natural Earth (public domain). `scripts/make-places.py` packs them.

use std::f64::consts::PI;

const TOWNS: &[u8] = include_bytes!("../data/towns.bin");
const WORLD: &[u8] = include_bytes!("../data/world.bin");

/// A town, or the region if there is no town near.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Spot {
    pub name: String,
    /// Empty if it has none, or if it is the name already.
    pub region: String,
    pub country: String,
}

/// Four squares to a degree.
const FINE: f64 = 4.0;
const WIDE: i64 = 1440;
const TALL: i64 = 720;

pub struct Towns {
    countries: Vec<String>,
    /// Which country, and the name.
    regions: Vec<(usize, String)>,
    names: String,
    /// Where each name starts.
    starts: Vec<u32>,
    /// The square of each town, in order.
    cells: Vec<u32>,
    lat: Vec<u8>,
    lon: Vec<u8>,
    size: Vec<u8>,
    region: Vec<u16>,
}

fn parts(file: &[u8]) -> Vec<Vec<u8>> {
    let all = miniz_oxide::inflate::decompress_to_vec_zlib(file).expect("the file is packed with Yaad");
    let (mut out, mut rest) = (Vec::new(), &all[..]);
    while let Some((head, more)) = rest.split_first_chunk::<4>() {
        let (part, next) = more.split_at(u32::from_le_bytes(*head) as usize);
        out.push(part.to_vec());
        rest = next;
    }
    out
}

fn number(from: &mut &[u8]) -> u32 {
    let (mut n, mut shift) = (0, 0);
    while let Some((b, rest)) = from.split_first() {
        *from = rest;
        n |= u32::from(b & 127) << shift;
        shift += 7;
        if b & 128 == 0 {
            break;
        }
    }
    n
}

/// "Reykjavík" as people type it: "reykjavik".
fn fold(name: &str) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    let plain = |c: char| match c {
        'ø' => 'o',
        'ł' => 'l',
        'đ' => 'd',
        'ı' => 'i',
        '’' | 'ʻ' => '\'',
        c => c,
    };
    name.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).map(plain).collect()
}

/// Kilometres, near enough for places that are not far apart.
pub fn far(a: (f64, f64), b: (f64, f64)) -> f64 {
    let x = ((b.1 - a.1 + 180.0).rem_euclid(360.0) - 180.0).to_radians() * f64::midpoint(a.0, b.0).to_radians().cos();
    6371.0 * x.hypot((b.0 - a.0).to_radians())
}

impl Towns {
    /// Takes about 20 ms and 5 MB: drop it when the work is done.
    pub fn open() -> Towns {
        let mut parts = parts(TOWNS).into_iter();
        let mut next = || parts.next().unwrap_or_default();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap_or_default();
        let countries = text(next()).split('\n').map(str::to_owned).collect();
        let regions = text(next())
            .split('\n')
            .filter_map(|l| l.split_once('\t'))
            .map(|(c, n)| (c.parse().unwrap_or(0), n.to_owned()))
            .collect();
        let names = text(next());
        let starts = std::iter::once(0).chain(names.match_indices('\n').map(|m| m.0 as u32 + 1)).collect::<Vec<_>>();
        let steps = next();
        let (mut from, mut at) = (&steps[..], 0);
        let cells = starts
            .iter()
            .map(|_| {
                at += number(&mut from);
                at
            })
            .collect();
        let (lat, lon, size) = (next(), next(), next());
        let region = next().iter().zip(next()).map(|(low, high)| u16::from_le_bytes([*low, high])).collect();
        Towns { countries, regions, names, starts, cells, lat, lon, size, region }
    }

    fn position(&self, i: usize) -> (f64, f64) {
        let c = i64::from(self.cells[i]);
        let part = |b: u8| (f64::from(b) + 0.5) / 256.0;
        (
            ((c / WIDE) as f64 + part(self.lat[i])) / FINE - 90.0,
            ((c % WIDE) as f64 + part(self.lon[i])) / FINE - 180.0,
        )
    }

    fn name(&self, i: usize) -> &str {
        self.names[self.starts[i] as usize..].split('\n').next().unwrap_or("")
    }

    /// How far people would say that they are in it.
    fn reach(&self, i: usize) -> f64 {
        1.5 + 0.011 * (f64::from(self.size[i]) / 10.0).exp2().sqrt()
    }

    fn spot(&self, i: usize) -> Spot {
        let (country, region) = &self.regions[self.region[i] as usize];
        Spot { name: self.name(i).to_owned(), region: region.clone(), country: self.countries[*country].clone() }
    }

    /// Towns up to so many squares away.
    fn around(&self, at: (f64, f64), squares: i64) -> impl Iterator<Item = usize> + '_ {
        let row = ((at.0 + 90.0) * FINE) as i64;
        let column = ((at.1 + 180.0) * FINE) as i64;
        // The squares get narrow near the poles.
        let wide = ((squares as f64 / at.0.to_radians().cos().max(0.05)).ceil() as i64).min(WIDE / 2 - 1);
        (row - squares..=row + squares).filter(|r| (0..TALL).contains(r)).flat_map(move |r| {
            let (from, to) = (column - wide, column + wide);
            // Over the line where the days change, there are two pieces.
            let pieces = [(from.max(0), to.min(WIDE - 1)), (from + WIDE, WIDE - 1), (0, to - WIDE)];
            pieces.into_iter().filter(|(a, b)| a <= b).flat_map(move |(a, b)| {
                let first = self.cells.partition_point(|c| i64::from(*c) < r * WIDE + a);
                let last = self.cells.partition_point(|c| i64::from(*c) <= r * WIDE + b);
                first..last
            })
        })
    }

    /// The place for a latitude and a longitude. None on the open sea.
    pub fn at(&self, lat: f64, lon: f64) -> Option<Spot> {
        if !lat.is_finite() || !lon.is_finite() || lat.abs() > 90.0 || lon.abs() > 180.0 {
            return None;
        }
        let here = (lat, lon.min(179.999_999));
        // A degree of latitude is 111 km.
        for squares in [3, 10] {
            let (mut best, mut next) = (None::<(f64, usize)>, None::<(f64, usize)>);
            for i in self.around(here, squares) {
                let km = far(here, self.position(i));
                let share = km / self.reach(i);
                if best.is_none_or(|b| share < b.0) {
                    best = Some((share, i));
                }
                if next.is_none_or(|n| km < n.0) {
                    next = Some((km, i));
                }
            }
            let (Some((share, town)), Some((km, near))) = (best, next) else { continue };
            // What is near may be hidden behind the edge of what was searched.
            if squares == 3 && km > 70.0 {
                continue;
            }
            if km > 250.0 {
                return None;
            }
            // A large city far away, but in another region than the village
            // next to it, is not where this is.
            if share <= 1.0 || share <= 2.5 && self.region[town] == self.region[near] {
                return Some(self.spot(town));
            }
            let s = self.spot(near);
            return Some(match s.region.is_empty() {
                true => Spot { name: s.country, ..Spot::default() },
                false => Spot { name: s.region, region: String::new(), country: s.country },
            });
        }
        None
    }

    /// Towns whose name starts so, the largest first, and where they are.
    /// What comes after a comma is the region or the country.
    pub fn find(&self, text: &str, most: usize) -> Vec<(Spot, (f64, f64))> {
        let mut parts = text.split(',').map(|p| fold(p.trim()));
        let want = parts.next().unwrap_or_default();
        let within: Vec<String> = parts.filter(|p| !p.is_empty()).collect();
        if want.is_empty() {
            return Vec::new();
        }
        let mut all: Vec<(bool, u8, usize)> = (0..self.starts.len())
            .filter_map(|i| {
                let name = fold(self.name(i));
                name.starts_with(&want).then(|| (name.len() == want.len(), self.size[i], i))
            })
            .collect();
        all.sort_by_key(|a| std::cmp::Reverse((a.0, a.1)));
        let fits = |s: &Spot| within.iter().all(|w| [&s.region, &s.country].iter().any(|n| fold(n).starts_with(w)));
        all.iter().map(|a| (self.spot(a.2), a.2)).filter(|s| fits(&s.0)).take(most).map(|(s, i)| (s, self.position(i))).collect()
    }
}

/// Lines in the numbers of a flat map: 0 to 1 from west to east, and from
/// north to south.
pub type Line = Vec<(f32, f32)>;

pub struct World {
    /// Areas, with the holes in them.
    pub land: Vec<Line>,
    pub lakes: Vec<Line>,
    pub borders: Vec<Line>,
    /// Those that people don't agree about.
    pub disputed: Vec<Line>,
    pub regions: Vec<Line>,
}

/// Where a place is on the flat map (Mercator's, as on the web).
pub fn flat(lat: f64, lon: f64) -> (f64, f64) {
    let lat = lat.clamp(-85.05, 85.05).to_radians();
    ((lon + 180.0) / 360.0, 0.5 - (PI / 4.0 + lat / 2.0).tan().ln() / (2.0 * PI))
}

pub fn world() -> World {
    let mut parts = parts(WORLD).into_iter();
    let mut lines = || {
        let part = parts.next().unwrap_or_default();
        let mut from = &part[..];
        let step = |from: &mut &[u8]| {
            let n = number(from);
            (n >> 1) as i32 ^ -((n & 1) as i32)
        };
        (0..number(&mut from))
            .map(|_| {
                let (mut x, mut y) = (0, 0);
                (0..number(&mut from))
                    .map(|_| {
                        x += step(&mut from);
                        y += step(&mut from);
                        let p = flat(f64::from(y) / 100.0, f64::from(x) / 100.0);
                        (p.0 as f32, p.1 as f32)
                    })
                    .collect()
            })
            .collect()
    };
    World { land: lines(), lakes: lines(), borders: lines(), disputed: lines(), regions: lines() }
}

/// Several things that are too close to each other on the map.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub x: f64,
    pub y: f64,
    /// Which of the things, the one with the most weight first.
    pub of: Vec<usize>,
}

/// Put things together that are nearer than `gap`: position and weight.
/// Each pin stands where its heaviest thing is.
pub fn pins(things: &[(f64, f64, usize)], gap: f64) -> Vec<Pin> {
    let mut order: Vec<usize> = (0..things.len()).collect();
    order.sort_by_key(|i| (std::cmp::Reverse(things[*i].2), *i));
    let mut out: Vec<Pin> = Vec::new();
    for i in order {
        let (x, y, _) = things[i];
        let space = |p: &Pin| (p.x - x).hypot(p.y - y);
        let near = out.iter_mut().filter(|p| space(p) < gap).min_by(|a, b| space(a).total_cmp(&space(b)));
        match near {
            Some(p) => p.of.push(i),
            None => out.push(Pin { x, y, of: vec![i] }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_where_it_is() {
        let t = Towns::open();
        assert!(t.starts.len() == t.region.len() && t.cells.len() == t.lon.len() && t.starts.len() > 140_000);
        let at = |lat, lon| t.at(lat, lon).map(|s| [s.name, s.region, s.country].join("/")).unwrap_or_default();
        for (lat, lon, want) in [
            (45.4236, -75.7009, "Ottawa/Ontario/Canada"),
            (45.4460, -75.6600, "Ottawa/Ontario/Canada"),
            (48.8420, 2.2930, "Paris/Île-de-France/France"),
            (40.6780, -73.9440, "Brooklyn/New York/United States"),
            (28.6315, 77.2167, "Delhi/Delhi/India"),
            (45.4765, -75.7013, "Gatineau/Quebec/Canada"),
            (46.3, -75.2, "Quebec//Canada"),
            (52.2, -117.2, "Alberta//Canada"),
            (26.83, 70.52, "Rajasthan//India"),
            (28.57, 77.32, "Noida/Uttar Pradesh/India"),
            (19.2183, 72.9781, "Thane/Maharashtra/India"),
            (48.8049, 2.1204, "Versailles/Île-de-France/France"),
            (-33.8568, 151.2153, "Sydney/New South Wales/Australia"),
            (1.2834, 103.8607, "Singapore//Singapore"),
            (-16.8, -179.98, "Northern//Fiji"),
            (35.0, -40.0, ""),
            (90.0, 180.0, ""),
            (-90.0, 0.0, ""),
            (f64::NAN, 0.0, ""),
        ] {
            assert_eq!(at(lat, lon), want, "{lat} {lon}");
        }
    }

    #[test]
    fn finds_towns_by_name() {
        let t = Towns::open();
        let found = t.find("reykjavik", 5);
        assert_eq!(found[0].0.name, "Reykjavík");
        assert!(far(found[0].1, (64.1466, -21.9426)) < 5.0);
        assert_eq!(t.find("Paris", 5)[0].0.country, "France");
        assert_eq!(t.find("paris, tex", 5)[0].0.region, "Texas");
        assert_eq!(t.find("par", 5).len(), 5);
        assert_eq!(t.find("łódź", 1)[0].0.country, "Poland");
        assert!(t.find(" ", 5).is_empty() && t.find("xqzzy", 5).is_empty());
    }

    #[test]
    fn the_world_is_whole() {
        let w = world();
        for l in w.land.iter().chain(&w.lakes).chain(&w.borders).chain(&w.disputed).chain(&w.regions) {
            assert!(l.len() > 1 && l.iter().all(|p| (0.0..=1.0).contains(&p.0) && (0.0..=1.0).contains(&p.1)));
        }
        assert!(w.land.len() > 1000 && w.lakes.len() > 100 && !w.disputed.is_empty());
        assert_eq!(flat(0.0, 0.0), (0.5, 0.5));
    }

    #[test]
    fn india_is_as_on_its_own_maps() {
        let w = world();
        type P = (f64, f64);
        let side = |a: P, b: P, c: P| (b.0 - a.0) * (c.1 - a.1) > (b.1 - a.1) * (c.0 - a.0);
        let cross = |a: P, b: P, c: P, d: P| side(a, b, c) != side(a, b, d) && side(c, d, a) != side(c, d, b);
        let wide = |p: (f32, f32)| (f64::from(p.0), f64::from(p.1));
        let apart = |a: P, b: P| {
            let (a, b) = (flat(a.0, a.1), flat(b.0, b.1));
            w.borders.iter().chain(&w.disputed).any(|l| l.windows(2).any(|s| cross(a, b, wide(s[0]), wide(s[1]))))
        };
        let (srinagar, leh, delhi) = ((34.08, 74.80), (34.16, 77.58), (28.61, 77.21));
        // Muzaffarabad, Gilgit, the Siachen Glacier, Aksai Chin; and Arunachal Pradesh.
        for (a, b) in [(srinagar, (34.37, 73.55)), (srinagar, (35.92, 74.31)), (leh, (35.42, 77.1)), (leh, (35.2, 79.2)), (srinagar, delhi), ((27.1, 93.6), (28.7, 95.9))] {
            assert!(!apart(a, b), "{a:?} {b:?}");
        }
        // Lahore, Kathmandu, Lhasa; and China, where two of the lines were joined.
        for (a, b) in [((31.63, 74.87), (31.52, 74.35)), (delhi, (27.71, 85.32)), ((28.7, 95.9), (29.65, 91.14)), ((35.3, 77.65), (36.6, 77.65))] {
            assert!(apart(a, b), "{a:?} {b:?}");
        }
    }

    #[test]
    fn pins_do_not_cover_each_other() {
        let p = pins(&[(0.0, 0.0, 1), (10.0, 0.0, 5), (100.0, 0.0, 2)], 50.0);
        assert_eq!(p, [Pin { x: 10.0, y: 0.0, of: vec![1, 0] }, Pin { x: 100.0, y: 0.0, of: vec![2] }]);
    }
}
