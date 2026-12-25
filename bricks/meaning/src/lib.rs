//! Finds the photos that fit a few words: "dog in the snow".
//!
//! SigLIP 2 is two networks. One turns a photo into 768 numbers, the other
//! does the same with words, and the numbers of a photo and of words that fit
//! it are alike. This is the thinking around them; whoever uses it runs them.

mod words;

pub use words::Words;

/// The width and height of the picture that the network sees. The shape of
/// the photo doesn't matter to it: it was made for photos that are squeezed.
pub const SIDE: usize = 256;

/// The input for the network that sees, `[1, 3, SIDE, SIDE]`: all reds, all
/// greens, all blues. `rgb` has three bytes for each pixel, row by row.
pub fn numbers(rgb: &[u8]) -> Vec<f32> {
    (0..3).flat_map(|c| rgb.iter().skip(c).step_by(3)).map(|v| f32::from(*v) / 127.5 - 1.0).collect()
}

/// What to keep of a photo: a byte for each number is enough, and a quarter
/// of the room. Only the direction matters, not the length.
pub fn small(numbers: &[f32]) -> Vec<u8> {
    let most = numbers.iter().fold(f32::MIN_POSITIVE, |m, n| m.max(n.abs()));
    numbers.iter().map(|n| (n / most * 127.0).round() as i8 as u8).collect()
}

/// How well a photo fits the words, -1 to 1. Real ones are between 0 and 0.2.
pub fn fits(words: &[f32], photo: &[u8]) -> f32 {
    // In eights: the compiler then does eight at once.
    let (mut dot, mut own) = ([0.0f32; 8], [0i32; 8]);
    for (w, p) in words.as_chunks::<8>().0.iter().zip(photo.as_chunks::<8>().0) {
        for i in 0..8 {
            let n = p[i] as i8;
            dot[i] += w[i] * f32::from(n);
            own[i] += i32::from(n) * i32::from(n);
        }
    }
    let long = words.iter().map(|w| w * w).sum::<f32>().sqrt() * (own.iter().sum::<i32>() as f32).sqrt();
    if long > 0.0 && words.len() == photo.len() { dot.iter().sum::<f32>() / long } else { 0.0 }
}

/// Two photos of the same kind of thing are at least this much alike, with
/// [`fits`]. Those of one library are all rather alike to the network.
pub const ALIKE: f32 = 0.78;

/// Nothing below this looks like the words, even if nothing looks more like it.
const LEAST: f32 = 0.075;

/// The photos that fit, best first. `close` is 0 (more photos) to 1 (only the
/// closest).
///
/// How high the scores are depends on the words, so the best photo sets the
/// limit. Measured with 80 kinds of things in 2476 photos of COCO: in the
/// middle, 73 % of the photos were right and 68 % of the clear ones found. No
/// limit that is the same for all words came near that.
pub fn best(mut scores: Vec<(i64, f32)>, close: f32) -> Vec<(i64, f32)> {
    let most = scores.iter().fold(0.0f32, |m, s| m.max(s.1));
    let limit = (most * (0.45 + 0.4 * close.clamp(0.0, 1.0))).max(LEAST);
    scores.retain(|s| s.1 >= limit);
    scores.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
    scores
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_for_each_number_is_enough() {
        let a: Vec<f32> = (0..768).map(|i| (i as f32 * 0.7).sin() * 0.05).collect();
        let b: Vec<f32> = (0..768).map(|i| (i as f32 * 0.7 + 1.2).sin() * 3.0).collect();
        assert!((fits(&a, &small(&a)) - 1.0).abs() < 0.001);
        assert!((fits(&a, &small(&b)) - 1.2f32.cos()).abs() < 0.01);
        assert_eq!(fits(&a, &[0; 768]), 0.0);
        assert_eq!(fits(&a, &[1; 8]), 0.0, "from another network");
    }

    #[test]
    fn the_best_photo_sets_the_limit() {
        let all = vec![(1, 0.05), (2, 0.16), (3, 0.12), (4, 0.10)];
        let ids = |close| best(all.clone(), close).iter().map(|s| s.0).collect::<Vec<_>>();
        assert_eq!(ids(0.5), [2, 3]);
        assert_eq!(ids(0.0), [2, 3, 4], "0.05 is too little for anything");
        assert_eq!(best(vec![(1, 0.05), (2, 0.08)], 0.5), [(2, 0.08)]);
        assert_eq!(ids(1.0), [2]);
        assert!(best(vec![(1, 0.06), (2, 0.07)], 0.5).is_empty(), "nothing is like it");
    }

    #[test]
    fn colours_come_one_after_the_other() {
        assert_eq!(numbers(&[255, 0, 255, 255, 0, 0]), [1.0, 1.0, -1.0, -1.0, 1.0, -1.0]);
    }
}
