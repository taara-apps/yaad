//! Sees what is alike, blurry or a certain colour. Plain arithmetic on a
//! small copy of the photo: no model, no files, no dependencies.

/// The size `look` wants its pixels in.
pub const SIDE: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Pictures that look the same have nearly the same bits.
    pub hash: u64,
    /// Bigger is sharper. Only comparable between photos of one scene.
    pub sharpness: f64,
    /// `Blue`, `Red`… whatever covers a good part of the picture.
    pub colours: Vec<&'static str>,
}

/// Look at a photo scaled to `SIDE` × `SIDE`, as R, G, B bytes. `None` when
/// that isn't what was given.
pub fn look(rgb: &[u8]) -> Option<Look> {
    if rgb.len() != SIDE * SIDE * 3 {
        return None;
    }
    let grey: Vec<f64> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]))
        .collect();
    Some(Look {
        hash: hash(&grey),
        sharpness: sharpness(&grey),
        colours: colours(rgb),
    })
}

/// Is each of 8 × 8 patches brighter than the one to its right?
fn hash(grey: &[f64]) -> u64 {
    let patch = |cx: usize, cy: usize| {
        let (x0, x1) = (cx * SIDE / 9, (cx + 1) * SIDE / 9);
        let (y0, y1) = (cy * SIDE / 8, (cy + 1) * SIDE / 8);
        let mut sum = 0.0;
        for y in y0..y1 {
            sum += grey[y * SIDE + x0..y * SIDE + x1].iter().sum::<f64>();
        }
        sum / ((x1 - x0) * (y1 - y0)) as f64
    };
    let mut bits = 0;
    for y in 0..8 {
        for x in 0..8 {
            bits = bits << 1 | u64::from(patch(x, y) > patch(x + 1, y) + 0.5);
        }
    }
    bits
}

/// How much neighbouring pixels differ (the variance of the Laplacian).
fn sharpness(grey: &[f64]) -> f64 {
    let mut edges = Vec::with_capacity(SIDE * SIDE);
    for y in 1..SIDE - 1 {
        for x in 1..SIDE - 1 {
            let i = y * SIDE + x;
            edges.push(grey[i - 1] + grey[i + 1] + grey[i - SIDE] + grey[i + SIDE] - 4.0 * grey[i]);
        }
    }
    let mean = edges.iter().sum::<f64>() / edges.len() as f64;
    edges.iter().map(|e| (e - mean).powi(2)).sum::<f64>() / edges.len() as f64
}

/// How blurry the sharpest part of a photo is: near 0 when it is sharp to the
/// last pixel, near 1 when nothing is. `None` when there is too little in the
/// picture to tell, such as a clear sky. Give it the photo with 512 pixels on
/// its long side: less hides the blur, and more shows what nobody sees.
pub fn blur(rgb: &[u8], width: usize) -> Option<f64> {
    const TILE: usize = 48;
    let height = rgb.len() / 3 / width.max(1);
    let grey: Vec<f32> = rgb.as_chunks::<3>().0.iter().map(|p| (77.0 * f32::from(p[0]) + 150.0 * f32::from(p[1]) + 29.0 * f32::from(p[2])) / 256.0).collect();
    let (soft, softer) = { let a = smooth(&grey, width, height, 1); let b = smooth(&a, width, height, 2); (a, b) };
    let mut tiles = Vec::new();
    for y in (4..height.saturating_sub(TILE + 4)).step_by(TILE / 2) {
        for x in (4..width.saturating_sub(TILE + 4)).step_by(TILE / 2) {
            let (mut fine, mut coarse) = (0.0f32, 0.0f32);
            for row in y..y + TILE {
                for i in row * width + x..row * width + x + TILE {
                    fine += (grey[i] - soft[i]).powi(2);
                    coarse += (soft[i] - softer[i]).powi(2);
                }
            }
            // Something must be there to be sharp.
            if coarse > 6.0 * (TILE * TILE) as f32 {
                tiles.push(f64::from(fine / coarse).sqrt());
            }
        }
    }
    if tiles.len() < 4 {
        return None;
    }
    tiles.sort_by(f64::total_cmp);
    // Not the very sharpest: that can be a date or a frame.
    Some((1.0 - tiles[tiles.len() * 19 / 20]).clamp(0.0, 1.0))
}

/// The mean of the pixels around each, `n` to all sides, twice.
fn smooth(grey: &[f32], width: usize, height: usize, n: usize) -> Vec<f32> {
    let pass = |from: &[f32], step: usize, len: usize, lines: usize, next: usize| {
        let mut to = vec![0.0; from.len()];
        for l in 0..lines {
            for i in 0..len {
                let (a, b) = (i.saturating_sub(n), (i + n).min(len - 1));
                to[l * next + i * step] = (a..=b).map(|k| from[l * next + k * step]).sum::<f32>() / (b - a + 1) as f32;
            }
        }
        to
    };
    let across = |f: &[f32]| pass(f, 1, width, height, width);
    let down = |f: &[f32]| pass(f, width, height, width, 1);
    down(&across(&down(&across(grey))))
}

fn colours(rgb: &[u8]) -> Vec<&'static str> {
    let mut count: Vec<(&'static str, usize)> = Vec::new();
    for name in rgb.as_chunks::<3>().0.iter().filter_map(|p| colour(p[0], p[1], p[2])) {
        match count.iter_mut().find(|c| c.0 == name) {
            Some(c) => c.1 += 1,
            None => count.push((name, 1)),
        }
    }
    // An eighth of the picture is enough to say "something yellow".
    count.retain(|c| c.1 * 8 >= SIDE * SIDE);
    count.sort_by_key(|c| std::cmp::Reverse(c.1));
    count.into_iter().map(|c| c.0).collect()
}

/// The everyday name of a colour. Greys, and anything nearly grey, have none.
fn colour(r: u8, g: u8, b: u8) -> Option<&'static str> {
    let [r, g, b] = [r, g, b].map(|v| f64::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if max < 0.2 || d / max < 0.3 {
        return None;
    }
    let hue = 60.0
        * if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
    Some(match hue {
        h if !(15.0..335.0).contains(&h) => {
            if d / max < 0.55 && max > 0.7 { "Pink" } else { "Red" }
        }
        h if h < 42.0 => {
            if max < 0.65 { "Brown" } else { "Orange" }
        }
        h if h < 68.0 => "Yellow",
        h if h < 170.0 => "Green",
        h if h < 255.0 => "Blue",
        h if h < 290.0 => "Purple",
        _ => "Pink",
    })
}

/// What `similar` needs to know about a photo.
#[derive(Clone, Debug)]
pub struct Shot {
    pub id: i64,
    /// Seconds, on any clock that is the same for all.
    pub time: i64,
    pub hash: u64,
    pub sharpness: f64,
    pub favourite: bool,
}

/// Groups of photos of one moment that look nearly the same. The best one is
/// first: a favourite, or else the sharpest.
pub fn similar(shots: &[Shot]) -> Vec<Vec<i64>> {
    /// Two photos of one moment are this close together,
    const SECONDS: i64 = 90;
    /// and differ in no more than this many of the 64 bits.
    const BITS: u32 = 8;
    let mut all: Vec<&Shot> = shots.iter().collect();
    all.sort_by_key(|s| (s.time, s.id));
    let mut groups: Vec<Vec<&Shot>> = Vec::new();
    for s in all {
        // Compared with the first one, so a slow pan doesn't become one group.
        match groups.last_mut() {
            Some(g)
                if s.time - g[g.len() - 1].time <= SECONDS
                    && (s.hash ^ g[0].hash).count_ones() <= BITS =>
            {
                g.push(s)
            }
            _ => groups.push(vec![s]),
        }
    }
    groups
        .into_iter()
        .filter(|g| g.len() > 1)
        .map(|mut g| {
            g.sort_by(|a, b| {
                (b.favourite, b.sharpness)
                    .partial_cmp(&(a.favourite, a.sharpness))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            g.into_iter().map(|s| s.id).collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        (0..SIDE * SIDE).flat_map(|i| f(i % SIDE, i / SIDE)).collect()
    }

    #[test]
    fn names_colours() {
        for (rgb, name) in [
            ([20, 60, 200], "Blue"),
            ([200, 20, 20], "Red"),
            ([240, 220, 30], "Yellow"),
            ([240, 130, 20], "Orange"),
            ([120, 70, 30], "Brown"),
            ([30, 140, 40], "Green"),
            ([250, 170, 190], "Pink"),
            ([110, 40, 190], "Purple"),
        ] {
            assert_eq!(look(&picture(|_, _| rgb)).unwrap().colours, [name]);
        }
        assert!(look(&picture(|_, _| [128; 3])).unwrap().colours.is_empty());
    }

    #[test]
    fn blur_is_less_sharp_and_still_alike() {
        let sharp = look(&picture(|x, _| [if x / 8 % 2 == 0 { 30 } else { 220 }; 3])).unwrap();
        let soft = look(&picture(|x, _| {
            [(125.0 - 95.0 * ((x as f64 + 0.5) * std::f64::consts::PI / 8.0).sin()) as u8; 3]
        }))
        .unwrap();
        assert!(sharp.sharpness > soft.sharpness * 2.0);
        assert!((sharp.hash ^ soft.hash).count_ones() <= 8);
    }

    #[test]
    fn groups_one_moment_with_the_best_first() {
        let shot = |id, time, hash, sharpness| Shot { id, time, hash, sharpness, favourite: false };
        let mut s = vec![
            shot(1, 0, 0b1111, 5.0),
            shot(2, 10, 0b0111, 9.0),
            shot(3, 20, u64::MAX, 9.0),
            shot(4, 5000, 0b1111, 9.0),
        ];
        assert_eq!(similar(&s), [vec![2, 1]]);
        s[0].favourite = true;
        assert_eq!(similar(&s), [vec![1, 2]]);
    }

    #[test]
    fn wrong_size_is_refused() {
        assert!(look(&[0; 12]).is_none());
    }
}
