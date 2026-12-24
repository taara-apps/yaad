//! Cuts words into the pieces that the network knows, each with a number.
//! The list is a SentencePiece file, `tokenizer.model`.

use std::collections::HashMap;
use std::path::Path;

use prost::Message;

/// How many pieces the network reads.
const ROOM: usize = 64;
/// The number that stands for the end.
const END: i64 = 1;
/// A space, in the list.
const SPACE: char = '▁';

#[derive(Message)]
struct List {
    #[prost(message, repeated, tag = "1")]
    pieces: Vec<Piece>,
}

#[derive(Message)]
struct Piece {
    #[prost(string, tag = "1")]
    text: String,
    /// Those with a high one are put together first.
    #[prost(float, tag = "2")]
    score: f32,
    /// 1 or nothing: part of a word.
    #[prost(int32, optional, tag = "3")]
    kind: Option<i32>,
}

pub struct Words {
    /// The number and the score of a piece.
    pieces: HashMap<Box<str>, (i64, f32)>,
}

impl Words {
    pub fn open(list: &Path) -> Result<Words, String> {
        let bytes = std::fs::read(list).map_err(|e| format!("{}: {e}", list.display()))?;
        Words::read(&bytes)
    }

    fn read(bytes: &[u8]) -> Result<Words, String> {
        let list = List::decode(bytes).map_err(|e| format!("The list of words can't be read: {e}"))?;
        // Bytes are for characters that have no piece of their own.
        let part = |p: &Piece| matches!(p.kind, None | Some(1 | 6));
        let pieces: HashMap<_, _> = (0..)
            .zip(list.pieces)
            .filter(|(_, p)| part(p))
            .map(|(n, p)| (p.text.into_boxed_str(), (n, p.score)))
            .collect();
        if pieces.is_empty() { Err("The list of words is empty.".into()) } else { Ok(Words { pieces }) }
    }

    /// The input for the network that reads, `[1, 64]`.
    pub fn numbers(&self, text: &str) -> Vec<i64> {
        // The network has only learned small letters.
        let mut all = self.cut(&text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase());
        all.truncate(ROOM - 1);
        all.push(END);
        all.resize(ROOM, 0);
        all
    }

    fn cut(&self, text: &str) -> Vec<i64> {
        let text = text.replace(' ', &SPACE.to_string());
        // Where each part begins, and the end.
        let mut at: Vec<usize> = text.char_indices().map(|c| c.0).chain([text.len()]).collect();
        // Of all neighbours that make a piece, the two with the highest score.
        loop {
            let pairs = at.windows(3).enumerate().filter_map(|(i, w)| Some((i, self.pieces.get(&text[w[0]..w[2]])?.1)));
            let Some((i, _)) = pairs.reduce(|a, b| if b.1 > a.1 { b } else { a }) else { break };
            at.remove(i + 1);
        }
        at.windows(2)
            .flat_map(|w| {
                let part = &text[w[0]..w[1]];
                match self.pieces.get(part) {
                    Some(p) => vec![p.0],
                    None => part.bytes().map(|b| self.pieces.get(&*format!("<0x{b:02X}>")).map_or(3, |p| p.0)).collect(),
                }
            })
            .collect()
    }

    /// Every whole word in the list. What isn't there may be a typing mistake.
    pub fn whole(&self) -> impl Iterator<Item = &str> {
        self.pieces.keys().filter_map(|p| p.strip_prefix(SPACE)).filter(|w| w.chars().all(char::is_alphabetic))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words() -> Words {
        let piece = |(n, t): (usize, &str)| Piece { text: t.into(), score: -(n as f32), kind: Some(if t.starts_with('<') { 6 } else { 1 }) };
        let parts = ["<pad>", "<eos>", "<0xC3>", "<0xA9>", "do", "▁do", "og", "▁dog", "a", "d", "o", "g", "s", "▁"];
        let list = List { pieces: parts.into_iter().enumerate().map(piece).collect() };
        Words::read(&list.encode_to_vec()).unwrap()
    }

    #[test]
    fn the_best_neighbours_come_together_first() {
        let w = words();
        // "do" and then "▁do", not "og".
        assert_eq!(w.cut(" dogs"), [7, 12]);
        assert_eq!(w.cut("é"), [2, 3], "as two bytes");
        assert_eq!(w.whole().collect::<std::collections::BTreeSet<_>>(), ["", "do", "dog"].into());
    }

    #[test]
    fn there_is_always_room_for_the_end() {
        let n = words().numbers(&"dog ".repeat(200));
        assert_eq!((n.len(), n[63]), (64, 1));
        let n = words().numbers("dog");
        assert_eq!(n[63], 0);
        assert!(n.contains(&1));
    }

    /// With the real list, against the numbers of the original program.
    #[test]
    fn the_real_list_gives_the_same_numbers() {
        let (Some(list), Some(right)) = (std::env::var_os("YAAD_WORDS"), std::env::var_os("YAAD_NUMBERS")) else { return };
        let w = Words::open(list.as_ref()).unwrap();
        for line in std::fs::read_to_string(right).unwrap().lines() {
            let (text, numbers) = line.split_once('\t').unwrap();
            let numbers: Vec<i64> = numbers.split(' ').map(|n| n.parse().unwrap()).collect();
            assert_eq!(w.cut(&text.to_lowercase()), numbers, "{text}");
        }
    }
}
