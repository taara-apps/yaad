//! Finds photos in folders and reads what the files say about themselves:
//! size, date, place and camera. It changes nothing and remembers nothing.

pub mod film;
pub mod raw;

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use exif::{Context, In, Tag, Value};
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};

/// The kinds of file Yaad can show, and those in [`raw`].
pub const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "tif", "tiff", "bmp", "avif",
    #[cfg(feature = "heic")] "heic",
    #[cfg(feature = "heic")] "heif",
    #[cfg(feature = "heic")] "hif",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    pub size: u64,
    /// When the file last changed, in Unix seconds.
    pub modified: i64,
    /// `2026-07-18 20:31:05`, as the camera's clock said it.
    pub taken: String,
    /// False when there was no date inside, and `taken` is the file's.
    pub dated: bool,
    /// As seen, after turning the photo upright.
    pub width: u32,
    pub height: u32,
    /// Degrees north and east.
    pub place: Option<(f64, f64)>,
    pub camera: String,
    /// `f/2.8, 1/60 s, ISO 200`
    pub exposure: String,
    /// Seconds, for a video.
    pub length: Option<f64>,
}

pub fn is_photo(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
        || raw::is(path)
        || film::is(path)
}

/// A camera can write a RAW and a JPEG of one shot, and people save a PNG
/// next to it: the same name in the same folder. A Live Photo has a short video.
/// For each shot with a RAW or such a video and something else, where its
/// files are in the list, the best to show first. With each file goes its
/// length, if it's a video.
pub fn shots(files: &[(&str, Option<f64>)]) -> Vec<Vec<usize>> {
    let name = |p: &str| {
        let p = Path::new(p);
        Some((p.parent()?.to_owned(), p.file_stem()?.to_string_lossy().to_lowercase()))
    };
    let short = |long: Option<f64>| long.is_some_and(|l| l <= film::LIVE);
    let mut all: HashMap<_, Vec<(usize, usize)>> =
        files.iter().filter(|(p, long)| short(*long) || raw::is(Path::new(p))).filter_map(|f| Some((name(f.0)?, Vec::new()))).collect();
    if all.is_empty() {
        return Vec::new();
    }
    for (i, (p, long)) in files.iter().enumerate() {
        if long.is_some() && !short(*long) {
            continue;
        }
        let Some(files) = name(p).and_then(|n| all.get_mut(&n)) else { continue };
        let kind = Path::new(p).extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let first = ["jpg", "jpeg", "heic", "heif", "hif", "avif", "png"].iter().position(|k| *k == kind);
        let place = if long.is_some() { 10 } else if raw::is(Path::new(p)) { 9 } else { first.unwrap_or(8) };
        files.push((place, i));
    }
    let mut shots: Vec<Vec<usize>> = all
        .into_values()
        // Two videos with one name are two videos.
        .filter(|files| files.len() > 1 && files.iter().any(|f| f.0 < 10))
        .map(|mut files| {
            files.sort_unstable();
            files.into_iter().map(|f| f.1).collect()
        })
        .collect();
    shots.sort_unstable();
    shots
}

/// What a file says about its photo, in one place or in several.
#[derive(Default)]
pub(crate) struct Said {
    all: Vec<exif::Exif>,
    apart: bool,
}

impl Said {
    fn get(&self, tag: Tag) -> Option<&Value> {
        // Canon has the lists apart, and doesn't say which is which. Others put
        // the camera's facts in the first list.
        let anywhere = self.apart || tag.context() == Context::Exif;
        let bare = Tag(Context::Tiff, tag.number());
        self.all.iter().find_map(|x| x.get_field(tag, In::PRIMARY).or_else(|| x.get_field(bare, In::PRIMARY).filter(|_| anywhere))).map(|f| &f.value)
    }

    pub(crate) fn uint(&self, tag: Tag) -> Option<u32> {
        self.get(tag)?.get_uint(0)
    }
}

/// Every photo under a folder, and what couldn't be read, if anything. Hidden
/// files and folders are left alone, and links are not followed. When there
/// was trouble (a locked folder, a drive that isn't there), a photo that is
/// not in the list may still exist.
pub fn walk(root: &Path) -> (Vec<PathBuf>, Option<String>) {
    let (mut found, mut trouble) = (Vec::new(), None);
    let hidden = |e: &walkdir::DirEntry| {
        e.depth() > 0 && e.file_name().to_string_lossy().starts_with('.')
    };
    for entry in walkdir::WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| !hidden(e))
    {
        match entry {
            Ok(e) if e.file_type().is_file() && is_photo(e.path()) => found.push(e.into_path()),
            Ok(_) => {}
            Err(e) => trouble = Some(e.to_string()),
        }
    }
    (found, trouble)
}

/// A file's size and time of change: enough to tell whether it is new.
pub fn stamp(path: &Path) -> Result<(u64, i64), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    Ok((meta.len(), modified))
}

pub fn read(path: &Path) -> Result<Found, String> {
    // One broken file must not stop the search for the others.
    std::panic::catch_unwind(|| read_it(path)).unwrap_or_else(|_| Err("the file is broken".into()))
}

fn read_it(path: &Path) -> Result<Found, String> {
    if film::is(path) {
        return film::read(path);
    }
    let (size, modified) = stamp(path)?;
    let (mut width, mut height, upright, said);
    if raw::is(path) {
        let (r, s) = raw::look_and_read(path, false)?;
        (width, height, upright, said) = (r.width, r.height, true, s);
    } else {
        (width, height, upright) = self::size(path)?;
        said = Said { all: inside(path).into_iter().collect(), apart: false };
    }
    if width == 0 || height == 0 {
        return Err("the picture is empty".into());
    }
    let orientation = said.uint(Tag::Orientation).unwrap_or(1);
    // HEIF has its own word for this.
    if (5..=8).contains(&orientation) && !upright {
        std::mem::swap(&mut width, &mut height);
    }
    let clock = [Tag::DateTimeOriginal, Tag::DateTimeDigitized].into_iter().find_map(|t| date(&text(&said, t)?));
    let dated = clock.is_some();
    let taken = clock.unwrap_or_else(|| {
        Timestamp::from_second(modified).unwrap_or_default().to_zoned_datetime(TimeZone::system()).datetime()
    });
    Ok(Found {
        path: path.to_owned(),
        size,
        modified,
        taken: taken.strftime("%Y-%m-%d %H:%M:%S").to_string(),
        dated,
        width,
        height,
        place: place(&said),
        camera: camera(&said),
        exposure: exposure(&said),
        length: None,
    })
}

/// No EXIF is normal (screenshots, downloads), and so is EXIF with mistakes
/// in it, which editors leave behind: what can be read counts.
fn inside(path: &Path) -> Option<exif::Exif> {
    exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut BufReader::new(File::open(path).ok()?))
        .or_else(|e| e.distill_partial_result(|_| {}))
        .ok()
}

/// The very small copy that most cameras put in a photo.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub jpeg: Vec<u8>,
    /// How it has to be turned: EXIF's number, 1 to 8.
    pub turn: u8,
    /// Width divided by height of the whole photo, once upright.
    pub shape: f64,
}

/// Found without decoding the photo.
pub fn preview(path: &Path) -> Option<Preview> {
    std::panic::catch_unwind(|| {
        if raw::is(path) {
            return raw_preview(path);
        }
        let x = inside(path)?;
        let number = |tag| Some(x.get_field(tag, In::THUMBNAIL)?.value.get_uint(0)? as usize);
        let from = number(Tag::JPEGInterchangeFormat)?;
        let jpeg = x.buf().get(from..from.checked_add(number(Tag::JPEGInterchangeFormatLength)?)?)?;
        let turn = x.get_field(Tag::Orientation, In::PRIMARY).and_then(|f| f.value.get_uint(0)).and_then(|t| t.try_into().ok()).unwrap_or(1);
        let (w, h, upright) = size(path).ok()?;
        let shape = f64::from(w) / f64::from(h.max(1));
        let shape = if turn >= 5 && !upright { 1.0 / shape } else { shape };
        jpeg.starts_with(&[0xff, 0xd8]).then(|| Preview { jpeg: jpeg.to_vec(), turn, shape })
    })
    .ok()?
}

fn raw_preview(path: &Path) -> Option<Preview> {
    let r = raw::look(path, false).ok()?;
    let p = r.pictures.iter().find(|p| p.long() >= 120 && r.whole(p) && p.long() < 2000)?;
    let mut f = File::open(path).ok()?;
    f.seek(SeekFrom::Start(p.from)).ok()?;
    // More than it takes. A JPEG says itself where it ends.
    let mut jpeg = Vec::new();
    f.take(u64::from(p.width) * u64::from(p.height) + (64 << 10)).read_to_end(&mut jpeg).ok()?;
    Some(Preview { jpeg, turn: p.turn, shape: f64::from(r.width) / f64::from(r.height) })
}

fn heif(path: &Path) -> bool {
    let mut start = [0; 8];
    File::open(path).and_then(|mut f| f.read_exact(&mut start)).is_ok() && start[4..] == *b"ftyp"
}

/// Width and height of the file's picture, and if it's upright already.
fn size(path: &Path) -> Result<(u32, u32, bool), String> {
    if heif(path) {
        // The pixels are most of the file, and are not read.
        let file = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
        let info = heifer::read_info_reader(file).map_err(|e| e.to_string())?;
        return if info.has_primary_image { Ok((info.width, info.height, true)) } else { Err("a film, not a photo".into()) };
    }
    let s = imagesize::size(path).map_err(|e| e.to_string())?;
    Ok((s.width as u32, s.height as u32, false))
}

fn date(s: &str) -> Option<DateTime> {
    // Cameras whose clock was never set write zeros or blanks.
    DateTime::strptime("%Y:%m:%d %H:%M:%S", s.trim()).ok()
}

fn text(x: &Said, tag: Tag) -> Option<String> {
    match x.get(tag)? {
        Value::Ascii(parts) => {
            let s = String::from_utf8_lossy(parts.first()?);
            let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace());
            (!s.is_empty()).then(|| s.to_owned())
        }
        _ => None,
    }
}

fn rational(x: &Said, tag: Tag) -> Option<f64> {
    match x.get(tag)? {
        Value::Rational(v) => v.first().map(|r| r.to_f64()).filter(|v| v.is_finite()),
        _ => None,
    }
}

fn place(x: &Said) -> Option<(f64, f64)> {
    let axis = |tag, side, minus: char, max: f64| {
        let Value::Rational(v) = x.get(tag)? else {
            return None;
        };
        let at = |i: usize| v.get(i).map_or(0.0, |r| r.to_f64());
        let mut degrees = at(0) + at(1) / 60.0 + at(2) / 3600.0;
        if text(x, side)?.to_uppercase().starts_with(minus) {
            degrees = -degrees;
        }
        (degrees.is_finite() && degrees.abs() <= max).then_some(degrees)
    };
    let lat = axis(Tag::GPSLatitude, Tag::GPSLatitudeRef, 'S', 90.0)?;
    let lon = axis(Tag::GPSLongitude, Tag::GPSLongitudeRef, 'W', 180.0)?;
    // 0, 0 is what phones write when they don't know.
    (lat != 0.0 || lon != 0.0).then_some((lat, lon))
}

fn camera(x: &Said) -> String {
    one_name(&text(x, Tag::Make).unwrap_or_default(), &text(x, Tag::Model).unwrap_or_default())
}

fn one_name(make: &str, model: &str) -> String {
    // "Canon" + "Canon EOS R8" is one Canon too many.
    let brand = make.split_whitespace().next().unwrap_or_default();
    if model.to_lowercase().starts_with(&brand.to_lowercase()) {
        model.to_owned()
    } else {
        format!("{make} {model}").trim().to_owned()
    }
}

fn exposure(x: &Said) -> String {
    let mut parts = Vec::new();
    if let Some(f) = rational(x, Tag::FNumber).filter(|f| *f > 0.0) {
        parts.push(format!("f/{}", (f * 10.0).round() / 10.0));
    }
    if let Some(t) = rational(x, Tag::ExposureTime).filter(|t| *t > 0.0) {
        parts.push(if t < 0.5 {
            format!("1/{} s", (1.0 / t).round())
        } else {
            format!("{} s", (t * 10.0).round() / 10.0)
        });
    }
    if let Some(iso) = x.uint(Tag::PhotographicSensitivity).filter(|i| *i > 0) {
        parts.push(format!("ISO {iso}"));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use exif::{Field, experimental::Writer};

    use super::*;

    /// The smallest PNG header that says how big the picture is.
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(w.to_be_bytes());
        b.extend(h.to_be_bytes());
        b.extend([8, 2, 0, 0, 0, 0, 0, 0, 0]);
        b
    }

    #[test]
    fn walks_past_hidden_and_other_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("trip")).unwrap();
        std::fs::create_dir_all(d.path().join(".cache")).unwrap();
        for f in ["a.JPG", "trip/b.png", ".cache/c.png", "notes.txt", ".d.png"] {
            std::fs::write(d.path().join(f), b"x").unwrap();
        }
        let (found, trouble) = walk(d.path());
        assert!(trouble.is_none());
        let names: Vec<_> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.JPG", "b.png"]);
    }

    #[test]
    fn puts_the_files_of_a_shot_together() {
        let paths = ["/a/1.NEF", "/a/1.png", "/a/1.jpg", "/b/1.jpg", "/a/2.jpg", "/a/2.png", "/a/3.dng", "/b/IMG_4.CR3", "/b/img_4.HEIC"];
        let files = paths.map(|p| (p, None));
        assert_eq!(shots(&files), [vec![2, 1, 0], vec![8, 7]]);
        assert!(shots(&files[1..7]).is_empty(), "without a RAW, names mean nothing");
    }

    #[test]
    fn a_live_photo_has_its_video() {
        let files = [
            ("/a/IMG_1.MOV", Some(2.8)), ("/a/IMG_1.HEIC", None), ("/a/IMG_2.JPG", None), ("/a/IMG_2.MOV", Some(30.0)),
            ("/a/c.mov", Some(2.0)), ("/a/c.mp4", Some(2.0)),
        ];
        assert_eq!(shots(&files), [vec![1, 0]]);
    }

    #[test]
    fn reads_a_raw_file_by_the_picture_inside() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("DSC_1.NEF");
        let mut inside = jpeg(false);
        inside.truncate(inside.len() - 15);
        inside.extend([0xff, 0xc0, 0, 17, 8, 0, 200, 1, 44, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0, 0xff, 0xda, 0, 2]);
        // At the start, or far into the file, where a few cameras put it.
        for at in [64, 3 << 20] {
            let mut b = vec![0; at];
            b.extend(&inside);
            b.extend([0; 5000]);
            std::fs::write(&p, &b).unwrap();
            let raw = raw::look(&p, true).unwrap();
            assert_eq!((raw.pictures.len(), raw.pictures[0].from), (1, at as u64));
            if at > 64 {
                continue;
            }
            assert_eq!((raw.width, raw.height, raw.pictures[0].turn), (200, 300, 6), "upright");
            assert!(raw.whole(&raw.pictures[0]));
            let bars = raw::Inside { width: 300, height: 300, ..raw.pictures[0] };
            assert!(!raw.whole(&bars), "not with black bars");
            assert_eq!(read(&p).unwrap().taken, "2025-07-18 20:31:05");
        }
        for nonsense in [&b""[..], b"II*\0\xff\xff\xff\xff", &[0xff; 9000], b"FUJIFILMCCD-RAW "] {
            std::fs::write(&p, nonsense).unwrap();
            assert!(read(&p).is_err());
        }
    }

    #[test]
    fn a_missing_folder_is_trouble_not_an_empty_library() {
        assert!(walk(Path::new("/nowhere/at/all")).1.is_some());
    }

    #[test]
    fn reads_a_picture_without_exif() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("shot.png");
        std::fs::write(&p, png(640, 480)).unwrap();
        let f = read(&p).unwrap();
        assert_eq!((f.width, f.height, f.dated), (640, 480, false));
        assert_eq!(f.taken.len(), 19);
        std::fs::write(&p, b"not a picture").unwrap();
        assert!(read(&p).is_err());
    }

    /// A JPEG of 30 × 20 with a turned camera's EXIF, and no picture.
    fn jpeg(damage: bool) -> Vec<u8> {
        use exif::Rational;
        let ascii = |s: &str| Value::Ascii(vec![s.as_bytes().to_vec()]);
        let r = |v: &[(u32, u32)]| {
            Value::Rational(v.iter().map(|&(num, denom)| Rational { num, denom }).collect())
        };
        let fields: Vec<Field> = [
            (Tag::Make, ascii("Canon")),
            (Tag::Model, ascii("Canon EOS R8")),
            (Tag::Orientation, Value::Short(vec![6])),
            (Tag::DateTimeOriginal, ascii("2025:07:18 20:31:05")),
            (Tag::FNumber, r(&[(28, 10)])),
            (Tag::ExposureTime, r(&[(1, 250)])),
            (Tag::PhotographicSensitivity, Value::Short(vec![200])),
            (Tag::GPSLatitudeRef, ascii("N")),
            (Tag::GPSLatitude, r(&[(45, 1), (30, 1), (0, 1)])),
            (Tag::GPSLongitudeRef, ascii("W")),
            (Tag::GPSLongitude, r(&[(75, 1), (42, 1), (0, 1)])),
        ]
        .into_iter()
        .map(|(tag, value)| Field { tag, ifd_num: In::PRIMARY, value })
        .collect();
        let mut w = Writer::new();
        fields.iter().for_each(|f| w.push_field(f));
        let mut tiff = std::io::Cursor::new(Vec::new());
        w.write(&mut tiff, false).unwrap();
        let mut tiff = tiff.into_inner();
        if damage {
            // "There is another picture", past the end of the file.
            let first = u32::from_be_bytes(tiff[4..8].try_into().unwrap()) as usize;
            let count = u16::from_be_bytes(tiff[first..first + 2].try_into().unwrap()) as usize;
            let next = first + 2 + 12 * count;
            tiff[next..next + 4].copy_from_slice(&[0, 1, 0, 0]);
        }
        wrap(tiff)
    }

    fn wrap(tiff: Vec<u8>) -> Vec<u8> {
        let mut b = vec![0xff, 0xd8, 0xff, 0xe1];
        b.extend((tiff.len() as u16 + 8).to_be_bytes());
        b.extend(b"Exif\0\0");
        b.extend(tiff);
        b.extend([0xff, 0xc0, 0, 11, 8, 0, 20, 0, 30, 1, 1, 0x11, 0, 0xff, 0xd9]);
        b
    }

    #[test]
    fn reads_what_the_camera_wrote() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        for damage in [false, true] {
            std::fs::write(&p, jpeg(damage)).unwrap();
            let f = read(&p).unwrap();
            assert_eq!((f.taken.as_str(), f.dated), ("2025-07-18 20:31:05", true));
            assert_eq!((f.width, f.height), (20, 30));
            assert_eq!(f.camera, "Canon EOS R8");
            assert_eq!(f.exposure, "f/2.8, 1/250 s, ISO 200");
            let (lat, lon) = f.place.unwrap();
            assert!((lat - 45.5).abs() < 1e-9 && (lon + 75.7).abs() < 1e-9);
        }
    }

    #[test]
    fn finds_the_small_copy_in_a_photo() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        std::fs::write(&p, jpeg(false)).unwrap();
        assert!(preview(&p).is_none());
        let mut w = Writer::new();
        let turn = Field { tag: Tag::Orientation, ifd_num: In::PRIMARY, value: Value::Short(vec![6]) };
        w.push_field(&turn);
        let small = [0xff, 0xd8, 1, 2, 3, 0xff, 0xd9];
        w.set_jpeg(&small, In::THUMBNAIL);
        let mut tiff = std::io::Cursor::new(Vec::new());
        w.write(&mut tiff, false).unwrap();
        std::fs::write(&p, wrap(tiff.into_inner())).unwrap();
        // The whole photo is 30 × 20.
        assert_eq!(preview(&p), Some(Preview { jpeg: small.to_vec(), turn: 6, shape: 20.0 / 30.0 }));
    }

    #[test]
    #[cfg(feature = "heic")]
    fn a_heic_photo_is_measured_upright() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("IMG_1.HEIC");
        std::fs::write(&p, include_bytes!("../test/turned.heic")).unwrap();
        assert!(is_photo(&p));
        let f = read(&p).unwrap();
        assert_eq!((f.width, f.height), (120, 160), "turned once, not twice");
        assert_eq!((f.taken.as_str(), f.dated), ("2025-07-18 20:31:05", true));
        // The size doesn't need the pixels.
        assert_eq!(size(&p), Ok((120, 160, true)));
        std::fs::write(&p, &include_bytes!("../test/turned.heic")[..200]).unwrap();
        assert!(read(&p).is_err());
    }

    #[test]
    fn an_avif_photo_has_its_date() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.avif");
        std::fs::write(&p, include_bytes!("../test/turned.avif")).unwrap();
        let f = read(&p).unwrap();
        assert_eq!((f.width, f.height, f.taken.as_str(), f.dated), (120, 160, "2025-07-18 20:31:05", true));
    }

    #[test]
    fn unset_clocks_are_no_date() {
        assert!(date("0000:00:00 00:00:00").is_none());
        assert!(date("2026:07:18 20:31:05").is_some());
    }
}
