//! Which faces are of one person?

use std::collections::{HashMap, HashSet};

/// A face to put in a group.
#[derive(Clone, Default)]
pub struct Known<'a> {
    /// Two faces in one photo are two people.
    pub photo: i64,
    /// What a network says about it, from [`unit`].
    pub numbers: &'a [f32],
    /// The person, if that was said before. It stays.
    pub person: Option<i64>,
    /// Somebody said so. Otherwise it was a guess.
    pub said: bool,
    /// People it isn't, because somebody said so.
    pub not: &'a [i64],
    /// The group it was in before. Faces that were together stay together,
    /// and only new ones are compared one by one.
    pub before: Option<i64>,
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
    let ((a8, a_rest), (b8, b_rest)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    for (a, b) in a8.iter().zip(b8) {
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
    /// Those that somebody said are of this person.
    said: Vec<usize>,
    not: HashSet<i64>,
}

/// How many of the faces that somebody named a new one is compared with.
const CLOSEST: usize = 5;
/// How much more alike than `limit` those have to be. Measured in a library
/// with 6 people: of 365 names that were hidden, 277 were found again and none
/// was wrong. With the average of all faces it was 28.
const CLOSER: f32 = 0.05;

impl Group {
    fn add(&mut self, i: usize, f: &Known) {
        self.faces.push(i);
        if f.said {
            self.said.push(i);
        }
        self.photos.insert(f.photo);
        self.not.extend(f.not);
        self.sum.iter_mut().zip(f.numbers).for_each(|(s, n)| *s += n);
    }

    /// Can these two be one person, whatever they look like?
    fn may(&self, o: &Group) -> bool {
        let isnt = |a: &Group, b: &Group| a.person.is_some_and(|p| b.not.contains(&p));
        !(self.person.is_some() && o.person.is_some())
            && !isnt(self, o)
            && !isnt(o, self)
            && self.photos.is_disjoint(&o.photos)
    }

    /// How alike their faces are, on average.
    fn alike(&self, o: &Group) -> f32 {
        alike(&self.sum, &o.sum) / (self.faces.len() * o.faces.len()) as f32
    }

    /// How alike new faces are to the person that one of these is: `None` if
    /// none is, or too few faces are known. The average of all says little
    /// about somebody in very many photos, who looks different in each. So
    /// the faces most like it count, and only those that somebody named: one
    /// wrong guess would bring the next.
    fn close(&self, o: &Group, faces: &[Known]) -> Option<f32> {
        let (known, new) = if self.person.is_some() { (self, o) } else { (o, self) };
        if known.said.len() < CLOSEST {
            return None;
        }
        let one = |f: &usize| {
            let mut all: Vec<f32> = known.said.iter().map(|k| alike(faces[*k].numbers, faces[*f].numbers)).collect();
            all.select_nth_unstable_by(CLOSEST - 1, |x, y| y.total_cmp(x));
            all[..CLOSEST].iter().sum::<f32>() / CLOSEST as f32
        };
        Some(new.faces.iter().map(one).sum::<f32>() / new.faces.len() as f32)
    }
}

/// How many of the faces most like it are looked at for each face. A person
/// can have thousands: all pairs of those would fill the memory.
const NEAREST: usize = 40;

/// Puts the faces of one person together: a number for each face, the same one
/// for the same person. The faces of two groups have to be `limit` alike on
/// average, not only the nearest two, so one odd photo can't join two people.
/// For a person with some named faces, those are what counts.
pub fn group(faces: &[Known], limit: f32) -> Vec<usize> {
    let mut at: Vec<usize> = Vec::with_capacity(faces.len());
    let mut groups = begin(faces, |new, f| match (f.person, f.before) {
        (Some(p), _) => (0, p),
        (None, Some(g)) => (1, g),
        (None, None) => (2, new as i64),
    }, &mut at);
    let old = |f: &Known| f.person.is_some() || f.before.is_some();
    let mut pairs = Vec::new();
    let mut near = Vec::new();
    for (a, x) in faces.iter().enumerate() {
        near.clear();
        for (b, y) in faces.iter().enumerate().skip(a + 1) {
            if x.photo != y.photo && !(old(x) && old(y)) {
                let how = alike(x.numbers, y.numbers);
                if how >= limit {
                    near.push((how, a as u32, b as u32));
                }
            }
        }
        if near.len() > NEAREST {
            near.select_nth_unstable_by(NEAREST, |x, y| y.0.total_cmp(&x.0));
            near.truncate(NEAREST);
        }
        pairs.append(&mut near);
    }
    join(faces, &mut groups, &mut at, pairs, limit);
    // Then the groups that are left, each as a whole.
    loop {
        let left: Vec<usize> = (0..groups.len()).filter(|g| groups[*g].is_some()).collect();
        let mut pairs = Vec::new();
        for (n, &a) in left.iter().enumerate() {
            let x = groups[a].as_ref().expect("it's left");
            for &b in &left[n + 1..] {
                let y = groups[b].as_ref().expect("it's left");
                if !x.may(y) {
                    continue;
                }
                let (how, least) = x.close(y, faces).map_or_else(|| (x.alike(y), limit), |how| (how, limit + CLOSER));
                if how >= least {
                    pairs.push((how, x.faces[0] as u32, y.faces[0] as u32));
                }
            }
        }
        if pairs.is_empty() || !join(faces, &mut groups, &mut at, pairs, limit) {
            return at;
        }
    }
}

fn begin<K: std::hash::Hash + Eq>(faces: &[Known], key: impl Fn(usize, &Known) -> K, at: &mut Vec<usize>) -> Vec<Option<Group>> {
    let mut groups: Vec<Option<Group>> = Vec::new();
    let mut keys = HashMap::new();
    for (i, f) in faces.iter().enumerate() {
        let new = groups.len();
        let g = *keys.entry(key(i, f)).or_insert(new);
        if g == new {
            groups.push(Some(Group {
                faces: vec![],
                sum: vec![0.0; f.numbers.len()],
                photos: HashSet::new(),
                person: f.person,
                said: vec![],
                not: HashSet::new(),
            }));
        }
        groups[g].as_mut().expect("nothing is joined yet").add(i, f);
        at.push(g);
    }
    groups
}

/// Joins the groups of pairs of faces, the most alike first. False if none fit.
fn join(faces: &[Known], groups: &mut [Option<Group>], at: &mut [usize], mut pairs: Vec<(f32, u32, u32)>, limit: f32) -> bool {
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
    let mut any = false;
    // A pair that didn't fit at first can fit when its groups have grown.
    loop {
        let before = pairs.len();
        let mut joined = false;
        pairs.retain(|&(_, a, b)| {
            let (a, b) = (at[a as usize], at[b as usize]);
            if a == b {
                return false;
            }
            let (Some(x), Some(y)) = (&groups[a], &groups[b]) else { return false };
            if !x.may(y) {
                return false;
            }
            match x.close(y, faces) {
                Some(how) if how < limit + CLOSER => return false,
                None if x.alike(y) < limit => return true,
                _ => {}
            }
            let (to, from) = if x.faces.len() < y.faces.len() { (b, a) } else { (a, b) };
            let from = groups[from].take().expect("both are there");
            from.faces.iter().for_each(|f| at[*f] = to);
            let to = groups[to].as_mut().expect("both are there");
            to.sum.iter_mut().zip(&from.sum).for_each(|(s, n)| *s += n);
            to.faces.extend(from.faces);
            to.photos.extend(from.photos);
            to.not.extend(from.not);
            to.said.extend(from.said);
            to.person = to.person.or(from.person);
            joined = true;
            false
        });
        any |= joined;
        if !joined || pairs.is_empty() || pairs.len() == before {
            return any;
        }
    }
}

/// Groups that may be of a person with a name, though not surely: the group's
/// number from [`group`], the person, and how alike they are. The most alike
/// first, and each group once.
pub fn maybe(faces: &[Known], groups: &[usize], least: f32) -> Vec<(usize, i64, f32)> {
    let all = begin(faces, |i, _| groups[i], &mut Vec::new());
    let mut whole: Vec<(usize, Group)> = all.into_iter().flatten().map(|g| (groups[g.faces[0]], g)).collect();
    for (_, g) in &mut whole {
        g.person = g.faces.iter().find_map(|f| faces[*f].person);
    }
    let (named, rest): (Vec<_>, Vec<_>) = whole.into_iter().partition(|g| g.1.person.is_some());
    let mut out: Vec<_> = rest
        .iter()
        .filter_map(|(n, g)| {
            let fits = named.iter().filter(|p| p.1.may(g)).map(|p| (*n, p.1.person.expect("it's named"), p.1.alike(g)));
            fits.filter(|f| f.2 >= least).max_by(|a, b| a.2.total_cmp(&b.2))
        })
        .collect();
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out
}
