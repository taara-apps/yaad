//! Develops RAW photos: from what the sensor saw to a picture for the screen.
//! A broken file can ask for more memory than there is, and that ends the
//! program. So this is best done in a program of its own.

use std::path::Path;

use rawler::decoders::{Orientation, RawDecodeParams};
use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
use rawler::imgop::{Dim2, Point, Rect};
use rawler::rawimage::{RawImage, RawImageData, RawPhotometricInterpretation};
use rawler::rawsource::RawSource;
use rayon::prelude::*;

/// Pixels in a photo. A file can claim any size, and memory has an end.
const MOST: usize = 400_000_000;
/// The photo is developed in squares, so that only a few of them are in
/// memory in the large form that the arithmetic needs. Sensors repeat their
/// colours every 2 or every 6 pixels: this is a multiple of both.
const TILE: usize = 480;
/// What a square needs to see of its neighbours.
const EDGE: usize = 12;

/// An upright picture: red, green and blue, a byte each.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

/// Develop a photo. The long side comes out at least `size` pixels long, if
/// the photo has as many, and less than twice that.
pub fn develop(path: &Path, size: usize) -> Result<Picture, String> {
    std::panic::catch_unwind(|| develop_it(path, size)).unwrap_or_else(|_| Err("this RAW file can't be read".into()))
}

fn develop_it(path: &Path, size: usize) -> Result<Picture, String> {
    let file = RawSource::new(path).map_err(|e| e.to_string())?;
    let params = RawDecodeParams::default();
    let decoder = rawler::get_decoder(&file).map_err(|e| e.to_string())?;
    // Without the pixels first: is it a size that makes sense?
    let raw = decoder.raw_image(&file, &params, true).map_err(|e| e.to_string())?;
    if raw.width * raw.height > MOST {
        return Err("the photo is too large".into());
    }
    let turn = decoder.raw_metadata(&file, &params).ok().and_then(|m| m.exif.orientation);
    let mut raw = decoder.raw_image(&file, &params, false).map_err(|e| e.to_string())?;
    // This camera adds 128 to everything, and says that it adds nothing.
    if raw.model == "NX1" && raw.blacklevel.levels.iter().all(|l| l.n == 0) {
        raw.blacklevel.levels.iter_mut().for_each(|l| l.n = 128 * l.d);
    }
    let turn = turn.map_or(raw.orientation, Orientation::from_u16);
    let flat = if raw.fuji_rotation_width.is_some() { slanted(&raw)? } else { straight(&raw, size)? };
    Ok(upright(flat, turn))
}

/// Every colour at every pixel, then colours as a screen has them.
fn colours(raw: &RawImage, more: &[ProcessingStep]) -> Result<(Vec<[f32; 3]>, Dim2), String> {
    use ProcessingStep::{Calibrate, Demosaic, Rescale, WhiteBalance};
    let run = |steps: &[ProcessingStep], raw: &RawImage| {
        RawDevelop::new_with(steps).develop_intermediate(raw).map_err(|e| e.to_string())
    };
    let mut p = match run(&[&[Rescale, Demosaic], more].concat(), raw)? {
        Intermediate::ThreeColor(p) => p,
        Intermediate::Monochrome(p) => return Ok((p.data.iter().map(|v| [*v; 3]).collect(), p.dim())),
        Intermediate::FourColor(_) => match run(&[&[Rescale, Demosaic, WhiteBalance, Calibrate], more].concat(), raw)? {
            Intermediate::ThreeColor(p) => return Ok((p.data.clone(), p.dim())),
            _ => return Err("no colours".into()),
        },
    };
    let mut sun = raw.wb_coeffs;
    if !sun[..3].iter().all(|v| v.is_finite() && *v > 0.0) {
        sun = [1.0; 4];
    }
    // Where the sensor saw as much as it can, all three have to end at the
    // same height. If not, white clouds turn purple.
    for v in &mut p.data {
        for i in 0..3 {
            v[i] = (v[i] * sun[i] / sun[1]).min(1.0);
        }
    }
    let size = p.dim();
    let mut even = bare(raw);
    even.photometric = RawPhotometricInterpretation::LinearRaw;
    (even.width, even.height, even.cpp, even.wb_coeffs) = (size.w, size.h, 3, [1.0; 4]);
    even.data = RawImageData::Float(p.data.into_iter().flatten().collect());
    match run(&[WhiteBalance, Calibrate], &even)? {
        Intermediate::ThreeColor(p) => Ok((p.data, size)),
        _ => Err("no colours".into()),
    }
}

/// The part of the sensor that counts.
fn frame(raw: &RawImage) -> Rect {
    let whole = Rect::new(Point::new(0, 0), Dim2::new(raw.width, raw.height));
    let fits = |r: &Rect| r.d.w > 0 && r.d.h > 0 && r.p.x + r.d.w <= raw.width && r.p.y + r.d.h <= raw.height;
    raw.crop_area.or(raw.active_area).filter(fits).unwrap_or(whole)
}

/// A square of the photo as a photo of its own, in linear light.
fn tile(raw: &RawImage, like: &RawImage, x: usize, y: usize, w: usize, h: usize) -> Result<Vec<[f32; 3]>, String> {
    // Start where the pattern of colours starts, too.
    let (left, top) = ((x.saturating_sub(EDGE)) / 12 * 12, (y.saturating_sub(EDGE)) / 12 * 12);
    let (right, bottom) = ((x + w + EDGE).min(raw.width), (y + h + EDGE).min(raw.height));
    let n = raw.cpp;
    fn cut<T: Copy>(all: &[T], line: usize, a: usize, b: usize, rows: std::ops::Range<usize>) -> Option<Vec<T>> {
        let mut out = Vec::with_capacity((b - a) * rows.len());
        for r in rows {
            out.extend_from_slice(all.get(r * line + a..r * line + b)?);
        }
        Some(out)
    }
    let (line, a, b) = (raw.width * n, left * n, right * n);
    let data = match &raw.data {
        RawImageData::Integer(v) => cut(v, line, a, b, top..bottom).map(RawImageData::Integer),
        RawImageData::Float(v) => cut(v, line, a, b, top..bottom).map(RawImageData::Float),
    };
    let mut part = like.clone();
    (part.width, part.height) = (right - left, bottom - top);
    part.data = data.ok_or("the file ends too early")?;
    let wide = part.width;
    let (all, _) = colours(&part, &[])?;
    let mut out = Vec::with_capacity(w * h);
    for r in y - top..y - top + h {
        let from = r * wide + x - left;
        out.extend_from_slice(all.get(from..from + w).ok_or("a square is missing")?);
    }
    Ok(out)
}

/// All that is known of the photo, without the pixels.
fn bare(raw: &RawImage) -> RawImage {
    RawImage {
        camera: raw.camera.clone(),
        make: raw.make.clone(),
        model: raw.model.clone(),
        clean_make: raw.clean_make.clone(),
        clean_model: raw.clean_model.clone(),
        whitelevel: raw.whitelevel.clone(),
        blacklevel: raw.blacklevel.clone(),
        photometric: raw.photometric.clone(),
        blackareas: Vec::new(),
        data: RawImageData::Integer(Vec::new()),
        color_matrix: raw.color_matrix.clone(),
        dng_tags: Default::default(),
        active_area: None,
        crop_area: None,
        ..*raw
    }
}

/// The number that the sensor can't get past, when a good part of the photo
/// is there. What is known of the camera isn't always right about it.
fn full(raw: &RawImage) -> Option<u32> {
    let RawImageData::Integer(v) = &raw.data else { return None };
    let some = || v.iter().step_by(101);
    let top = u32::from(*some().max()?);
    let near = some().filter(|p| u32::from(**p) >= top - top / 100).count();
    let black = raw.blacklevel.as_vec().into_iter().fold(0.0, f32::max);
    (near * 200 > v.len() / 101 && top as f32 > black * 2.0 + 255.0).then_some(top)
}

fn straight(raw: &RawImage, size: usize) -> Result<Picture, String> {
    let f = frame(raw);
    let mut like = bare(raw);
    if let Some(top) = full(raw) {
        like.whitelevel.0.iter_mut().for_each(|w| *w = top.min(*w));
    }
    // That many pixels of the sensor make one of the picture.
    let step = (f.d.w.max(f.d.h) / size.max(1)).clamp(1, 16);
    let square = TILE / step * step;
    let (width, height) = (f.d.w / step, f.d.h / step);
    if width == 0 || height == 0 {
        return Err("the picture is empty".into());
    }
    let light = light(raw, &like, &f)?;
    let curve = curve(light);
    let mut rgb = vec![0; width * height * 3];
    let across = square / step;
    rgb.par_chunks_mut(width * across * 3).enumerate().try_for_each(|(row, out)| {
        let rows = out.len() / (width * 3);
        for col in 0..width.div_ceil(across) {
            let cols = across.min(width - col * across);
            let (x, y) = (f.p.x + col * square, f.p.y + row * square);
            let (w, h) = (cols * step, rows * step);
            let part = tile(raw, &like, x, y, w, h)?;
            for r in 0..rows {
                for c in 0..cols {
                    let mut sum = [0f32; 3];
                    for line in 0..step {
                        let at = (r * step + line) * w + c * step;
                        for p in &part[at..at + step] {
                            for i in 0..3 {
                                sum[i] += p[i];
                            }
                        }
                    }
                    let to = (r * width + col * across + c) * 3;
                    for i in 0..3 {
                        out[to + i] = tone(&curve, sum[i] / (step * step) as f32);
                    }
                }
            }
        }
        Ok::<(), String>(())
    })?;
    Ok(Picture { width, height, rgb })
}

/// Some old Fujifilm sensors stand on a corner. Few pixels, so all at once.
fn slanted(raw: &RawImage) -> Result<Picture, String> {
    let (all, size) = colours(raw, &[ProcessingStep::FujiRotate, ProcessingStep::CropDefault])?;
    let mut some: Vec<f32> = all.iter().step_by(31).map(brightest).collect();
    let curve = curve(white(&mut some));
    let rgb = all.iter().flatten().map(|v| tone(&curve, *v)).collect();
    Ok(Picture { width: size.w, height: size.h, rgb })
}

fn brightest(p: &[f32; 3]) -> f32 {
    p[0].max(p[1]).max(p[2])
}

/// How bright the photo is, from squares all over it.
fn light(raw: &RawImage, like: &RawImage, f: &Rect) -> Result<f32, String> {
    const SIDE: usize = 24;
    const MANY: usize = 14;
    if f.d.w < SIDE * 2 || f.d.h < SIDE * 2 {
        return Ok(1.0);
    }
    let spots: Vec<_> = (0..MANY * MANY)
        .map(|i| {
            let at = |n: usize, long: usize| (long - SIDE) * n / (MANY - 1);
            (f.p.x + at(i % MANY, f.d.w), f.p.y + at(i / MANY, f.d.h))
        })
        .collect();
    let some: Vec<Vec<f32>> = spots
        .par_iter()
        .map(|(x, y)| Ok(tile(raw, like, *x, *y, SIDE, SIDE)?.iter().map(brightest).collect()))
        .collect::<Result<_, String>>()?;
    Ok(white(&mut some.concat()))
}

/// What to show as white: only the very brightest are beyond it.
fn white(some: &mut [f32]) -> f32 {
    if some.is_empty() {
        return 1.0;
    }
    let at = some.len() * 99 / 100;
    let (_, v, _) = some.select_nth_unstable_by(at.min(some.len() - 1), f32::total_cmp);
    // A photo of the night stays one.
    if v.is_finite() { v.clamp(0.3, 1.0) } else { 1.0 }
}

/// From linear light to the numbers a screen wants.
fn curve(white: f32) -> Vec<u8> {
    (0..=4095)
        .map(|i| {
            let v = (i as f32 / 4095.0).powi(2) / white;
            let v = v.min(1.0);
            let s = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            (s * 255.0).round() as u8
        })
        .collect()
}

/// The root spreads the dark tones over more of the table.
fn tone(curve: &[u8], v: f32) -> u8 {
    curve[(v.clamp(0.0, 1.0).sqrt() * 4095.0).round() as usize]
}

fn upright(p: Picture, turn: Orientation) -> Picture {
    let (swap, across, down) = turn.to_flips();
    if !(swap || across || down) {
        return p;
    }
    let (w, h) = if swap { (p.height, p.width) } else { (p.width, p.height) };
    let mut rgb = Vec::with_capacity(p.rgb.len());
    for y in 0..h {
        for x in 0..w {
            let (mut a, mut b) = if swap { (y, x) } else { (x, y) };
            if across {
                a = p.width - 1 - a;
            }
            if down {
                b = p.height - 1 - b;
            }
            let at = (b * p.width + a) * 3;
            rgb.extend_from_slice(&p.rgb[at..at + 3]);
        }
    }
    Picture { width: w, height: h, rgb }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A DNG as simple as they come: a sensor of 48 × 32, red, green, green
    /// and blue, with one colour on the left and another on the right.
    fn dng(turn: u16) -> Vec<u8> {
        let (w, h) = (48u32, 32u32);
        let matrix = [(3_240_454i32, 1_000_000i32), (-1_537_139, 1_000_000), (-498_531, 1_000_000), (-969_266, 1_000_000), (1_876_011, 1_000_000), (41_556, 1_000_000), (55_643, 1_000_000), (-204_026, 1_000_000), (1_057_225, 1_000_000)];
        let long = |v: u32| v.to_le_bytes().to_vec();
        let short = |v: &[u16]| v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let ratio = |v: &[(i32, i32)]| v.iter().flat_map(|v| [v.0.to_le_bytes(), v.1.to_le_bytes()].concat()).collect::<Vec<u8>>();
        let mut pixels = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let rgb = if x < w / 2 { [40000u16, 4000, 4000] } else { [4000, 4000, 40000] };
                pixels.extend(rgb[(x % 2 + y % 2) as usize].to_le_bytes());
            }
        }
        // Number, type, how many, bytes; in order of the numbers.
        let mut tags: Vec<(u16, u16, u32, Vec<u8>)> = vec![
            (254, 4, 1, long(0)),
            (256, 4, 1, long(w)),
            (257, 4, 1, long(h)),
            (258, 3, 1, short(&[16])),
            (259, 3, 1, short(&[1])),
            (262, 3, 1, short(&[32803])),
            (271, 2, 5, b"Yaad\0".to_vec()),
            (272, 2, 5, b"Test\0".to_vec()),
            (273, 4, 1, long(0)),
            (274, 3, 1, short(&[turn])),
            (277, 3, 1, short(&[1])),
            (278, 4, 1, long(h)),
            (279, 4, 1, long(pixels.len() as u32)),
            (33421, 3, 2, short(&[2, 2])),
            (33422, 1, 4, vec![0, 1, 1, 2]),
            (50706, 1, 4, vec![1, 4, 0, 0]),
            (50708, 2, 10, b"Yaad Test\0".to_vec()),
            (50714, 3, 1, short(&[0])),
            (50717, 4, 1, long(65535)),
            (50721, 10, 9, ratio(&matrix)),
            (50728, 5, 3, ratio(&[(1, 1); 3])),
            (50778, 3, 1, short(&[21])),
        ];
        let mut after = 8 + 2 + tags.len() as u32 * 12 + 4;
        let start = after + tags.iter().map(|t| if t.3.len() > 4 { t.3.len().next_multiple_of(2) as u32 } else { 0 }).sum::<u32>();
        tags.iter_mut().find(|t| t.0 == 273).unwrap().3 = long(start);
        let mut out = [b"II*\0".to_vec(), long(8), (tags.len() as u16).to_le_bytes().to_vec()].concat();
        let mut more = Vec::new();
        for (tag, kind, n, mut data) in tags {
            out.extend([short(&[tag, kind]), long(n)].concat());
            if data.len() > 4 {
                out.extend(long(after));
                data.resize(data.len().next_multiple_of(2), 0);
                after += data.len() as u32;
                more.extend(data);
            } else {
                data.resize(4, 0);
                out.extend(data);
            }
        }
        out.extend(long(0));
        [out, more, pixels].concat()
    }

    fn shot(name: &str, bytes: &[u8], size: usize) -> Result<Picture, String> {
        let p = std::env::temp_dir().join(format!("yaad-raw-{}-{name}.dng", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        let done = develop(&p, size);
        std::fs::remove_file(&p).unwrap();
        done
    }

    fn at(p: &Picture, x: usize, y: usize) -> [u8; 3] {
        p.rgb[(y * p.width + x) * 3..][..3].try_into().unwrap()
    }

    #[test]
    fn colours_come_out_where_they_were() {
        let p = shot("whole", &dng(1), 48).unwrap();
        assert_eq!((p.width, p.height), (48, 32));
        let (left, right) = (at(&p, 10, 16), at(&p, 38, 16));
        assert!(left[0] > left[2] + 60, "{left:?}");
        assert!(right[2] > right[0] + 60, "{right:?}");
    }

    #[test]
    fn smaller_and_upright() {
        // 6: the camera stood on its left side.
        let p = shot("turned", &dng(6), 20).unwrap();
        assert_eq!((p.width, p.height), (16, 24));
        let (top, bottom) = (at(&p, 8, 4), at(&p, 8, 20));
        assert!(top[0] > top[2] + 60 && bottom[2] > bottom[0] + 60, "{top:?} {bottom:?}");
    }

    #[test]
    fn half_a_file_is_an_error() {
        let all = dng(1);
        for end in [0, 7, 100, 300, all.len() / 2] {
            assert!(shot("half", &all[..end], 48).is_err(), "{end}");
        }
    }

    #[test]
    fn a_dark_photo_stays_dark() {
        assert_eq!(white(&mut [0.01; 500]), 0.3);
        assert_eq!(white(&mut [0.6; 500]), 0.6);
        assert_eq!(curve(1.0)[4095], 255);
    }
}
