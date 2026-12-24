//! An ONNX file without its large tables: they stay in the file, and the
//! system reads the parts that are needed. A network that reads words has a
//! table of 200 MB, of which a search needs a few lines.

use std::fs::File;
use std::io::{BufReader, Error, ErrorKind, Read, Result};
use std::path::Path;

/// Smaller ones aren't worth it.
const LARGE: u64 = 1 << 20;
/// Which field is which, in onnx.proto.
const GRAPH: u64 = 7;
const TABLE: u64 = 5;
const NUMBERS: u64 = 9;
const ELSEWHERE: u64 = 13;
const WHERE: u64 = 14;

/// The same network, with "in this file, from here" in the place of large
/// tables. None if it has no such table.
pub fn slim(file: &Path) -> Result<Option<Vec<u8>>> {
    let name = file.file_name().and_then(|n| n.to_str()).ok_or(ErrorKind::InvalidInput)?;
    let end = file.metadata()?.len();
    let mut from = Reader { file: BufReader::new(File::open(file)?), at: 0, name, found: false };
    let out = from.copy(end, &[GRAPH, TABLE])?;
    Ok(from.found.then_some(out))
}

struct Reader<'a> {
    file: BufReader<File>,
    at: u64,
    name: &'a str,
    found: bool,
}

impl Reader<'_> {
    /// Everything up to `end`. `inside` says which field to open on the way to
    /// the tables; when it's empty, this is a table.
    fn copy(&mut self, end: u64, inside: &[u64]) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        while self.at < end {
            let key = self.number()?;
            let (field, kind) = (key >> 3, key & 7);
            if kind == 0 {
                let n = self.number()?;
                put(&mut out, key);
                put(&mut out, n);
                continue;
            }
            let long = match kind {
                1 => 8,
                2 => self.number()?,
                5 => 4,
                _ => return Err(ErrorKind::InvalidData.into()),
            };
            if self.at.checked_add(long).is_none_or(|e| e > end) {
                return Err(Error::new(ErrorKind::UnexpectedEof, "a part of it is missing"));
            }
            if kind == 2 && inside.first() == Some(&field) {
                let part = self.copy(self.at + long, &inside[1..])?;
                put(&mut out, key);
                put(&mut out, part.len() as u64);
                out.extend(part);
            } else if kind == 2 && inside.is_empty() && field == NUMBERS && long >= LARGE {
                for (what, value) in [("location", self.name.to_owned()), ("offset", self.at.to_string()), ("length", long.to_string())] {
                    let mut pair = Vec::new();
                    text(&mut pair, 1, what.as_bytes());
                    text(&mut pair, 2, value.as_bytes());
                    text(&mut out, ELSEWHERE, &pair);
                }
                put(&mut out, WHERE << 3);
                put(&mut out, 1);
                self.found = true;
                self.file.seek_relative(long as i64)?;
                self.at += long;
            } else {
                put(&mut out, key);
                if kind == 2 {
                    put(&mut out, long);
                }
                let before = out.len();
                Read::by_ref(&mut self.file).take(long).read_to_end(&mut out)?;
                if out.len() - before != long as usize {
                    return Err(ErrorKind::UnexpectedEof.into());
                }
                self.at += long;
            }
        }
        if self.at == end { Ok(out) } else { Err(ErrorKind::InvalidData.into()) }
    }

    fn number(&mut self) -> Result<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let mut b = [0];
            self.file.read_exact(&mut b)?;
            self.at += 1;
            n |= u64::from(b[0] & 127) << shift;
            if b[0] < 128 {
                return Ok(n);
            }
        }
        Err(ErrorKind::InvalidData.into())
    }
}

fn put(out: &mut Vec<u8>, mut n: u64) {
    while n > 127 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn text(out: &mut Vec<u8>, field: u64, text: &[u8]) {
    put(out, field << 3 | 2);
    put(out, text.len() as u64);
    out.extend(text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_tables_stay_in_the_file() {
        let d = tempfile::tempdir().unwrap();
        let (numbers, tiny) = (vec![7u8; LARGE as usize], [1u8, 2, 3]);
        let file = |tables: &[&[u8]]| {
            let mut graph = Vec::new();
            for t in tables {
                let mut table = Vec::new();
                text(&mut table, 8, b"w");
                text(&mut table, NUMBERS, t);
                text(&mut graph, TABLE, &table);
            }
            let mut all = vec![8, 8];
            text(&mut all, GRAPH, &graph);
            text(&mut all, 2, b"maker");
            let f = d.path().join("n.onnx");
            std::fs::write(&f, &all).unwrap();
            (f, all)
        };
        let (f, all) = file(&[&numbers, &tiny]);
        let out = slim(&f).unwrap().unwrap();
        assert!(out.len() < 200 && out.ends_with(b"maker"));
        let at = all.windows(9).position(|w| w == [7; 9]).unwrap();
        let has = |t: &str| out.windows(t.len()).any(|w| w == t.as_bytes());
        assert!(has("n.onnx") && has(&at.to_string()) && has(&LARGE.to_string()));
        assert!(slim(&file(&[&tiny]).0).unwrap().is_none(), "nothing is large");
        let cut = d.path().join("cut.onnx");
        std::fs::write(&cut, &all[..all.len() / 2]).unwrap();
        assert!(slim(&cut).is_err());
    }
}
