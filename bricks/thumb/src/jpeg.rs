//! JPEG by libjpeg-turbo, which GTK uses too. It can read a photo at a part
//! of its size: that takes half the time, and far less memory.

use std::io::{BufRead, BufReader, Read};

use image::RgbImage;
use turbojpeg::{Colorspace, Compressor, Decompressor, Image, PixelFormat, ScalingFactor, Subsamp};

use crate::MOST;

/// A file can say that it's any number of pictures on top of each other.
const LAYERS: u32 = 200;
/// Bytes in a JPEG.
const LONGEST: usize = 512 << 20;

/// The JPEG that begins here, and its colour profile. It comes back at least
/// as large as `size`, if it is. None if it's broken, if its colours are for
/// a printer, or if it has to be read at its full size, unless `whole`.
pub fn read(from: impl Read, size: u32, whole: bool) -> Option<(RgbImage, Option<Vec<u8>>)> {
    let (bytes, colours) = one(BufReader::with_capacity(64 << 10, from))?;
    let mut d = Decompressor::new().ok()?;
    d.set_scan_limit(LAYERS).ok()?;
    let head = d.read_header(&bytes).ok()?;
    if !matches!(head.colorspace, Colorspace::YCbCr | Colorspace::RGB) {
        return None;
    }
    // Half as much again as asked for, so that the last step still has
    // something to average.
    let least = size as usize * 3 / 2;
    let scale = [ScalingFactor::ONE_EIGHTH, ScalingFactor::ONE_QUARTER, ScalingFactor::ONE_HALF]
        .into_iter()
        .find(|s| s.scale(head.width.max(head.height)) >= least);
    if scale.is_none() && !whole {
        return None;
    }
    let scale = scale.unwrap_or(ScalingFactor::ONE);
    let (w, h) = (scale.scale(head.width), scale.scale(head.height));
    if w as u64 * h as u64 > MOST {
        return None;
    }
    d.set_scaling_factor(scale).ok()?;
    let mut pixels = vec![0; w * h * 3];
    let to = Image { pixels: &mut pixels[..], width: w, pitch: w * 3, height: h, format: PixelFormat::RGB };
    d.decompress(&bytes, to).ok()?;
    Some((RgbImage::from_raw(w as u32, h as u32, pixels)?, colours))
}

/// The bytes of one JPEG, without what comes after it (a phone can put a
/// video there), and its colour profile.
fn one(mut from: impl BufRead) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    const PROFILE: &[u8] = b"ICC_PROFILE\0";
    let mut out = Vec::new();
    let mut colours: Vec<(u8, Vec<u8>)> = Vec::new();
    from.by_ref().take(2).read_to_end(&mut out).ok()?;
    if out != [0xff, 0xd8] {
        return None;
    }
    // Up to the end of the file, if it was cut off.
    while out.len() < LONGEST && from.read_until(0xff, &mut out).ok()? > 0 {
        let mut mark = [0xff];
        while mark[0] == 0xff && from.read(&mut mark).ok()? == 1 {
            out.push(mark[0]);
        }
        match mark[0] {
            0xd9 => break,
            // Not a mark, or one that nothing belongs to.
            0x00 | 0x01 | 0xd0..=0xd8 | 0xff => continue,
            _ => {}
        }
        let mut long = [0; 2];
        if from.read_exact(&mut long).is_err() {
            break;
        }
        out.extend(long);
        let start = out.len();
        from.by_ref().take(u64::from(u16::from_be_bytes(long)).saturating_sub(2)).read_to_end(&mut out).ok()?;
        if mark[0] == 0xe2
            && let Some([number, _, part @ ..]) = out[start..].strip_prefix(PROFILE)
        {
            colours.push((*number, part.to_vec()));
        }
    }
    colours.sort_by_key(|c| c.0);
    let colours = colours.into_iter().flat_map(|c| c.1).collect::<Vec<u8>>();
    Some((out, (!colours.is_empty()).then_some(colours)))
}

pub fn write(img: &RgbImage, quality: i32) -> Result<Vec<u8>, String> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let from = Image { pixels: &img.as_raw()[..], width: w, pitch: w * 3, height: h, format: PixelFormat::RGB };
    let mut c = Compressor::new().map_err(|e| e.to_string())?;
    c.set_quality(quality).map_err(|e| e.to_string())?;
    c.set_subsamp(Subsamp::None).map_err(|e| e.to_string())?;
    c.compress_to_vec(from).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo() -> RgbImage {
        RgbImage::from_fn(800, 600, |x, y| image::Rgb([(x / 4) as u8, (y / 3) as u8, 90]))
    }

    #[test]
    fn reads_what_it_writes() {
        let bytes = write(&photo(), 85).unwrap();
        let (img, colours) = read(&bytes[..], 800, true).unwrap();
        assert_eq!((img.dimensions(), colours), ((800, 600), None));
        assert!(img.iter().zip(photo().iter()).all(|(a, b)| a.abs_diff(*b) < 8));
        assert_eq!(read(&bytes[..], 120, false).unwrap().0.dimensions(), (200, 150), "a quarter");
        assert!(read(&bytes[..], 700, false).is_none(), "nothing to win");
    }

    #[test]
    fn stops_where_the_picture_ends() {
        let mut bytes = write(&photo(), 85).unwrap();
        // A small picture in the words, and a profile in two parts, the
        // second one first.
        let inside = write(&RgbImage::new(8, 8), 85).unwrap();
        let mut words = Vec::new();
        for (mark, body) in [(0xe1, inside), (0xe2, b"ICC_PROFILE\0\x02\x02cd".to_vec()), (0xe2, b"ICC_PROFILE\0\x01\x02ab".to_vec())] {
            words.extend([0xff, mark]);
            words.extend((body.len() as u16 + 2).to_be_bytes());
            words.extend(body);
        }
        bytes.splice(2..2, words);
        let long = bytes.len();
        bytes.extend(b"\xff\xd8 a video");
        let (one, colours) = one(&bytes[..]).unwrap();
        assert_eq!((one.len(), colours.as_deref()), (long, Some(&b"abcd"[..])));
    }

    #[test]
    fn a_broken_file_is_left_to_the_usual_way() {
        let bytes = write(&photo(), 85).unwrap();
        for part in [0, 1, 2, 3, 20, 200, bytes.len() / 2, bytes.len() - 100] {
            assert!(read(&bytes[..part], 120, true).is_none(), "{part}");
        }
        assert!(read(&[0xff; 5000][..], 120, true).is_none());
    }
}
