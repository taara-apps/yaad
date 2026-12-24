//! What a photo says about itself, for a copy of it: when and with what it was
//! taken, and where, unless nobody should know. Only what is listed here goes
//! into the copy. A camera writes more than people expect: its serial number,
//! small copies of the photo from before a crop, notes of its own.

use std::io::{BufReader, Cursor};
use std::path::Path;

use exif::experimental::Writer;
use exif::{Context, Exif, Field, In, Tag, Value};

/// The camera, the owner's own words, dates, and the settings of the shot.
const KEEP: [u16; 25] = [
    0x010e, 0x010f, 0x0110, 0x013b, 0x8298, 0x0132, 0x9003, 0x9004, 0x9010, 0x9011, 0x9012, 0x9290, 0x9291, 0x829a, 0x829d,
    0x8822, 0x8827, 0x9204, 0x9207, 0x9209, 0x920a, 0xa405, 0xa432, 0xa433, 0xa434,
];

/// Bytes of a new JPEG, with what `original` says. Its pixels are upright
/// already. A person may know better when and where it was taken: `taken` is
/// like `2026-07-18 09:30:00`, and `place` is latitude and longitude.
pub fn dress(jpeg: Vec<u8>, original: &Path, taken: &str, place: Option<(f64, f64)>) -> Vec<u8> {
    let field = |tag, value| Field { tag, ifd_num: In::PRIMARY, value };
    let word = |tag, text: &str| field(tag, Value::Ascii(vec![text.into()]));
    let mut more = vec![field(Tag::Orientation, Value::Short(vec![1]))];
    if let Some((day, time)) = taken.split_once(' ').filter(|_| taken.is_ascii() && taken.len() == 19) {
        more.push(word(Tag::DateTimeOriginal, &format!("{} {time}", day.replace('-', ":"))));
    }
    if let Some((lat, lon)) = place {
        // Degrees, minutes and seconds, to a few centimetres.
        let parts = |v: f64| {
            let all = (v.abs() * 3_600_000.0).round() as u32;
            let of = |num, denom| exif::Rational { num, denom };
            Value::Rational(vec![of(all / 3_600_000, 1), of(all / 60_000 % 60, 1), of(all % 60_000, 1000)])
        };
        more.extend([
            field(Tag::GPSVersionID, Value::Byte(vec![2, 3, 0, 0])),
            word(Tag::GPSLatitudeRef, if lat < 0.0 { "S" } else { "N" }),
            field(Tag::GPSLatitude, parts(lat)),
            word(Tag::GPSLongitudeRef, if lon < 0.0 { "W" } else { "E" }),
            field(Tag::GPSLongitude, parts(lon)),
        ]);
    }
    put(&jpeg, read(original).as_ref(), &more, false).unwrap_or(jpeg)
}

/// The bytes of a JPEG file without the place, and the picture as it was.
/// `None` when it isn't a JPEG that can be taken apart.
pub fn without_place(file: &Path) -> Option<Vec<u8>> {
    let jpeg = std::fs::read(file).ok()?;
    put(&jpeg, read(file).as_ref(), &[], true)
}

fn read(file: &Path) -> Option<Exif> {
    let mut from = BufReader::new(std::fs::File::open(file).ok()?);
    let read = exif::Reader::new().continue_on_error(true).read_from_container(&mut from);
    read.or_else(|e| e.distill_partial_result(|_| {})).ok()
}

/// The JPEG with only the chosen words in it, and `more`. `turned`: its pixels
/// lie as the original's do.
fn put(jpeg: &[u8], said: Option<&Exif>, more: &[Field], turned: bool) -> Option<Vec<u8>> {
    let ours = |f: &&Field| match f.tag.context() {
        Context::Tiff | Context::Exif => KEEP.contains(&f.tag.number()) || turned && f.tag == Tag::Orientation,
        _ => false,
    };
    let old = said.into_iter().flat_map(Exif::fields).filter(|f| f.ifd_num == In::PRIMARY && !more.iter().any(|m| m.tag == f.tag));
    let fields: Vec<&Field> = old.filter(ours).chain(more).collect();
    let mut writer = Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut words = Cursor::new(Vec::new());
    let little = said.is_none_or(Exif::little_endian);
    let fine = !fields.is_empty() && writer.write(&mut words, little).is_ok();
    let mut out = vec![0xff, 0xd8];
    if let Some(long) = u16::try_from(words.get_ref().len() + 8).ok().filter(|_| fine) {
        out.extend([0xff, 0xe1]);
        out.extend(long.to_be_bytes());
        out.extend(b"Exif\0\0");
        out.extend(words.get_ref());
    }
    let mut at = 2;
    if !jpeg.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    loop {
        let [0xff, mark, high, low] = *jpeg.get(at..at + 4)? else { return None };
        let end = at + 2 + usize::from(u16::from_be_bytes([high, low]));
        let part = jpeg.get(at..end)?;
        // How to show the colours stays. Words, notes and hidden pictures go.
        let colours = part.get(4..).is_some_and(|p| p.starts_with(b"ICC_PROFILE\0"));
        if !(0xe1..=0xed).contains(&mark) && mark != 0xef && mark != 0xfe || colours {
            out.extend(part);
        }
        at = end;
        if mark == 0xda {
            break;
        }
    }
    // The picture itself, and nothing that a phone put after it.
    let rest = &jpeg[at..];
    let mut end = 0;
    while end + 1 < rest.len() {
        if rest[end] == 0xff && rest[end + 1] == 0xd9 {
            out.extend(&rest[..end + 2]);
            return Some(out);
        }
        end += 1;
    }
    out.extend(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg() -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::from_fn(40, 30, |x, y| image::Rgb([x as u8, y as u8, 9])).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    fn original() -> std::path::PathBuf {
        let word = |tag, text: &str| Field { tag, ifd_num: In::PRIMARY, value: Value::Ascii(vec![text.into()]) };
        let fields = [
            word(Tag::Make, "Canon"),
            Field { tag: Tag::Orientation, ifd_num: In::PRIMARY, value: Value::Short(vec![6]) },
            word(Tag::DateTimeOriginal, "2026:07:18 09:30:00"),
            word(Tag::BodySerialNumber, "SECRET123"),
            word(Tag::GPSLatitudeRef, "N"),
            Field { tag: Tag::GPSLatitude, ifd_num: In::PRIMARY, value: Value::Rational(vec![exif::Rational { num: 45, denom: 1 }; 3]) },
        ];
        let mut w = Writer::new();
        fields.iter().for_each(|f| w.push_field(f));
        let mut words = Cursor::new(Vec::new());
        w.write(&mut words, false).unwrap();
        let mut bytes = jpeg();
        let mut part = vec![0xff, 0xe1, 0, words.get_ref().len() as u8 + 8];
        part.extend(b"Exif\0\0");
        part.extend(words.get_ref());
        bytes.splice(2..2, part);
        // Words in XML, and a video at the end, as phones write them.
        let xml = b"http://ns.adobe.com/xap/1.0/\0<x>45.4N</x>";
        let mut part = vec![0xff, 0xe1, 0, xml.len() as u8 + 2];
        part.extend(xml);
        bytes.splice(2..2, part);
        bytes.extend(b"ftypmp4 45.4N");
        let file = std::env::temp_dir().join(format!("yaad-copy-{}-{:?}.jpg", std::process::id(), std::thread::current().id()));
        std::fs::write(&file, bytes).unwrap();
        file
    }

    fn says(jpeg: &[u8], tag: exif::Tag) -> Option<String> {
        let e = exif::Reader::new().read_from_container(&mut Cursor::new(jpeg)).ok()?;
        e.get_field(tag, exif::In::PRIMARY).map(|f| f.display_value().to_string())
    }

    fn has(all: &[u8], part: &[u8]) -> bool {
        all.windows(part.len()).any(|w| w == part)
    }

    #[test]
    fn a_new_picture_says_when_and_where() {
        let from = original();
        let new = dress(jpeg(), &from, "2026-07-18 09:30:00", Some((45.5, -75.25)));
        assert_eq!(says(&new, exif::Tag::DateTimeOriginal).unwrap(), "2026-07-18 09:30:00");
        assert_eq!(says(&new, exif::Tag::Orientation).unwrap(), "row 0 at top and column 0 at left");
        assert_eq!(says(&new, exif::Tag::GPSLatitude).unwrap(), "45 deg 30 min 0 sec");
        assert_eq!(says(&new, exif::Tag::Make).unwrap(), "\"Canon\"");
        assert!(!has(&new, b"SECRET123"));
        assert!(says(&dress(jpeg(), &from, "", None), exif::Tag::GPSLatitude).is_none());
        assert_eq!(image::load_from_memory(&new).unwrap().width(), 40);
        let alone = dress(jpeg(), Path::new("/nowhere"), "2020-01-02 03:04:05", None);
        assert_eq!(says(&alone, exif::Tag::DateTimeOriginal).unwrap(), "2020-01-02 03:04:05");
        std::fs::remove_file(from).unwrap();
    }

    #[test]
    fn a_file_without_its_place() {
        let from = original();
        assert!(has(&std::fs::read(&from).unwrap(), b"45.4N"));
        let new = without_place(&from).unwrap();
        assert!(says(&new, exif::Tag::GPSLatitude).is_none() && !has(&new, b"45.4N") && !has(&new, b"SECRET123"));
        assert_eq!(says(&new, exif::Tag::Make).unwrap(), "\"Canon\"");
        assert!(says(&new, exif::Tag::Orientation).unwrap().starts_with("row 0 at right"), "the picture is still on its side");
        assert_eq!(image::load_from_memory(&new).unwrap().into_rgb8(), image::load_from_memory(&jpeg()).unwrap().into_rgb8());
        std::fs::remove_file(from).unwrap();
    }
}
