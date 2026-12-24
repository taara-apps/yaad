//! HEIC, the photos of iPhones and some cameras, and AVIF. Both are HEIF: the
//! same kind of box, with another kind of picture inside.

use std::sync::{Mutex, MutexGuard};

use heifer::{HeifFile, Image, Options, PreviewOptions};
use image::{RgbImage, RgbaImage};

use crate::{MOST, flat};

/// More pixels than this, and it can take a lot of memory.
const LARGE: u64 = 25_000_000;

/// Does a file that begins like this hold HEIF? Films begin like that too,
/// and the decoder says so.
pub fn is(start: &[u8]) -> bool {
    start.get(4..8) == Some(b"ftyp")
}

/// The photo in a `size` square, in the colours of a screen. The file says
/// itself how to turn it: EXIF's word for that is not for this format.
pub fn decode(file: &[u8], size: u32) -> Result<RgbImage, String> {
    let info = heifer::read_info(file).map_err(|e| e.to_string())?;
    let pixels = u64::from(info.width) * u64::from(info.height);
    if pixels > MOST {
        return Err("the photo is too large".into());
    }
    let _alone = (pixels > LARGE).then(alone);
    let how = PreviewOptions::new(size, size).with_decode_options(options()).with_max_canvas_pixels(MOST);
    heifer::decode_preview_rgba8(file, &how).map_err(|e| e.to_string()).and_then(plain)
}

/// The small copy in the file, if it has one that is at least this large and
/// of the photo's own shape.
pub fn small(file: &[u8], size: u32) -> Option<RgbImage> {
    let parts = HeifFile::parse(file).ok()?;
    let shape = |id| heifer::item_info(&parts, id).ok().map(|i| (i.width, i.height));
    let (w, h) = shape(parts.primary_id)?;
    let copies = parts.referencing_items(parts.primary_id, b"thmb");
    let (cw, ch) = copies.into_iter().filter_map(shape).min_by_key(|(w, h)| u64::from(*w) * u64::from(*h))?;
    // One pixel more or less is no other shape.
    let wide = f64::from(ch) * f64::from(w) / f64::from(h.max(1));
    let same = (f64::from(cw) - wide).abs() <= 1.5 + f64::from(cw) * 0.01;
    if !same || cw.max(ch) < size {
        return None;
    }
    let copy = heifer::decode_thumbnail_srgb_rgba8(file, &options()).ok()??;
    plain(copy).ok().filter(|c| c.dimensions() == (cw, ch))
}

fn options() -> Options {
    // Half of the processor, as everywhere.
    let hands = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4));
    Options::new().with_max_threads(hands).with_max_pixels(MOST).with_fallback_to_coded_color(true)
}

fn plain(img: Image<u8>) -> Result<RgbImage, String> {
    let (w, h) = (img.width, img.height);
    let img = if img.has_alpha {
        RgbaImage::from_raw(w, h, img.data).map(|i| flat(i.into()))
    } else {
        RgbImage::from_raw(w, h, img.into_rgb8())
    };
    img.ok_or_else(|| "not enough pixels".into())
}

/// Photos that take a lot of memory wait for each other.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 160 × 120 as the camera held it, turned by the file itself, with a
    /// copy of 80 pixels: red above blue.
    const PHOTO: &[u8] = include_bytes!("../test/turned.heic");

    fn looks_right(img: &RgbImage) {
        let (w, h) = img.dimensions();
        let (top, bottom) = (img.get_pixel(w / 2, h / 8).0, img.get_pixel(w / 2, h * 7 / 8).0);
        assert!(top[0] > 180 && top[2] < 80, "{top:?}");
        assert!(bottom[2] > 180 && bottom[0] < 80, "{bottom:?}");
    }

    #[test]
    #[cfg(feature = "heic")]
    fn a_photo_comes_out_upright() {
        assert!(is(PHOTO));
        let img = decode(PHOTO, 1000).unwrap();
        assert_eq!(img.dimensions(), (120, 160));
        looks_right(&img);
        let img = decode(PHOTO, 40).unwrap();
        assert_eq!(img.dimensions(), (30, 40));
        looks_right(&img);
    }

    #[test]
    fn an_avif_photo_opens() {
        let img = decode(include_bytes!("../test/turned.avif"), 1000).unwrap();
        assert_eq!(img.dimensions(), (120, 160));
        looks_right(&img);
    }

    #[test]
    #[cfg(feature = "heic")]
    fn the_copy_inside_is_used_when_it_is_large_enough() {
        let img = small(PHOTO, 64).unwrap();
        assert_eq!(img.dimensions(), (60, 80));
        looks_right(&img);
        assert!(small(PHOTO, 100).is_none());
    }

    #[test]
    fn half_a_file_is_an_error() {
        for end in (0..PHOTO.len()).step_by(97) {
            let part = &PHOTO[..end];
            // The main photo comes first, so most of the file can be enough.
            let img = crate::careful(|| decode(part, 1000));
            assert!(img.is_err() || end > PHOTO.len() / 2, "{end}");
            let _ = small(part, 64);
        }
    }
}
