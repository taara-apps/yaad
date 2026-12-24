//! HEIC and HEIF, the photos of iPhones and some cameras.
//!
//! Two decoders: the first needs a quarter of the memory of the second, but
//! reads only 8 bits a colour. The second reads what the first one refuses.

use std::sync::{Mutex, MutexGuard};

use image::{RgbImage, RgbaImage};
use zune_heic::HeifDecoder;
use zune_heic::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

use crate::{MOST, flat};

/// More pixels than this, and it takes a lot of memory.
const LARGE: u64 = 25_000_000;

/// A decoded photo, upright, and its colour profile.
pub type Photo = (RgbImage, Option<Vec<u8>>);

/// Does a file that begins like this hold HEIF? Films begin like that too,
/// and the decoder says so.
pub fn is(start: &[u8]) -> bool {
    start.get(4..8) == Some(b"ftyp")
}

/// The whole photo. The file says itself how to turn it: EXIF's word for that
/// is not for this format.
pub fn decode(file: &[u8]) -> Result<Photo, String> {
    let size = shape_of(file).map_or(0, |(w, h)| u64::from(w) * u64::from(h));
    if size > MOST {
        return Err("the photo is too large".into());
    }
    let _alone = (size > LARGE).then(alone);
    let mut d = decoder(file);
    match d.decode() {
        Ok(pixels) => {
            let icc = d.icc_data().cloned();
            let size = (d.width().unwrap_or(0) as u32, d.height().unwrap_or(0) as u32);
            let img = match d.colorspace() {
                Some(ColorSpace::RGB) => RgbImage::from_raw(size.0, size.1, pixels),
                Some(ColorSpace::RGBA) => {
                    RgbaImage::from_raw(size.0, size.1, pixels).map(|i| flat(i.into()))
                }
                Some(ColorSpace::Luma) => image::GrayImage::from_raw(size.0, size.1, pixels).map(|i| flat(i.into())),
                Some(ColorSpace::LumaA) => {
                    image::GrayAlphaImage::from_raw(size.0, size.1, pixels).map(|i| flat(i.into()))
                }
                _ => None,
            };
            img.map(|i| (i, icc)).ok_or_else(|| "an unknown kind of colour".into())
        }
        Err(_) => {
            let _alone = (size <= LARGE).then(alone);
            rare(file)
        }
    }
}

fn decoder(file: &[u8]) -> HeifDecoder<ZCursor<&[u8]>> {
    // Half of the processor, as everywhere.
    let hands = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4)) as u8;
    let options = DecoderOptions::default().set_num_threads(hands).set_max_width(20_000).set_max_height(20_000);
    HeifDecoder::new_with_options(ZCursor::new(file), options)
}

/// Photos that take a lot of memory wait for each other.
fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// 10 bits and other things that few cameras write.
fn rare(file: &[u8]) -> Result<Photo, String> {
    let img = heic_decoder::decode(file).map_err(|e| e.to_string())?;
    // A file that doesn't name its colour formula means this one.
    let mut colour = img.color_info.unwrap_or_default();
    if img.color_info.is_none_or(|c| c.matrix_coefficients == 2) {
        colour.matrix_coefficients = 6;
    }
    let options = heic_decoder::RgbOptions { color: Some(colour), ..Default::default() };
    let icc = img.metadata.icc_profile.clone();
    let img = if img.alpha.is_some() {
        let i = img.to_rgba8_with_options(&options).map_err(|e| e.to_string())?;
        RgbaImage::from_raw(i.width as u32, i.height as u32, i.data).map(|i| flat(i.into()))
    } else {
        let i = img.to_rgb8_with_options(&options).map_err(|e| e.to_string())?;
        RgbImage::from_raw(i.width as u32, i.height as u32, i.data)
    };
    Ok((img.ok_or("not enough pixels")?, icc))
}

/// The smallest copy in the file that is at least this large, if there is
/// one of the photo's own shape.
pub fn small(file: &[u8], size: u32) -> Option<Photo> {
    let (at, long, copies) = copies(file)?;
    let (w, h) = shape_of(file)?;
    let shape = f64::from(w) / f64::from(h.max(1));
    // One pixel more or less is no other shape.
    let same = |(w, h): (u32, u32)| (f64::from(w) - f64::from(h) * shape).abs() <= 1.5 + f64::from(w) * 0.01;
    let mut file = file.to_vec();
    let mut good = Vec::new();
    for id in copies {
        point(&mut file, at, long, id)?;
        if let Some(s) = shape_of(&file).filter(|s| same(*s) && s.0.max(s.1) >= size) {
            good.push((s.0.max(s.1), id));
        }
    }
    good.sort_unstable();
    good.into_iter().find_map(|(_, id)| {
        point(&mut file, at, long, id)?;
        decode(&file).ok().filter(|p| same(p.0.dimensions()))
    })
}

/// Width and height, without decoding.
fn shape_of(file: &[u8]) -> Option<(u32, u32)> {
    heic_decoder::probe(file).ok().map(|i| (i.width as u32, i.height as u32))
}

/// Make another picture the main one (in memory: the file stays as it is).
fn point(file: &mut [u8], at: usize, long: bool, id: u32) -> Option<()> {
    if long {
        file.get_mut(at..at + 4)?.copy_from_slice(&id.to_be_bytes());
    } else {
        file.get_mut(at..at + 2)?.copy_from_slice(&u16::try_from(id).ok()?.to_be_bytes());
    }
    Some(())
}

/// Where the file says which picture is the main one, if that number is a
/// long one, and the numbers of its small copies.
fn copies(file: &[u8]) -> Option<(usize, bool, Vec<u32>)> {
    let meta = boxes(file, 0, file.len()).find(|b| &b.0 == b"meta")?;
    let inside = |name: &[u8; 4]| boxes(file, meta.1 + 4, meta.2).find(|b| &b.0 == name);
    let number = |at: usize, long: bool| {
        Some(if long {
            u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?)
        } else {
            u16::from_be_bytes(file.get(at..at + 2)?.try_into().ok()?).into()
        })
    };
    let main = inside(b"pitm")?;
    let main_long = *file.get(main.1)? > 0;
    let main_id = number(main.1 + 4, main_long)?;
    let refs = inside(b"iref")?;
    let long = *file.get(refs.1)? > 0;
    let step = if long { 4 } else { 2 };
    let mut found = Vec::new();
    for (name, from, to) in boxes(file, refs.1 + 4, refs.2) {
        if &name != b"thmb" {
            continue;
        }
        let of = (from + step + 2..to).step_by(step).filter_map(|at| number(at, long));
        if of.take(100).any(|id| id == main_id) {
            found.push(number(from, long)?);
        }
    }
    (!found.is_empty()).then_some((main.1 + 4, main_long, found))
}

/// The boxes between two places: name, and where the inside starts and ends.
fn boxes(file: &[u8], from: usize, to: usize) -> impl Iterator<Item = ([u8; 4], usize, usize)> {
    let mut at = from;
    std::iter::from_fn(move || {
        let head = file.get(at..at.checked_add(8)?)?;
        let name = head[4..].try_into().ok()?;
        let (start, size) = match u32::from_be_bytes(head[..4].try_into().ok()?) {
            0 => (at + 8, to - at),
            1 => (at + 16, u64::from_be_bytes(file.get(at + 8..at + 16)?.try_into().ok()?).try_into().ok()?),
            n => (at + 8, n as usize),
        };
        let end = at.checked_add(size)?;
        if end < start || end > to {
            return None;
        }
        at = end;
        Some((name, start, end))
    })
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
    fn a_photo_comes_out_upright() {
        assert!(is(PHOTO));
        let (img, _) = decode(PHOTO).unwrap();
        assert_eq!(img.dimensions(), (120, 160));
        looks_right(&img);
        let (img, _) = rare(PHOTO).unwrap();
        assert_eq!(img.dimensions(), (120, 160), "both decoders agree");
        looks_right(&img);
    }

    #[test]
    fn the_copy_inside_is_used_when_it_is_large_enough() {
        let (img, _) = small(PHOTO, 64).unwrap();
        assert_eq!(img.dimensions(), (60, 80));
        looks_right(&img);
        assert!(small(PHOTO, 100).is_none());
    }

    #[test]
    fn half_a_file_is_an_error() {
        for end in (0..PHOTO.len()).step_by(97) {
            let part = &PHOTO[..end];
            // The main photo comes first, so most of the file can be enough.
            let img = crate::careful(|| decode(part).map(|p| p.0));
            assert!(img.is_err() || end > PHOTO.len() / 2, "{end}");
            let _ = small(part, 64);
        }
    }
}
