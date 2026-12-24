//! In place of `heif.rs`, for a Yaad that is built without HEIC.

use image::RgbImage;

pub type Photo = (RgbImage, Option<Vec<u8>>);

pub fn is(_start: &[u8]) -> bool {
    false
}

pub fn decode(_file: &[u8]) -> Result<Photo, String> {
    Err("this Yaad is built without HEIC".into())
}

pub fn small(_file: &[u8], _size: u32) -> Option<Photo> {
    None
}
