//! Which faces are of one person?

use std::collections::{HashMap, HashSet};

/// A face to put in a group.
pub struct Known<'a> {
    /// Two faces in one photo are two people.
    pub photo: i64,
    /// What a network says about it, from [`unit`].
    pub numbers: &'a [f32],
    /// The person, if that was said before. It stays.
    pub person: Option<i64>,
}

/// The same direction, with a length of 1. Then two faces can be compared.
pub fn unit(mut numbers: Vec<f32>) -> Vec<f32> {
    let length = numbers.iter().map(|n| n * n).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
    numbers.iter_mut().for_each(|n| *n /= length);
    numbers
}

fn alike(a: &[f32], b: &[f32]) -> f32 {
    // In eights: the compiler then does eight at once.
    let mut sum = [0.0; 8];
    let (a8, b8) = (a.chunks_exact(8), b.chunks_exact(8));
    let rest: f32 = a8.remainder().iter().zip(b8.remainder()).map(|(a, b)| a * b).sum();
    for (a, b) in a8.zip(b8) {
        (0..8).for_each(|i| sum[i] += a[i] * b[i]);
    }
    sum.iter().sum::<f32>() + rest
}

struct Group {
    faces: Vec<usize>,
    /// Of all its faces, so that comparing two groups is one step.
    sum: Vec<f32>,
    photos: HashSet<i64>,
    person: Option<i64>,
}

/// Puts the faces of one person together: a number for each face, the same one
/// for the same person. The faces of two groups have to be `limit` alike on
/// average, not only the nearest two, so one odd photo can't join two people.
pub fn group(faces: &[Known], limit: f32) -> Vec<usize> {
    let mut at: Vec<usize> = Vec::with_capacity(faces.len());
    let mut groups: Vec<Option<Group>> = Vec::new();
    let mut people = HashMap::new();
    for (i, f) in faces.iter().enumerate() {
        let new = groups.len();
        let g = f.person.map_or(new, |p| *people.entry(p).or_insert(new));
        if g == new {
            groups.push(Some(Group { faces: vec![], sum: vec![0.0; f.numbers.len()], photos: HashSet::new(), person: f.person }));
        }
        let group = groups[g].as_mut().expect("it's new or has a person");
        group.faces.push(i);
        group.photos.insert(f.photo);
        group.sum.iter_mut().zip(f.numbers).for_each(|(s, n)| *s += n);
        at.push(g);
    }
    let mut pairs = Vec::new();
    for (a, x) in faces.iter().enumerate() {
        for (b, y) in faces.iter().enumerate().skip(a + 1) {
            if x.photo != y.photo && (x.person.is_none() || y.person.is_none()) {
                let how = alike(x.numbers, y.numbers);
                if how >= limit {
                    pairs.push((how, a as u32, b as u32));
                }
            }
        }
    }
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
    // A pair that didn't fit at first can fit when its groups have grown.
    loop {
        let before = pairs.len();
        pairs.retain(|&(_, a, b)| {
            let (a, b) = (at[a as usize], at[b as usize]);
            if a == b {
                return false;
            }
            let (Some(x), Some(y)) = (&groups[a], &groups[b]) else { return false };
            if (x.person.is_some() && y.person.is_some()) || !x.photos.is_disjoint(&y.photos) {
                return false;
            }
            if alike(&x.sum, &y.sum) < limit * (x.faces.len() * y.faces.len()) as f32 {
                return true;
            }
            let (to, from) = if x.faces.len() < y.faces.len() { (b, a) } else { (a, b) };
            let from = groups[from].take().expect("both are there");
            from.faces.iter().for_each(|f| at[*f] = to);
            let to = groups[to].as_mut().expect("both are there");
            to.sum.iter_mut().zip(&from.sum).for_each(|(s, n)| *s += n);
            to.faces.extend(from.faces);
            to.photos.extend(from.photos);
            to.person = to.person.or(from.person);
            false
        });
        if pairs.len() == before || pairs.is_empty() {
            return at;
        }
    }
}
