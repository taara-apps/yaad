//! Makes small, upright copies of photos and keeps them in a cache folder.
//! The original is only ever read.

#[cfg(feature = "heic")]
mod heif;
#[cfg(not(feature = "heic"))]
#[path = "no_heif.rs"]
mod heif;

use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage, imageops};

/// Pixels in a photo. A file can claim any size, and memory has an end.
const MOST: u64 = 400_000_000;

pub type Pixels = RgbImage;

/// Decode a photo, turn it upright and fit it in a `size` square. Small
/// photos stay as they are.
pub fn make(path: &Path, size: u32) -> Result<RgbImage, String> {
    careful(|| make_it(path, size))
}

fn make_it(path: &Path, size: u32) -> Result<RgbImage, String> {
    let (img, turn, colours) = match read_small(path, size) {
        Some((img, colours)) => (img, turn_of(path), colours),
        None => open(path, size)?,
    };
    let mut img = DynamicImage::ImageRgb8(usual(fit(img, size), colours.as_deref()));
    img.apply_orientation(turn);
    Ok(img.into_rgb8())
}

/// The same for a JPEG inside another file: it begins at `from`, and `turn`
/// (EXIF's number) says how to turn it.
pub fn inside(path: &Path, from: u64, turn: u8, size: u32) -> Result<RgbImage, String> {
    careful(|| {
        let mut f = File::open(path).map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(from)).map_err(|e| e.to_string())?;
        let (img, colours) = read_jpeg(f, size, true).ok_or("the picture can't be read")?;
        let mut img = DynamicImage::ImageRgb8(usual(fit(img, size), colours.as_deref()));
        img.apply_orientation(Orientation::from_exif(turn).unwrap_or(Orientation::NoTransforms));
        Ok(img.into_rgb8())
    })
}

/// Fit a picture in a `size` square. Small ones stay as they are.
pub fn fit(img: RgbImage, size: u32) -> RgbImage {
    let (w, h) = img.dimensions();
    let fit = f64::from(size) / f64::from(w.max(h));
    let small = |side: u32| ((f64::from(side) * fit).round() as u32).max(1);
    if fit < 1.0 { shrink(&img, small(w), small(h)) } else { img }
}

/// The very small copy in a HEIC photo, upright. Other photos have it in
/// their EXIF, if they have one.
pub fn hint(path: &Path) -> Option<RgbImage> {
    careful(|| {
        let file = heif_file(path).ok_or("not HEIF")?;
        let (img, colours) = heif::small(&file, 64).ok_or("no small copy")?;
        Ok(usual(img, colours.as_deref()))
    })
    .ok()
}

fn heif_file(path: &Path) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let mut all = vec![0; 12];
    f.read_exact(&mut all).ok()?;
    if !heif::is(&all) {
        return None;
    }
    f.read_to_end(&mut all).ok()?;
    Some(all)
}

/// Screens and other programs expect sRGB. Phones write a wider kind, which
/// looks pale when nobody says so.
fn usual(mut img: RgbImage, profile: Option<&[u8]>) -> RgbImage {
    use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
    let Some(from) = profile.and_then(|p| ColorProfile::new_from_slice(p).ok()) else { return img };
    if from.color_space != DataColorSpace::Rgb {
        return img;
    }
    let to = ColorProfile::new_srgb();
    let Ok(change) = from.create_transform_8bit(Layout::Rgb, &to, Layout::Rgb, TransformOptions::default()) else {
        return img;
    };
    let line = img.width() as usize * 3;
    let mut old = vec![0; line];
    // The most usual profile is sRGB itself: nothing to do.
    let some = [[250, 20, 20], [20, 250, 20], [20, 20, 250], [128, 128, 128], [200, 120, 60]].concat();
    let mut same = vec![0; some.len()];
    if change.transform(&some, &mut same).is_err() || some.iter().zip(&same).all(|(a, b)| a.abs_diff(*b) < 3) {
        return img;
    }
    for row in img.chunks_exact_mut(line.max(3)) {
        old.copy_from_slice(row);
        if change.transform(&old, row).is_err() {
            row.copy_from_slice(&old);
        }
    }
    img
}

/// The small copy a camera put in a photo, turned upright (by EXIF's number).
/// None if it isn't of this shape: some cameras add black bars, and some
/// programs forget to change it when they cut a photo.
pub fn upright(jpeg: &[u8], turn: u8, shape: f64) -> Option<RgbImage> {
    careful(|| {
        let mut img = image::load_from_memory(jpeg).map_err(|e| e.to_string())?;
        img.apply_orientation(Orientation::from_exif(turn).unwrap_or(Orientation::NoTransforms));
        let (w, h) = (f64::from(img.width()), f64::from(img.height()));
        // One pixel more or less is no other shape.
        let same = (w - h * shape).abs() <= 1.5 + w * 0.01 && w.min(h) >= 64.0;
        if same { Ok(img.into_rgb8()) } else { Err("another shape".into()) }
    })
    .ok()
}

/// A large JPEG, read at a half, a quarter or an eighth of its size: the
/// format allows that, and it takes far less memory. None if it doesn't pay,
/// or if the usual way has to do it.
fn read_small(path: &Path, size: u32) -> Option<(RgbImage, Option<Vec<u8>>)> {
    read_jpeg(File::open(path).ok()?, size, false)
}

fn read_jpeg(file: File, size: u32, whole: bool) -> Option<(RgbImage, Option<Vec<u8>>)> {
    let mut d = jpeg_decoder::Decoder::new(BufReader::new(file));
    d.read_info().ok()?;
    let full = d.info()?;
    // The size asked for is the least that comes back: half as much
    // again, so that the last step still has something to average.
    let least = |side: u16| (u32::from(side) * size * 3 / 2).div_ceil(u32::from(full.width.max(full.height)));
    let (w, h) = d.scale(least(full.width).try_into().ok()?, least(full.height).try_into().ok()?).ok()?;
    if u64::from(w) * u64::from(h) > MOST || (w >= full.width && !whole) || full.pixel_format != jpeg_decoder::PixelFormat::RGB24 {
        return None;
    }
    let pixels = d.decode().ok()?;
    Some((RgbImage::from_raw(w.into(), h.into(), pixels)?, d.icc_profile()))
}

/// Exactly this large, for a place on the screen: the middle of the picture,
/// if its shape is different. Never larger than the picture is.
pub fn exact(path: &Path, width: u32, height: u32) -> Result<RgbImage, String> {
    careful(|| exact_it(path, width, height))
}

fn exact_it(path: &Path, width: u32, height: u32) -> Result<RgbImage, String> {
    let (mut img, _, colours) = open(path, width.max(height))?;
    img = usual(img, colours.as_deref());
    let (w, h) = img.dimensions();
    let fit = (f64::from(w) / f64::from(width)).min(f64::from(h) / f64::from(height));
    let part = |side: u32, most: u32| ((f64::from(side) * fit).round() as u32).clamp(1, most);
    let (cw, ch) = (part(width, w), part(height, h));
    if (cw, ch) != (w, h) {
        img = imageops::crop_imm(&img, (w - cw) / 2, (h - ch) / 2, cw, ch).to_image();
    }
    Ok(if fit > 1.0 { shrink(&img, width, height) } else { img })
}

fn turn_of(path: &Path) -> Orientation {
    let turn = || ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?.orientation().ok();
    turn().unwrap_or(Orientation::NoTransforms)
}

/// A broken photo can trip the decoder up: that's an error like any other.
fn careful(work: impl FnOnce() -> Result<RgbImage, String>) -> Result<RgbImage, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err("the photo is broken".into()))
}

/// The picture as it's stored, how it has to be turned, and its colour
/// profile. If the file has a copy that is large enough, that will do.
fn open(path: &Path, size: u32) -> Result<(RgbImage, Orientation, Option<Vec<u8>>), String> {
    if let Some(file) = heif_file(path) {
        let small = heif::small(&file, size);
        let (img, colours) = small.map_or_else(|| heif::decode(&file), Ok)?;
        return Ok((img, Orientation::NoTransforms, colours));
    }
    let mut decoder = ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > MOST {
        return Err(format!("{w} × {h} is too large"));
    }
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let colours = decoder.icc_profile().ok().flatten();
    Ok((flat(DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?), turn, colours))
}

/// Which pixels a smaller pixel covers, and how much of each.
fn covers(from: u32, to: u32) -> Vec<Vec<(usize, f32)>> {
    let step = f64::from(from) / f64::from(to);
    let part = |i: u32| {
        let (a, b) = (f64::from(i) * step, f64::from(i + 1) * step);
        let last = (b.ceil() as u32).min(from);
        (a as u32..last).map(move |p| {
            let share = (f64::from(p + 1).min(b) - f64::from(p).max(a)) / step;
            (p as usize, share.max(0.0) as f32)
        })
    };
    (0..to).map(|i| part(i).collect()).collect()
}

/// A smaller picture: each pixel is the average of all it covers.
fn shrink(img: &RgbImage, width: u32, height: u32) -> RgbImage {
    let line = img.width() as usize * 3;
    let from = img.as_raw();
    let across = covers(img.width(), width);
    let mut out = Vec::with_capacity(width as usize * height as usize * 3);
    let mut sums = vec![0f32; line];
    for rows in covers(img.height(), height) {
        sums.fill(0.0);
        for (y, share) in rows {
            for (s, p) in sums.iter_mut().zip(&from[y * line..(y + 1) * line]) {
                *s += f32::from(*p) * share;
            }
        }
        for pixels in &across {
            let mut rgb = [0.5f32; 3];
            for &(x, share) in pixels {
                for (c, s) in rgb.iter_mut().zip(&sums[x * 3..x * 3 + 3]) {
                    *c += s * share;
                }
            }
            out.extend(rgb.map(|c| c as u8));
        }
    }
    RgbImage::from_raw(width, height, out).expect("as many pixels as it needs")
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
    if img.width() < width || img.height() < height {
        return imageops::resize(img, width, height, imageops::FilterType::Triangle).into_raw();
    }
    shrink(img, width, height).into_raw()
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

/// The copy from the cache, made first if it isn't there, by [`make`] or in
/// another way.
pub fn cached(
    cache: &Path,
    path: &Path,
    modified: i64,
    size: u32,
    make: impl FnOnce(&Path, u32) -> Result<RgbImage, String>,
) -> Result<PathBuf, String> {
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
    fn wide_colours_become_usual_ones() {
        let img = RgbImage::from_pixel(3, 2, Rgb([200, 60, 40]));
        let p3 = moxcms::ColorProfile::new_display_p3().encode().unwrap();
        let red = usual(img.clone(), Some(&p3)).get_pixel(2, 1).0;
        assert!(red[0] > 210 && red[1] < 52, "stronger, as sRGB has to say it: {red:?}");
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        assert_eq!(usual(img.clone(), Some(&srgb)), img);
        assert_eq!(usual(img.clone(), Some(b"nonsense")), img);
    }

    #[test]
    fn a_small_copy_has_to_fit() {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        RgbImage::from_pixel(160, 120, Rgb([200, 10, 10])).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        let jpeg = jpeg.into_inner();
        assert_eq!(upright(&jpeg, 1, 4.0 / 3.0).unwrap().dimensions(), (160, 120));
        assert_eq!(upright(&jpeg, 6, 3.0 / 4.0).unwrap().dimensions(), (120, 160));
        assert!(upright(&jpeg, 1, 3.0 / 2.0).is_none());
        assert!(upright(b"no", 1, 1.0).is_none());
    }

    #[test]
    fn a_photo_that_trips_the_decoder_is_an_error() {
        assert!(careful(|| panic!("on purpose")).is_err());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bomb.bmp");
        // A header that claims 50,000 × 50,000 pixels, and nothing after it.
        let mut b = b"BM".to_vec();
        for n in [54u32, 0, 54, 40, 50_000, 50_000, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
            b.extend(n.to_le_bytes());
        }
        std::fs::write(&p, b).unwrap();
        assert!(make(&p, 100).is_err());
    }

    #[test]
    fn a_large_jpeg_the_quick_way() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("large.jpg");
        let img = RgbImage::from_fn(1601, 1200, |x, y| Rgb([(x / 8) as u8, (y / 6) as u8, 90]));
        img.save(&p).unwrap();
        let quick = read_small(&p, 200).expect("a JPEG can do this").0;
        assert!(quick.width() < 1000, "{}", quick.width());
        let (a, b) = (make(&p, 200).unwrap(), shrink(&img, 200, 150));
        assert_eq!(a.dimensions(), (200, 150));
        let off = a.as_raw().iter().zip(b.as_raw()).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(off < Some(6), "{off:?}");
        assert!(read_small(&p, 1000).is_none(), "nothing to win");
    }

    #[test]
    fn fills_a_place_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.png");
        RgbImage::from_fn(300, 200, |x, _| Rgb([if x < 150 { 0 } else { 255 }; 3])).save(&p).unwrap();
        let e = exact(&p, 100, 100).unwrap();
        assert_eq!(e.dimensions(), (100, 100));
        assert_eq!((e.get_pixel(48, 9).0[0], e.get_pixel(52, 9).0[0]), (0, 255), "the middle");
        assert_eq!(exact(&p, 900, 600).unwrap().dimensions(), (300, 200), "never larger than it is");
    }

    #[test]
    fn a_smaller_picture_is_the_average() {
        let img = RgbImage::from_fn(5, 4, |x, _| if x < 2 { Rgb([200, 100, 0]) } else { Rgb([0, 100, 50]) });
        let s = shrink(&img, 2, 1);
        // Two and a half pixels each: the left one is 4/5 red.
        assert_eq!((s.get_pixel(0, 0).0, s.get_pixel(1, 0).0), ([160, 100, 10], [0, 100, 50]));
        assert_eq!(shrink(&img, 5, 4), img);
    }

    #[test]
    fn small_copy_keeps_its_shape_and_the_original() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.png");
        RgbImage::from_pixel(900, 600, Rgb([200, 30, 30])).save(&p).unwrap();
        let before = std::fs::read(&p).unwrap();
        let t = cached(&d.path().join("c"), &p, 7, 300, make).unwrap();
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
