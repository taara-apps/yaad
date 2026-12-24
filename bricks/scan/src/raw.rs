//! RAW files. Each brand has its own kind, but nearly all of them hold
//! pictures that the camera made, as plain JPEG.

use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use exif::{Context, Exif, Reader, Tag};

use crate::Said;

pub const EXTENSIONS: &[&str] = &[
    "3fr", "arw", "cr2", "cr3", "crw", "dcr", "dng", "erf", "fff", "iiq", "kdc", "mef", "mos", "mrw", "nef", "nrw",
    "orf", "ori", "pef", "raf", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

/// Cameras write what they know, and mostly the pictures too, at the start.
const START: usize = 2 << 20;
/// A file can claim any size, and memory has an end.
const MOST: u64 = 300 << 20;
const PART: usize = 8 << 20;
/// The words before a picture: enough for the longest that cameras write.
const HEAD: usize = 256 << 10;

/// A picture inside a RAW file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inside {
    /// Where the JPEG begins in the file.
    pub from: u64,
    /// As stored, before it's turned.
    pub width: u32,
    pub height: u32,
    /// How it has to be turned: EXIF's number, 1 to 8.
    pub turn: u8,
}

impl Inside {
    pub fn long(&self) -> u32 {
        self.width.max(self.height)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Raw {
    /// Smallest first.
    pub pictures: Vec<Inside>,
    /// The photo's own size, upright.
    pub width: u32,
    pub height: u32,
}

impl Raw {
    /// Is a picture of the photo's shape? Some have black bars.
    pub fn whole(&self, p: &Inside) -> bool {
        let (w, h) = if p.turn >= 5 { (p.height, p.width) } else { (p.width, p.height) };
        let wide = f64::from(h) * f64::from(self.width) / f64::from(self.height.max(1));
        (f64::from(w) - wide).abs() <= 1.5 + f64::from(w) * 0.02
    }
}

pub fn is(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// What is inside. Some cameras put the largest picture at the end: `all`
/// reads the whole file to find it.
pub fn look(path: &Path, all: bool) -> Result<Raw, String> {
    look_and_read(path, all).map(|l| l.0)
}

pub(crate) fn look_and_read(path: &Path, all: bool) -> Result<(Raw, Said), String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut start = Vec::new();
    f.by_ref().take(START as u64).read_to_end(&mut start).map_err(|e| e.to_string())?;
    let mut found = pictures(&start, 0, START);
    let mut said = said(&start, &found);
    // The words are further on: rare, and worth a longer look.
    let tiff = start.starts_with(b"II") || start.starts_with(b"MM");
    if tiff && start.len() == START && said.get(Tag::DateTimeOriginal).is_none() {
        let mut whole = start.clone();
        f.by_ref().take(MOST).read_to_end(&mut whole).map_err(|e| e.to_string())?;
        said.all.splice(..0, tiff_said(whole));
    }
    if all || found.is_empty() {
        found = everywhere(&mut f)?;
    }
    let turn = said.uint(Tag::Orientation).and_then(|t| u8::try_from(t).ok()).filter(|t| (1..=8).contains(t)).unwrap_or(1);
    for p in &mut found {
        // An editor may have turned the picture, and left the word alone.
        p.turn = if turn >= 5 && p.height > p.width { 1 } else { turn };
    }
    found.sort_by_key(|p| (p.long(), p.from));
    let (width, height) = size(&said, sensor(&said, &start), found.last(), turn).ok_or("no picture in it")?;
    Ok((Raw { pictures: found, width, height }, said))
}

/// The size that the camera names, unless the largest picture has more to
/// say: that one can be cut or turned later.
fn size(said: &Said, sensor: Option<(u32, u32)>, largest: Option<&Inside>, turn: u8) -> Option<(u32, u32)> {
    let pair = |w, h| Some((said.uint(w)?, said.uint(h)?)).filter(|(w, h): &(u32, u32)| *w.min(h) >= 200);
    // Some name the size of the picture inside: the larger one is meant.
    let named = [pair(Tag::PixelXDimension, Tag::PixelYDimension), pair(Tag::ImageWidth, Tag::ImageLength), sensor]
        .into_iter()
        .flatten()
        .reduce(|a, b| if f64::from(b.0) > f64::from(a.0) * 1.1 { b } else { a });
    let up = |(w, h): (u32, u32), turn: u8| if turn >= 5 { (h, w) } else { (w, h) };
    match (named.map(|n| up(n, turn)), largest) {
        (Some(n), Some(p)) => {
            let (w, h) = up((p.width, p.height), p.turn);
            let shape = |(w, h): (u32, u32)| f64::from(w) / f64::from(h.max(1));
            let same = (shape(n) / shape((w, h)) - 1.0).abs() < 0.02;
            let small = f64::from(p.long()) < f64::from(n.0.max(n.1)) * 0.95;
            Some(if small && (same || p.long() <= 800) { n } else { (w, h) })
        }
        (Some(n), None) => Some(n),
        (None, p) => p.map(|p| up((p.width, p.height), p.turn)),
    }
}

/// Where some brands keep the size of the sensor.
fn sensor(said: &Said, b: &[u8]) -> Option<(u32, u32)> {
    let big = |at: usize, n: usize| Some(b.get(at..at.checked_add(n)?)?.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)));
    let tag = |n| Tag(Context::Tiff, n);
    if b.starts_with(b"FUJIFILM") {
        let mut at = big(92, 4)? as usize;
        let many = big(at, 4)?;
        at += 4;
        for _ in 0..many.min(99) {
            let (name, long) = (big(at, 2)?, big(at + 2, 2)? as usize);
            if name == 0x111 {
                return Some((big(at + 6, 2)?, big(at + 4, 2)?));
            }
            at += 4 + long;
        }
        return None;
    }
    if b.starts_with(b"IIU") {
        let edge = |n| said.uint(tag(n));
        return Some((edge(7)?.checked_sub(edge(5)?)?, edge(6)?.checked_sub(edge(4)?)?));
    }
    // A list of its own for each picture, the sensor's among them.
    let little = b.starts_with(b"II");
    let number = |at: usize, n: usize| {
        let v = big(at, n)?;
        Some(if little { v.swap_bytes() >> (32 - 8 * n as u32) } else { v })
    };
    let lists = said.get(tag(0x14a))?;
    (0..9)
        .map_while(|i| lists.get_uint(i))
        .filter_map(|at| {
            let at = at as usize;
            let side = |name| {
                let one = (0..number(at, 2)? as usize).map(|i| at + 2 + i * 12).find(|e| number(*e, 2) == Some(name))?;
                // A short number stands at the front of its place.
                number(one + 8, if number(one + 2, 2)? == 3 { 2 } else { 4 })
            };
            Some((side(0x100)?, side(0x101)?))
        })
        .max()
}

fn everywhere(f: &mut File) -> Result<Vec<Inside>, String> {
    let (mut found, mut from) = (Vec::new(), 0u64);
    let mut part = Vec::with_capacity(PART + HEAD);
    loop {
        part.clear();
        f.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
        f.by_ref().take((PART + HEAD) as u64).read_to_end(&mut part).map_err(|e| e.to_string())?;
        found.extend(pictures(&part, from, PART));
        if part.len() <= PART {
            return Ok(found);
        }
        from += PART as u64;
    }
}

/// The pictures that begin in the first `most` bytes. `from` is where the
/// bytes are in the file.
fn pictures(bytes: &[u8], from: u64, most: usize) -> Vec<Inside> {
    let (mut found, mut at) = (Vec::new(), 0);
    while let Some(next) = bytes.get(at..).and_then(|b| b.iter().position(|b| *b == 0xff)) {
        at += next;
        if at >= most {
            break;
        }
        if bytes[at..].starts_with(&[0xff, 0xd8, 0xff])
            && let Some((width, height)) = jpeg(&bytes[at..])
        {
            found.push(Inside { from: from + at as u64, width, height, turn: 1 });
        }
        at += 1;
    }
    found
}

/// The size of the JPEG that begins here. None if it isn't one that any
/// program can show: the sensor's own numbers can be a kind of JPEG, too.
fn jpeg(b: &[u8]) -> Option<(u32, u32)> {
    let (mut at, mut size) = (2, None);
    loop {
        if *b.get(at)? != 0xff {
            return None;
        }
        let mark = *b.get(at + 1)?;
        if mark == 0xff {
            at += 1;
            continue;
        }
        let two = |i: usize| Some(u32::from(*b.get(at + i)?) << 8 | u32::from(*b.get(at + i + 1)?));
        match mark {
            0xc0..=0xc2 if *b.get(at + 4)? == 8 && *b.get(at + 9)? == 3 => size = Some((two(7)?, two(5)?)),
            // The beginning of the pixels.
            0xda => return size.filter(|(w, h): &(u32, u32)| *w.min(h) >= 64),
            0xc4 | 0xdb | 0xdd | 0xe0..=0xef | 0xfe => {}
            _ => return None,
        }
        at += 2 + two(2)?.max(2) as usize;
    }
}

/// Most kinds are a TIFF in disguise.
fn tiff_said(mut data: Vec<u8>) -> Option<Exif> {
    if data.len() > 8 {
        // Olympus and Panasonic changed the number that says "TIFF".
        let tiff = if data[0] == b'I' { [42, 0] } else { [0, 42] };
        data[2..4].copy_from_slice(&tiff);
    }
    Reader::new().continue_on_error(true).read_raw(data).or_else(|e| e.distill_partial_result(|_| {})).ok()
}

/// Date, place and camera.
fn said(start: &[u8], found: &[Inside]) -> Said {
    let mut said = Said::default();
    if start.get(4..12) == Some(b"ftypcrx ") {
        // Canon: a box for each kind of fact.
        said.apart = true;
        for name in [b"CMT1", b"CMT2", b"CMT4"] {
            let Some(at) = start.windows(4).position(|w| w == name).filter(|at| *at >= 4) else { continue };
            let long = u32::from_be_bytes(start[at - 4..at].try_into().expect("four bytes")) as usize;
            said.all.extend(start.get(at + 4..(at - 4).saturating_add(long)).and_then(|b| tiff_said(b.to_vec())));
        }
    } else if start.starts_with(b"II") || start.starts_with(b"MM") {
        said.all.extend(tiff_said(start.to_vec()));
    }
    // The pictures can have words of their own.
    for p in found.iter().rev() {
        let Some(b) = start.get(p.from as usize..) else { continue };
        let words = Reader::new()
            .continue_on_error(true)
            .read_from_container(&mut Cursor::new(b))
            .or_else(|e| e.distill_partial_result(|_| {}));
        said.all.extend(words.ok());
    }
    said
}
