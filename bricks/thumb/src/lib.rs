//! Makes small, upright copies of photos and keeps them in a cache folder.
//! The original is only ever read.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage, imageops};

/// Decode a photo, turn it upright and fit it in a `size` square. Small
/// photos stay as they are.
pub fn make(path: &Path, size: u32) -> Result<RgbImage, String> {
    let mut decoder = ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(|e| e.to_string())?;
    let turn = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    if img.width() > size || img.height() > size {
        img = img.thumbnail(size, size);
    }
    img.apply_orientation(turn);
    Ok(flat(img))
}

/// JPEG has no see-through parts: those become white.
fn flat(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let rgba = img.into_rgba8();
    let mut out = RgbImage::new(rgba.width(), rgba.height());
    for (to, from) in out.pixels_mut().zip(rgba.pixels()) {
        let a = u32::from(from[3]);
        *to = Rgb([0, 1, 2].map(|i| ((u32::from(from[i]) * a + 255 * (255 - a)) / 255) as u8));
    }
    out
}

/// A small, exact-size copy for comparing pictures: pixels as R, G, B.
pub fn sample(img: &RgbImage, width: u32, height: u32) -> Vec<u8> {
    imageops::resize(img, width, height, imageops::FilterType::Triangle).into_raw()
}

/// Where the copy of a photo is, or would be. `modified` is part of the
/// name, so a changed photo gets a new copy.
pub fn place(cache: &Path, path: &Path, modified: i64, size: u32) -> PathBuf {
    let mut h = DefaultHasher::new();
    (path, modified).hash(&mut h);
    let key = format!("{:016x}", h.finish());
    cache
        .join(size.to_string())
        .join(&key[..2])
        .join(format!("{key}.jpg"))
}

/// The copy from the cache, made first if it isn't there.
pub fn cached(cache: &Path, path: &Path, modified: i64, size: u32) -> Result<PathBuf, String> {
    let to = place(cache, path, modified, size);
    if to.exists() {
        return Ok(to);
    }
    let img = make(path, size)?;
    save(&img, &to)?;
    Ok(to)
}

/// Write a JPEG so that nobody ever sees half of one.
pub fn save(img: &RgbImage, to: &Path) -> Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = to.parent().ok_or("no folder to write to")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = dir.join(format!(
        ".{}-{}.part",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || -> Result<(), String> {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&part).map_err(|e| e.to_string())?);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode_image(img)
            .map_err(|e| e.to_string())?;
        std::io::Write::flush(&mut out).map_err(|e| e.to_string())?;
        std::fs::rename(&part, to).map_err(|e| e.to_string())
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_copy_keeps_its_shape_and_the_original() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.png");
        RgbImage::from_pixel(900, 600, Rgb([200, 30, 30])).save(&p).unwrap();
        let before = std::fs::read(&p).unwrap();
        let t = cached(&d.path().join("c"), &p, 7, 300).unwrap();
        let img = image::open(&t).unwrap();
        assert_eq!((img.width(), img.height()), (300, 200));
        assert_eq!(std::fs::read(&p).unwrap(), before);
        assert_ne!(t, place(&d.path().join("c"), &p, 8, 300));
    }

    #[test]
    fn see_through_becomes_white() {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0]));
        assert_eq!(flat(DynamicImage::ImageRgba8(img)).get_pixel(0, 0), &Rgb([255; 3]));
    }

    #[test]
    fn a_broken_file_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        std::fs::write(&p, b"nope").unwrap();
        assert!(make(&p, 100).is_err());
    }
}
