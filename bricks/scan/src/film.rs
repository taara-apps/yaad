//! What a video says about itself, without playing it: MP4, MOV and 3GP, which
//! phones and most cameras make. For the others, ask something that can play
//! them, and give its answer to [`found`].

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use jiff::{Timestamp, civil::DateTime, tz::TimeZone};

use crate::{Found, one_name, stamp};

pub const EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "3gp", "3g2", "webm", "mkv", "avi", "mts", "m2ts", "mpg", "mpeg", "wmv",
];

/// A Live Photo is a photo and a video with its name that is no longer than
/// this, in seconds.
pub const LIVE: f64 = 4.0;

pub fn is(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A video of which only the size and the length are known, upright.
pub fn found(path: &Path, width: u32, height: u32, seconds: f64) -> Result<Found, String> {
    all(path, Film { width, height, seconds, ..Film::default() })
}

#[derive(Debug, Default, PartialEq)]
struct Film {
    width: u32,
    height: u32,
    seconds: f64,
    /// As the clock on the wall said it.
    taken: Option<DateTime>,
    /// In Unix seconds, if only that is known.
    made: Option<i64>,
    place: Option<(f64, f64)>,
    make: String,
    model: String,
    quarters: u8,
}

/// How many quarter turns to the right its pictures need to stand upright.
/// Phones write them as the sensor sees them.
pub fn quarters(path: &Path) -> u8 {
    File::open(path).ok().and_then(|mut f| facts(&mut f)).map_or(0, |f| f.quarters)
}

pub(crate) fn read(path: &Path) -> Result<Found, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let film = facts(&mut f).ok_or("it says too little about itself")?;
    all(path, film)
}

fn all(path: &Path, f: Film) -> Result<Found, String> {
    let (size, modified) = stamp(path)?;
    if f.width == 0 || f.height == 0 {
        return Err("there is no picture in it".into());
    }
    let here = |s: i64| Timestamp::from_second(s).unwrap_or_default().to_zoned_datetime(TimeZone::system()).datetime();
    let inside = f.taken.or(f.made.map(here));
    Ok(Found {
        path: path.to_owned(),
        size,
        modified,
        dated: inside.is_some(),
        taken: inside.unwrap_or_else(|| here(modified)).strftime("%Y-%m-%d %H:%M:%S").to_string(),
        width: f.width,
        height: f.height,
        place: f.place,
        camera: one_name(&f.make, &f.model),
        exposure: String::new(),
        length: Some(f.seconds),
    })
}

/// The file is made of boxes with a size and a name, and boxes in boxes. The
/// one with the facts is `moov`; the pictures are not read.
fn facts(f: &mut (impl Read + Seek)) -> Option<Film> {
    let end = f.seek(SeekFrom::End(0)).ok()?;
    let mut at = 0;
    while at + 8 <= end {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut head = [0; 16];
        f.read_exact(&mut head[..8]).ok()?;
        let (mut size, mut start) = (u64::from(number(&head, 0)?), 8);
        if size == 1 {
            f.read_exact(&mut head[8..]).ok()?;
            (size, start) = (u64::from_be_bytes(head[8..].try_into().ok()?), 16);
        } else if size == 0 {
            size = end - at;
        }
        if &head[4..8] == b"moov" {
            let long = size.checked_sub(start).filter(|l| *l < 64 << 20 && at + size <= end)?;
            let mut moov = vec![0; long as usize];
            f.read_exact(&mut moov).ok()?;
            return read_moov(&moov);
        }
        at = at.checked_add(size.max(start))?;
    }
    None
}

fn read_moov(moov: &[u8]) -> Option<Film> {
    let mut film = Film::default();
    let head = inner(moov, b"mvhd")?;
    let wide = *head.first()? == 1;
    let big = |at: usize| Some(u64::from_be_bytes(head.get(at..at + 8)?.try_into().ok()?));
    let (made, scale, long) = if wide {
        (big(4)?, number(head, 20)?, big(24)?)
    } else {
        (number(head, 4)?.into(), number(head, 12)?, number(head, 16)?.into())
    };
    film.seconds = Some(long as f64 / f64::from(scale)).filter(|s| s.is_finite() && *s > 0.0 && *s < 1e6)?;
    // It counts from 1904. Cameras whose clock was never set say the first day
    // of that or of 1970.
    film.made = i64::try_from(made).ok().map(|m| m - 2_082_844_800).filter(|m| *m > 631_152_000);

    let track = boxes(moov).filter(|b| b.0 == b"trak").map(|b| b.1).find(|t| {
        inner(t, b"mdia").and_then(|m| inner(m, b"hdlr")).and_then(|h| h.get(8..12)) == Some(b"vide")
    })?;
    let t = inner(track, b"tkhd")?;
    let turn = if *t.first()? == 1 { 52 } else { 40 };
    let side = |at: usize| Some(number(t, turn + at)? >> 16);
    (film.width, film.height) = (side(36)?, side(40)?);
    // The matrix that turns it. Its first two numbers say where "right" goes.
    let way = |at: usize| Some((number(t, turn + at)? as i32).signum());
    film.quarters = match (way(0)?, way(4)?) {
        (0, 1) => 1,
        (-1, 0) => 2,
        (0, -1) => 3,
        _ => 0,
    };
    if film.quarters % 2 == 1 {
        std::mem::swap(&mut film.width, &mut film.height);
    }

    let spots = [Some(moov), inner(moov, b"udta")];
    for spot in spots.into_iter().flatten() {
        for (name, value) in said(spot) {
            let value = String::from_utf8_lossy(value).trim_matches(['\0', ' ']).to_owned();
            match name.as_str() {
                "com.apple.quicktime.creationdate" => film.taken = film.taken.or_else(|| wall(&value)),
                "com.apple.quicktime.location.ISO6709" | "xyz" => film.place = film.place.or_else(|| place(&value)),
                "com.apple.quicktime.make" | "com.android.manufacturer" | "mak" => film.make = value,
                "com.apple.quicktime.model" | "com.android.model" | "mod" => film.model = value,
                _ => {}
            }
        }
    }
    Some(film)
}

fn number(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn boxes(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = number(b, 0)? as usize;
        let size = if size == 0 { b.len() } else { size };
        let one = (b.get(4..8)?, b.get(8..size)?);
        b = &b[size..];
        Some(one)
    })
}

fn inner<'a>(b: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(b).find(|x| x.0 == name).map(|x| x.1)
}

/// Names and values, in the ways of Apple and of others.
fn said(b: &[u8]) -> Vec<(String, &[u8])> {
    let mut all = Vec::new();
    for (name, value) in boxes(b) {
        // "©xyz", with a length and a language before the value.
        if let [0xa9, rest @ ..] = name
            && let Some(v) = value.get(4..)
        {
            all.push((String::from_utf8_lossy(rest).into_owned(), v));
        }
    }
    let Some(meta) = inner(b, b"meta") else { return all };
    // Some have a version first.
    let meta = if meta.get(4..8) == Some(b"hdlr") { meta } else { meta.get(4..).unwrap_or_default() };
    let (Some(keys), Some(list)) = (inner(meta, b"keys"), inner(meta, b"ilst")) else { return all };
    let keys: Vec<String> = boxes(keys.get(8..).unwrap_or_default()).map(|k| String::from_utf8_lossy(k.1).into_owned()).collect();
    for (at, item) in boxes(list) {
        let key = number(at, 0).and_then(|n| keys.get((n as usize).checked_sub(1)?));
        if let (Some(key), Some(v)) = (key, inner(item, b"data").and_then(|d| d.get(8..))) {
            all.push((key.clone(), v));
        }
    }
    all
}

/// `2025-07-14T20:30:00+0530`: the clock there, not here.
fn wall(s: &str) -> Option<DateTime> {
    DateTime::strptime("%Y-%m-%dT%H:%M:%S", s.get(..19)?).ok()
}

/// `+28.6139+077.2090+216.000/`
fn place(s: &str) -> Option<(f64, f64)> {
    let mut parts = Vec::new();
    for (i, c) in s.char_indices() {
        match c {
            '+' | '-' => parts.push(i),
            '/' => break,
            _ => {}
        }
    }
    let part = |n: usize| {
        let to = parts.get(n + 1).copied().or_else(|| s.find('/')).unwrap_or(s.len());
        s.get(*parts.get(n)?..to)?.parse::<f64>().ok()
    };
    let (lat, lon) = (part(0)?, part(1)?);
    ((lat, lon) != (0.0, 0.0) && lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some((lat, lon))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(name: &[u8], parts: &[&[u8]]) -> Vec<u8> {
        let inside = parts.concat();
        [&(inside.len() as u32 + 8).to_be_bytes(), name, &inside].concat()
    }

    /// A video of 1920 × 1080 and 2.5 seconds, turned by a quarter or not.
    fn film(turned: bool, more: &[u8]) -> Vec<u8> {
        let n = |v: u32| v.to_be_bytes().to_vec();
        let mvhd = b(b"mvhd", &[&n(0), &n(3_835_349_400), &n(0), &n(600), &n(1500), &[0; 80]]);
        let matrix: Vec<u8> = if turned { [0, 1 << 16, 0, 0xffff_0000, 0, 0, 0, 0, 1 << 30] } else { [1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30] }
            .into_iter().flat_map(n).collect();
        let tkhd = b(b"tkhd", &[&[0; 40], &matrix, &n(1920 << 16), &n(1080 << 16)]);
        let track = |kind: &[u8], head: &[u8]| b(b"trak", &[head, &b(b"mdia", &[&b(b"hdlr", &[&[0; 8], kind, &[0; 12]])])]);
        let sound = track(b"soun", &b(b"tkhd", &[&[0; 84]]));
        let moov = b(b"moov", &[&mvhd, &sound, &track(b"vide", &tkhd), more]);
        // The pictures come first, as phones do it.
        [b(b"ftyp", &[b"qt  "]), b(b"mdat", &[&[7; 5000]]), moov].concat()
    }

    fn apple() -> Vec<u8> {
        let all = [
            ("com.apple.quicktime.creationdate", "2025-07-14T20:30:00+0530"),
            ("com.apple.quicktime.location.ISO6709", "+28.6139-077.2090+216.000/"),
            ("com.apple.quicktime.make", "Apple"),
            ("com.apple.quicktime.model", "iPhone 15"),
        ];
        let keys: Vec<u8> = all.iter().flat_map(|k| b(b"mdta", &[k.0.as_bytes()])).collect();
        let list: Vec<u8> = (1u32..).zip(all).flat_map(|(i, k)| b(&i.to_be_bytes(), &[&b(b"data", &[&[0; 8], k.1.as_bytes()])])).collect();
        b(b"meta", &[&b(b"hdlr", &[&[0; 25]]), &b(b"keys", &[&[0; 8], &keys]), &b(b"ilst", &[&list])])
    }

    fn of(bytes: Vec<u8>) -> Option<Film> {
        facts(&mut std::io::Cursor::new(bytes))
    }

    #[test]
    fn reads_what_phones_write() {
        let f = of(film(true, &apple())).unwrap();
        assert_eq!((f.width, f.height, f.seconds, f.quarters), (1080, 1920, 2.5, 1));
        assert_eq!(f.taken.unwrap().to_string(), "2025-07-14T20:30:00");
        assert_eq!((f.place, f.make.as_str(), f.model.as_str()), (Some((28.6139, -77.209)), "Apple", "iPhone 15"));
        let android = b(b"udta", &[&b(b"\xa9xyz", &[&[0, 18, 0x15, 0xc7], b"+52.3702+004.8952/"])]);
        let f = of(film(false, &android)).unwrap();
        assert_eq!((f.width, f.height, f.quarters, f.place), (1920, 1080, 0, Some((52.3702, 4.8952))));
        assert_eq!(f.made, Some(3_835_349_400 - 2_082_844_800));
    }

    #[test]
    fn broken_files_say_nothing() {
        let whole = film(false, &apple());
        for to in 0..whole.len() {
            let _ = of(whole[..to].to_vec());
        }
        assert_eq!(of(whole[..whole.len() - 1].to_vec()), None);
        let start = whole.len() - 1200;
        for at in start..whole.len() {
            let mut bad = whole.clone();
            bad[at] = 0xff;
            let _ = of(bad);
        }
        assert_eq!(of(b"\0\0\0\0junk".to_vec()), None);
        assert_eq!(place("+0.0+0.0/"), None);
        assert_eq!(place("+9000+1/"), None);
    }
}
