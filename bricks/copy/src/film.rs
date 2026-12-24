//! A video without its place. It is made of boxes in boxes; what is not needed
//! to play it is written over, and nothing moves, so the video still plays.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;

/// Copies an MP4 or QuickTime video without the words in it, and without other
/// tracks than picture, sound and time code. Cameras and drones write the way
/// they went in those. An error when it isn't such a video.
pub fn without_place(from: &Path, to: &Path) -> Result<(), String> {
    let work = || -> std::io::Result<()> {
        let mut out = File::options().read(true).write(true).create_new(true).open(to)?;
        std::io::copy(&mut File::open(from)?, &mut out)?;
        clean(&mut out)?;
        out.sync_all()
    };
    work().map_err(|e| {
        // One that was there before is not ours.
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            let _ = std::fs::remove_file(to);
        }
        e.to_string()
    })
}

fn clean(f: &mut File) -> std::io::Result<()> {
    let bad = |why: &str| std::io::Error::other(why.to_owned());
    let end = f.seek(SeekFrom::End(0))?;
    let (mut at, mut told, mut parts) = (0, false, false);
    while at + 8 <= end {
        f.seek(SeekFrom::Start(at))?;
        let mut head = [0; 16];
        f.read_exact(&mut head[..8])?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let mut start = 8;
        if size == 1 {
            f.read_exact(&mut head[8..])?;
            size = u64::from_be_bytes([head[8], head[9], head[10], head[11], head[12], head[13], head[14], head[15]]);
            start = 16;
        } else if size == 0 {
            size = end - at;
        }
        if size < start || at.checked_add(size).is_none_or(|to| to > end) {
            // What a phone or a person put after the video.
            if told {
                f.set_len(at)?;
                break;
            }
            return Err(bad("it isn’t a video that can be taken apart"));
        }
        match &head[4..8] {
            b"moov" if size < 256 << 20 => {
                let mut moov = vec![0; (size - start) as usize];
                f.read_exact(&mut moov)?;
                let mut gone = Vec::new();
                tidy(&mut moov, &mut gone).ok_or_else(|| bad("its index is damaged"))?;
                f.seek(SeekFrom::Start(at + start))?;
                f.write_all(&moov)?;
                for r in gone {
                    if r.end > end {
                        return Err(bad("its index is damaged"));
                    }
                    zero(f, r)?;
                }
                told = true;
            }
            b"ftyp" | b"styp" | b"mdat" | b"sidx" | b"mfra" | b"wide" => {}
            b"moof" => parts = true,
            _ => {
                f.seek(SeekFrom::Start(at + 4))?;
                f.write_all(b"free")?;
                zero(f, at + start..at + size)?;
            }
        }
        at += size;
    }
    match told {
        true if !parts => Ok(()),
        // The pieces of such a video say themselves where they are.
        true => Err(bad("it was made for streaming")),
        false => Err(bad("it isn’t a video that can be taken apart")),
    }
}

fn zero(f: &mut File, r: Range<u64>) -> std::io::Result<()> {
    f.seek(SeekFrom::Start(r.start))?;
    std::io::copy(&mut std::io::repeat(0).take(r.end - r.start), f).map(|_| ())
}

/// The boxes in `b`: name and where their inside is.
fn boxes(b: &[u8]) -> Option<Vec<([u8; 4], Range<usize>)>> {
    let (mut all, mut at) = (Vec::new(), 0);
    while at + 8 <= b.len() {
        let size = match u32::from_be_bytes(b[at..at + 4].try_into().ok()?) as usize {
            0 => b.len() - at,
            n => n,
        };
        if size < 8 || at + size > b.len() {
            return None;
        }
        all.push((b[at + 4..at + 8].try_into().ok()?, at + 8..at + size));
        at += size;
    }
    Some(all)
}

fn within<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(b, |b, name| boxes(b)?.into_iter().find(|x| x.0 == **name).map(|x| &b[x.1]))
}

fn drop_box(b: &mut [u8], r: Range<usize>) {
    b[r.start - 4..r.start].copy_from_slice(b"free");
    b[r].fill(0);
}

/// `gone`: where in the file the other tracks have what they say.
fn tidy(moov: &mut [u8], gone: &mut Vec<Range<u64>>) -> Option<()> {
    for (name, r) in boxes(moov)? {
        match &name {
            b"trak" => {
                let track = &mut moov[r.clone()];
                let kind: [u8; 4] = within(track, &[b"mdia", b"hdlr"])?.get(8..12)?.try_into().ok()?;
                if matches!(&kind, b"vide" | b"soun" | b"tmcd") {
                    for (name, r) in boxes(track)? {
                        if matches!(&name, b"udta" | b"meta" | b"uuid") {
                            drop_box(track, r);
                        }
                    }
                } else {
                    gone.extend(samples(within(track, &[b"mdia", b"minf", b"stbl"])?)?);
                    drop_box(moov, r);
                }
            }
            b"udta" | b"meta" | b"uuid" => drop_box(moov, r),
            _ => {}
        }
    }
    Some(())
}

/// Where a track's pieces are.
fn samples(table: &[u8]) -> Option<Vec<Range<u64>>> {
    let n = |b: &[u8], at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let sizes = within(table, &[b"stsz"])?;
    let (each, count) = (n(sizes, 4)?, n(sizes, 8)? as usize);
    let size = |i: usize| if each > 0 { Some(each) } else { n(sizes, 12 + 4 * i) };
    let starts: Vec<u64> = if let Some(b) = within(table, &[b"stco"]) {
        (0..n(b, 4)? as usize).map(|i| n(b, 8 + 4 * i).map(u64::from)).collect::<Option<_>>()?
    } else {
        let b = within(table, &[b"co64"])?;
        (0..n(b, 4)? as usize).map(|i| Some(u64::from(n(b, 8 + 8 * i)?) << 32 | u64::from(n(b, 12 + 8 * i)?))).collect::<Option<_>>()?
    };
    let runs = within(table, &[b"stsc"])?;
    let run = |i: usize| Some((n(runs, 8 + 12 * i)?, n(runs, 12 + 12 * i)?));
    let many = n(runs, 4)? as usize;
    let (mut all, mut next, mut now) = (Vec::new(), 0, 0);
    for (chunk, start) in (1u32..).zip(starts) {
        while now + 1 < many && run(now + 1)?.0 <= chunk {
            now += 1;
        }
        let mut long = 0;
        for _ in 0..run(now)?.1 {
            if next >= count {
                break;
            }
            long += u64::from(size(next)?);
            next += 1;
        }
        all.push(start..start.checked_add(long)?);
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(name: &[u8], parts: &[&[u8]]) -> Vec<u8> {
        let inside = parts.concat();
        [&(inside.len() as u32 + 8).to_be_bytes(), name, &inside].concat()
    }

    fn n(all: &[u32]) -> Vec<u8> {
        all.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    /// Two chunks of two pieces.
    fn track(kind: &[u8], at: [u32; 2], more: &[u8]) -> Vec<u8> {
        let table = b(
            b"stbl",
            &[&b(b"stsz", &[&n(&[0, 0, 4, 3, 2, 4, 1])]), &b(b"stsc", &[&n(&[0, 1, 1, 2, 1])]), &b(b"stco", &[&n(&[0, 2, at[0], at[1]])])],
        );
        b(b"trak", &[&b(b"mdia", &[&b(b"hdlr", &[&[0; 8], kind, &[0; 12]]), &b(b"minf", &[&table])]), more])
    }

    #[test]
    fn only_picture_and_sound_stay() {
        let ftyp = b(b"ftyp", &[b"qt  "]);
        let mdat = b(b"mdat", &[b"PICTU45.4NREpict-75.6"]);
        let start = ftyp.len() as u32 + 8;
        let words = b(b"udta", &[&b(b"\xa9xyz", &[b"\0\x05\0\0+45.4"])]);
        let moov = b(b"moov", &[&track(b"vide", [start, start + 10], &words), &track(b"meta", [start + 5, start + 16], b""), &words]);
        let all = [ftyp, mdat, moov, b(b"uuid", &[b"45.4N"]), b"tail 45.4".to_vec()].concat();
        let dir = std::env::temp_dir().join(format!("yaad-film-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("a.mov"), dir.join("b.mov"));
        std::fs::write(&from, &all).unwrap();
        without_place(&from, &to).unwrap();
        let new = std::fs::read(&to).unwrap();
        assert_eq!(new.len(), all.len() - 9);
        let has = |p: &[u8]| new.windows(p.len()).any(|w| w == p);
        assert!(!has(b"45.4") && !has(b"75.6"));
        assert!(has(b"PICTU\0\0\0\0\0REpict\0\0\0\0\0"));
        assert!(without_place(&from, &to).is_err() && to.exists(), "a file is never replaced");
        std::fs::write(&from, b"not a video at all, really").unwrap();
        std::fs::remove_file(&to).unwrap();
        assert!(without_place(&from, &to).is_err() && !to.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
