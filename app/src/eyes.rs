//! Finding and knowing faces: which networks there are, where they come from,
//! and how the bricks work together on a photo.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use yaad_faces::{Kind, Known, Picture};
use yaad_fetch::Wanted;
use yaad_library::{Ask, Found, Library};
use yaad_models::Net;
use yaad_thumb::Pixels;

use crate::get::Set;
use crate::settings::Settings;

/// The job in the settings.
pub const JOB: &str = "people";

/// Two networks that work together: one finds faces, one knows them apart.
pub struct Pair {
    pub set: Set,
    kind: Kind,
    /// How alike two faces of one person are. Measured on LFW: at this limit,
    /// 99.8 % of the faces were in the right group.
    limit: f32,
}

const FINDER: (&str, Wanted) = (
    "yunet-2023mar.onnx",
    Wanted {
        from: "https://huggingface.co/opencv/face_detection_yunet/resolve/3cc26e7f1014a5ee5d74a42acee58bafc9d0a310/face_detection_yunet_2023mar.onnx",
        size: 232_589,
        sum: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
    },
);

pub static PAIRS: [Pair; 2] = [
    Pair {
        set: Set {
            job: JOB,
            id: "@sface",
            name: "YuNet + SFace",
            about: "Quick on every computer",
            terms: "From OpenCV on Hugging Face. MIT and Apache 2.0 licences.",
            files: &[
                FINDER,
                (
                    "sface-2021dec.onnx",
                    Wanted {
                        from: "https://huggingface.co/opencv/face_recognition_sface/resolve/3d7082438a6e4551e840c9b2bb60b71e8da4b524/face_recognition_sface_2021dec.onnx",
                        size: 38_696_353,
                        sum: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
                    },
                ),
            ],
        },
        kind: Kind::SFace,
        limit: 0.45,
    },
    Pair {
        set: Set {
            job: JOB,
            id: "@auraface",
            name: "YuNet + AuraFace",
            about: "Larger and much slower, for a strong computer",
            terms: "From OpenCV and fal on Hugging Face. MIT and Apache 2.0 licences.",
            files: &[
                FINDER,
                (
                    "auraface-v1.onnx",
                    Wanted {
                        from: "https://huggingface.co/fal/AuraFace-v1/resolve/af6d057c9b0ec4071d4c49c80e3539258798b609/glintr100.onnx",
                        size: 260_694_151,
                        sum: "a7933ea5330113b01c9b60351d8f4c33003f145d8470ac5f0e52ee2effe25c60",
                    },
                ),
            ],
        },
        kind: Kind::AuraFace,
        limit: 0.40,
    },
];

/// The pair that is on, with what the person chose for it.
#[derive(Clone, Copy)]
pub struct Eyes {
    pub pair: &'static Pair,
    /// How alike two faces must be.
    limit: f32,
    /// The size of the smallest face, as a part of the photo.
    least: f64,
}

/// Smaller faces are of strangers far away.
pub const SIZES: [(&str, &str, f64); 3] = [("tiny", "Tiny", 0.0), ("medium", "Medium", 0.04), ("large", "Large", 0.1)];

/// As a part of the photo's sides. None is ever 0.
pub fn size(place: &[f64; 4]) -> f64 {
    (place[2] * place[3]).max(0.0).sqrt()
}

pub fn least(s: &Settings) -> f64 {
    SIZES.iter().find(|x| x.0 == s.face).map_or(SIZES[1].2, |x| x.2)
}

impl Eyes {
    pub fn of(s: &Settings) -> Option<Eyes> {
        let id = s.jobs.get(JOB)?;
        let pair = PAIRS.iter().find(|p| p.set.id == id && p.set.here())?;
        // 60 is in the settings when nobody has moved it.
        let limit = pair.limit + (s.alike.clamp(0.0, 100.0) - 60.0) as f32 * 0.004;
        Some(Eyes { pair, limit, least: least(s) })
    }
}

/// The networks, ready to work.
pub struct Open {
    /// One for each size of the photo: the engine that comes with Yaad has to
    /// begin anew when the size changes.
    find: [Net; 2],
    know: Net,
    kind: Kind,
}

/// The long side of the photo that faces are looked for in, and of a smaller
/// one: large faces are easier to see in that.
const SIDES: [u32; 2] = [1280, 640];
/// A face of fewer pixels says nothing about who it is.
const PIXELS: f32 = 20.0;

/// Finds faces, to hide them in a copy. It needs only the smaller network.
pub static BLUR: Set = Set {
    job: "blur",
    id: "@yunet",
    name: "YuNet",
    about: "Finds faces",
    terms: "From OpenCV on Hugging Face. MIT licence.",
    files: &[FINDER],
};

/// It looks closer than the one for People: a face it misses would be shown.
pub struct Spotter([Net; 3]);

impl Spotter {
    pub fn new(threads: usize) -> Result<Spotter, String> {
        let [finder] = BLUR.paths();
        let net = || Net::any_size(&finder, threads);
        Ok(Spotter([net()?, net()?, net()?]))
    }

    /// Where they are, as parts of the photo's sides.
    pub fn find(&mut self, photo: &Pixels) -> Result<Vec<[f64; 4]>, String> {
        let sizes = [2560, 1280, 640].map(|s| yaad_thumb::fit(photo.clone(), s));
        let mut nets = self.0.iter_mut();
        let faces = yaad_faces::find(&sizes.each_ref().map(picture), |shape, numbers| nets.next().ok_or("too many sizes")?.run(shape, numbers))?;
        let (w, h) = (f64::from(sizes[0].width()), f64::from(sizes[0].height()));
        let part = |v: f32, of: f64| f64::from(v) / of;
        Ok(faces.iter().map(|f| [part(f.x, w), part(f.y, h), part(f.width, w), part(f.height, h)]).collect())
    }
}

fn picture(i: &Pixels) -> Picture<'_> {
    Picture { rgb: i.as_raw(), width: i.width() as usize, height: i.height() as usize }
}

impl Open {
    pub fn new(pair: &Pair, threads: usize) -> Result<Open, String> {
        let [finder, knower] = pair.set.paths();
        let find = || Net::any_size(&finder, threads);
        Ok(Open { find: [find()?, find()?], know: Net::open(&knower, threads)?, kind: pair.kind })
    }

    /// The copy of a photo that `look` wants.
    pub fn copy(photo: &Path) -> Result<Pixels, String> {
        crate::photo::make(photo, SIDES[0])
    }

    pub fn look(&mut self, img: &Pixels) -> Result<Vec<Found>, String> {
        let small = yaad_thumb::fit(img.clone(), SIDES[1]);
        let whole = picture(img);
        let mut nets = self.find.iter_mut();
        let faces = yaad_faces::find(&[whole, picture(&small)], |shape, numbers| {
            nets.next().ok_or("too many sizes")?.run(shape, numbers)
        })?;
        let (w, h) = (f64::from(img.width()), f64::from(img.height()));
        let part = |v: f32, of: f64| f64::from(v) / of;
        let mut found = Vec::new();
        for f in faces.iter().filter(|f| f.width.min(f.height) >= PIXELS) {
            let cut = yaad_faces::cut(whole, &f.points);
            let out = self.know.run([1, 3, yaad_faces::CUT, yaad_faces::CUT], self.kind.numbers(&cut))?;
            found.push(Found {
                place: [part(f.x, w), part(f.y, h), part(f.width, w), part(f.height, h)],
                sure: f64::from(f.sure),
                numbers: yaad_faces::unit(out.into_iter().next().ok_or("The network said nothing.")?.1),
            });
        }
        Ok(found)
    }
}

/// Below this it may as well be a hand or an ear. In a test with 129
/// photos of crews, all the wrong groups were made of those.
const SURE: f64 = 0.85;

/// Goes up when `yaad_faces::group` gets better. Then all that Yaad guessed is
/// guessed again, once. What somebody said stays.
pub const WAY: u32 = 1;

/// Says which faces are of one person. `anew`: from the beginning, because
/// something else was chosen for it.
pub fn group(lib: &mut Library, eyes: &Eyes, anew: bool) -> Result<(), yaad_library::Error> {
    if anew {
        lib.doubt()?;
    }
    let (all, small): (Vec<_>, Vec<_>) = lib
        .likeness(eyes.pair.set.id)?
        .into_iter()
        .partition(|l| l.face.person.is_some() || (l.face.sure >= SURE && size(&l.face.place) >= eyes.least));
    let known: Vec<Known> = all
        .iter()
        .map(|l| Known {
            photo: l.face.photo,
            numbers: &l.numbers,
            person: l.face.person,
            said: l.said,
            not: &l.not,
            before: l.face.group.filter(|_| !anew),
        })
        .collect();
    let at = yaad_faces::group(&known, eyes.limit);
    let mut inside: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, g) in at.iter().enumerate() {
        inside.entry(*g).or_default().push(i);
    }
    let mut parts: Vec<_> = inside.into_iter().collect();
    parts.sort_unstable_by_key(|p| p.1[0]);
    let (mut groups, mut joined) = (Vec::new(), Vec::new());
    groups.extend(small.iter().filter(|l| l.face.group.is_some()).map(|l| (l.face.id, None)));
    let (mut names, mut used) = (HashMap::new(), HashSet::new());
    for (n, faces) in &parts {
        if let Some(p) = faces.iter().find_map(|f| known[*f].person) {
            joined.extend(faces.iter().filter(|f| known[**f].person.is_none()).map(|f| (all[*f].face.id, p)));
            continue;
        }
        // The number it had, so that the page that shows it stays.
        let old = faces.iter().filter_map(|f| known[*f].before);
        let name = old.chain(faces.iter().map(|f| all[*f].face.id)).find(|n| !used.contains(n));
        let Some(name) = name else { continue };
        used.insert(name);
        names.insert(*n, name);
        groups.extend(faces.iter().filter(|f| all[**f].face.group != Some(name)).map(|f| (all[*f].face.id, Some(name))));
    }
    let unsure = |n: usize, p: i64| at.iter().zip(&all).any(|(g, l)| *g == n && l.unsure.contains(&p));
    let asks: Vec<Ask> = yaad_faces::maybe(&known, &at, eyes.limit - 0.12)
        .into_iter()
        .filter(|(n, p, _)| !unsure(*n, *p))
        .filter_map(|(n, person, how)| Some(Ask { group: *names.get(&n)?, person, likeness: f64::from(how) }))
        .take(50)
        .collect();
    lib.set_groups(&groups, &joined, &asks)
}

/// Where a face is, written behind the name of its photo: the wall of photos
/// then shows it like any other picture.
pub fn face_of(path: &str, place: &[f64; 4]) -> String {
    let [x, y, w, h] = place;
    format!("{path}\0{x:.4} {y:.4} {w:.4} {h:.4}")
}

/// The photo and the place, if it's one from [`face_of`].
fn split(path: &Path) -> Option<(PathBuf, [f64; 4])> {
    let (path, spot) = path.to_str()?.split_once('\0')?;
    let mut n = spot.split(' ').map(|n| n.parse().ok());
    let mut next = || n.next().flatten();
    Some((path.into(), [next()?, next()?, next()?, next()?]))
}

/// A square around a face, if the path is of one.
pub fn square(path: &Path, size: u32) -> Option<Result<Pixels, String>> {
    let (photo, [x, y, w, h]) = split(path)?;
    let size = size.min(400);
    // Hair and chin belong to it.
    let room = 1.6;
    let whole = (f64::from(size) / (w.max(h).max(0.005) * room)).clamp(640.0, 4096.0);
    Some(crate::photo::make(&photo, whole as u32).map(|img| {
        let (iw, ih) = (f64::from(img.width()), f64::from(img.height()));
        let side = ((w * iw).max(h * ih) * room).min(iw).min(ih).max(1.0);
        let at = |middle: f64, of: f64| (middle * of - side / 2.0).clamp(0.0, of - side) as usize;
        let (left, top, side) = (at(x + w / 2.0, iw), at(y + h * 0.46, ih), side as usize);
        let line = img.width() as usize * 3;
        let rgb = img.as_raw().chunks_exact(line).skip(top).take(side).flat_map(|r| &r[left * 3..(left + side) * 3]).copied().collect();
        yaad_thumb::fit(Pixels::from_raw(side as u32, side as u32, rgb).expect("a square inside it"), size)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_is_cut_from_its_photo() {
        let d = tempfile::tempdir().unwrap();
        let photo = d.path().join("a b.jpg");
        let img = Pixels::from_fn(900, 600, |x, y| {
            let on = (600..700).contains(&x) && (100..200).contains(&y);
            yaad_thumb::Pixels::from_raw(1, 1, vec![if on { 250 } else { 10 }; 3]).unwrap()[(0, 0)]
        });
        yaad_thumb::save(&img, &photo).unwrap();
        let path = face_of(photo.to_str().unwrap(), &[600.0 / 900.0, 100.0 / 600.0, 100.0 / 900.0, 100.0 / 600.0]);
        let face = crate::photo::make(path.as_ref(), 512).unwrap();
        assert_eq!(face.width(), face.height());
        let m = face.width() / 2;
        assert!(face[(m, m)][0] > 200 && face[(2, 2)][0] < 60);
        assert!(square(&photo, 512).is_none());
    }

    #[test]
    fn a_person_grows_and_questions_are_asked_once() {
        let mut l = Library::in_memory().unwrap();
        let photo = |n: i64| yaad_library::New { path: format!("/{n}"), ..Default::default() };
        l.put(&(1..=5).map(photo).collect::<Vec<_>>()).unwrap();
        let near = |a: f32, big: f64| Found { place: [0.1, 0.1, big, big], sure: 0.9, numbers: vec![a.cos(), a.sin()] };
        for (id, a, big) in [(1, 0.0, 0.2), (2, 0.1, 0.2), (3, 1.15, 0.2), (4, 0.05, 0.01)] {
            l.set_faces(id, PAIRS[0].set.id, &[near(a, big)]).unwrap();
        }
        let eyes = Eyes { pair: &PAIRS[0], limit: 0.5, least: 0.04 };
        group(&mut l, &eyes, false).unwrap();
        let who = |l: &Library| l.faces().unwrap().iter().map(|f| (f.person, f.group)).collect::<Vec<_>>();
        assert_eq!(who(&l), [(None, Some(1)), (None, Some(1)), (None, Some(3)), (None, None)]);
        let p = l.name(&[1, 2], "Asha").unwrap();
        l.set_faces(5, PAIRS[0].set.id, &[near(0.02, 0.2)]).unwrap();
        group(&mut l, &eyes, false).unwrap();
        assert_eq!(who(&l)[4], (Some(p), None), "a new face joins by itself");
        assert_eq!(l.asks().unwrap().iter().map(|a| (a.group, a.person)).collect::<Vec<_>>(), [(3, p)]);
        // Looser, and back: only what somebody said stays.
        group(&mut l, &Eyes { limit: 0.2, ..eyes }, true).unwrap();
        assert_eq!(who(&l)[2], (Some(p), None));
        group(&mut l, &eyes, true).unwrap();
        assert_eq!((who(&l)[0].0, who(&l)[2].0, who(&l)[4].0), (Some(p), None, Some(p)));
        l.not(&[3], p, false).unwrap();
        group(&mut l, &eyes, true).unwrap();
        assert!(l.asks().unwrap().is_empty());
    }
}
