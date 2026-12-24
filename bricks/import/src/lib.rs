//! Copies photos from a card, a phone or a folder. What is there already is
//! left out, no file is ever replaced, and nothing on the card changes.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs::{self, File, FileTimes};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Default)]
pub struct Report {
    /// Where the copies are.
    pub new: Vec<PathBuf>,
    /// How many were there already.
    pub had: usize,
    pub failed: Vec<(PathBuf, String)>,
    /// The drive is full, and the rest was not tried.
    pub full: bool,
}

/// Copies `files` into folders below `to`. `have`: files that are there
/// already, by size. `folder` says which folder a photo goes to, such as
/// `2026/2026-07`. `tell` hears how many files are done.
pub fn bring(
    files: &[PathBuf],
    to: &Path,
    mut have: HashMap<u64, Vec<PathBuf>>,
    folder: impl Fn(&Path) -> PathBuf,
    stop: &AtomicBool,
    tell: impl Fn(usize),
) -> Report {
    // A RAW and its JPEG, or a photo and its short video, belong together: they
    // keep one name and go to one folder.
    let mut shots: BTreeMap<(PathBuf, String), Vec<&PathBuf>> = BTreeMap::new();
    for f in files {
        shots.entry((f.parent().unwrap_or(f).to_owned(), stem(f))).or_default().push(f);
    }
    let mut report = Report::default();
    let mut inside: HashMap<PathBuf, HashMap<String, Vec<PathBuf>>> = HashMap::new();
    let mut done = 0;
    for shot in shots.into_values() {
        let (mut twins, mut fresh) = (Vec::new(), Vec::new());
        for f in shot {
            if stop.load(Ordering::Relaxed) {
                return report;
            }
            match twin(f, &have) {
                Ok(Some(t)) => {
                    twins.push(t);
                    report.had += 1;
                    done += 1;
                }
                Ok(None) => fresh.push(f),
                Err(e) => {
                    report.failed.push((f.clone(), e.to_string()));
                    done += 1;
                }
            }
        }
        tell(done);
        let Some(first) = fresh.first() else { continue };
        let dir = to.join(folder(first));
        let names = inside.entry(dir.clone()).or_insert_with(|| {
            left_over(&dir);
            names(&dir)
        });
        // Some may be there from a moment ago, and nobody knows of them yet.
        let mut there: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        for f in names.get(&stem(first)).into_iter().flatten() {
            if let Ok(m) = fs::metadata(f) {
                there.entry(m.len()).or_default().push(f.clone());
            }
        }
        fresh.retain(|f| match twin(f, &there) {
            Ok(Some(t)) => {
                twins.push(t);
                report.had += 1;
                done += 1;
                false
            }
            _ => true,
        });
        let Some(first) = fresh.first() else { continue };
        let old = first.file_stem().unwrap_or_default().to_owned();
        let name = (1..).map(|n| numbered(&old, n)).find(|n| {
            // Beside its own other half, a file may have the same name.
            names.get(&n.to_string_lossy().to_lowercase()).is_none_or(|all| all.iter().all(|f| twins.contains(f)))
        });
        let Some(name) = name else { continue };
        for f in fresh {
            if stop.load(Ordering::Relaxed) {
                return report;
            }
            let mut file = name.clone();
            if let Some(e) = f.extension() {
                file.push(".");
                file.push(e);
            }
            let file = dir.join(file);
            match copy(f, &file, stop) {
                Ok(size) => {
                    names.entry(stem(&file)).or_default().push(file.clone());
                    have.entry(size).or_default().push(file.clone());
                    report.new.push(file);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return report,
                Err(e) => {
                    report.full = matches!(e.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded);
                    report.failed.push((f.clone(), e.to_string()));
                    if report.full {
                        return report;
                    }
                }
            }
            done += 1;
            tell(done);
        }
    }
    report
}

/// Those of `files` that are surely new: no file in `have` is as large. It
/// doesn't read them, so it is quick, and right nearly always.
pub fn new_ones<'a>(files: &'a [PathBuf], have: &HashMap<u64, Vec<PathBuf>>) -> Vec<&'a PathBuf> {
    files.iter().filter(|f| fs::metadata(f).is_ok_and(|m| !have.contains_key(&m.len()))).collect()
}

fn stem(f: &Path) -> String {
    f.file_stem().unwrap_or_default().to_string_lossy().to_lowercase()
}

fn numbered(name: &OsString, n: u32) -> OsString {
    let mut name = name.clone();
    if n > 1 {
        name.push(format!(" ({n})"));
    }
    name
}

fn names(dir: &Path) -> HashMap<String, Vec<PathBuf>> {
    let mut all: HashMap<_, Vec<_>> = HashMap::new();
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        all.entry(stem(&f.path())).or_default().push(f.path());
    }
    all
}

/// Pieces from a time when Yaad was closed too early.
fn left_over(dir: &Path) {
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = f.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(".yaad-") && name.ends_with(".part") {
            let _ = fs::remove_file(f.path());
        }
    }
}

/// The same file, byte for byte.
fn twin(f: &Path, have: &HashMap<u64, Vec<PathBuf>>) -> io::Result<Option<PathBuf>> {
    let size = fs::metadata(f)?.len();
    for other in have.get(&size).into_iter().flatten() {
        // One that can't be read is not a reason to leave a photo out.
        if same(f, other).unwrap_or(false) {
            return Ok(Some(other.clone()));
        }
    }
    Ok(None)
}

fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (vec![0; 1 << 18], vec![0; 1 << 18]);
    loop {
        let n = fill(&mut a, &mut x)?;
        if n != fill(&mut b, &mut y)? || x[..n] != y[..n] {
            return Ok(false);
        }
        if n < x.len() {
            return Ok(true);
        }
    }
}

/// As much as fits, or up to the end of the file.
fn fill(f: &mut File, to: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < to.len() {
        match f.read(&mut to[n..]) {
            Ok(0) => break,
            Ok(more) => n += more,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// The file has its name only when all of it is there.
fn copy(from: &Path, to: &Path, stop: &AtomicBool) -> io::Result<u64> {
    let dir = to.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let part = dir.join(format!(".yaad-{}.part", std::process::id()));
    let work = || {
        let mut f = File::open(from)?;
        let was = f.metadata()?;
        let mut out = File::create(&part)?;
        let (mut some, mut size) = (vec![0; 1 << 20], 0);
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = fill(&mut f, &mut some)?;
            out.write_all(&some[..n])?;
            size += n as u64;
            if n < some.len() {
                break;
            }
        }
        if size != was.len() {
            return Err(io::Error::other("it ended too early"));
        }
        if let Ok(t) = was.modified() {
            let _ = out.set_times(FileTimes::new().set_modified(t));
        }
        out.sync_all()?;
        if to.exists() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::rename(&part, to)?;
        Ok(size)
    };
    work().inspect_err(|_| _ = fs::remove_file(&part))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn have(dir: &Path) -> HashMap<u64, Vec<PathBuf>> {
        let mut all: HashMap<u64, Vec<PathBuf>> = HashMap::new();
        for f in names(dir).into_values().flatten().filter(|f| f.is_file()) {
            all.entry(fs::metadata(&f).unwrap().len()).or_default().push(f);
        }
        all
    }

    fn card(files: &[(&str, &str)]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let card = tempfile::tempdir().unwrap();
        let mut all = Vec::new();
        for (name, text) in files {
            let f = card.path().join(name);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(&f, text).unwrap();
            all.push(f);
        }
        (card, all)
    }

    fn run(files: &[PathBuf], to: &Path) -> Report {
        bring(files, to, have(&to.join("2026")), |_| "2026".into(), &AtomicBool::new(false), |_| ())
    }

    fn found(to: &Path) -> Vec<String> {
        let mut all: Vec<_> = fs::read_dir(to.join("2026")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    #[test]
    fn brings_each_photo_once() {
        let (_card, files) = card(&[("a/IMG_1.JPG", "one"), ("b/IMG_1.JPG", "two"), ("b/IMG_2.JPG", "one"), ("c/x.JPG", "four")]);
        let to = tempfile::tempdir().unwrap();
        let r = run(&files, to.path());
        assert_eq!((r.new.len(), r.had, r.failed.len()), (3, 1, 0));
        assert_eq!(found(to.path()), ["IMG_1 (2).JPG", "IMG_1.JPG", "x.JPG"]);
        assert_eq!(fs::read_to_string(to.path().join("2026/IMG_1.JPG")).unwrap(), "one");
        let time = |f: &Path| fs::metadata(f).unwrap().modified().unwrap();
        assert_eq!(time(&files[3]), time(&to.path().join("2026/x.JPG")));
        let r = run(&files, to.path());
        assert_eq!((r.new.len(), r.had), (0, 4));
        fs::write(to.path().join("2026/.yaad-1.part"), "half").unwrap();
        let r = bring(&files[3..], to.path(), HashMap::new(), |_| "2026".into(), &AtomicBool::new(false), |_| ());
        assert_eq!((r.new.len(), r.had), (0, 1), "even when nobody has told us of it");
        assert_eq!(found(to.path()).len(), 3);
    }

    #[test]
    fn a_raw_stays_with_its_jpeg() {
        let to = tempfile::tempdir().unwrap();
        let (_one, files) = card(&[("IMG_1.JPG", "another photo")]);
        run(&files, to.path());
        // Not its JPEG, so the pair gets a new name.
        let (_two, files) = card(&[("IMG_1.JPG", "jpeg"), ("IMG_1.CR3", "raw")]);
        run(&files[..1], to.path());
        assert_eq!(found(to.path()), ["IMG_1 (2).JPG", "IMG_1.JPG"]);
        // The JPEG is there: the RAW goes beside it.
        let r = run(&files, to.path());
        assert_eq!((r.new.len(), r.had), (1, 1));
        assert_eq!(found(to.path()).len(), 3);
        assert_eq!(found(to.path())[0], "IMG_1 (2).CR3");
    }

    #[test]
    fn stops_and_leaves_no_pieces() {
        let to = tempfile::tempdir().unwrap();
        let (_card, files) = card(&[("a.JPG", "a"), ("b.JPG", "b"), ("c.JPG", "c")]);
        let stop = AtomicBool::new(false);
        let r = bring(&files, to.path(), HashMap::new(), |_| "2026".into(), &stop, |n| stop.store(n > 0, Ordering::Relaxed));
        assert_eq!(r.new.len(), 1);
        assert_eq!(found(to.path()), ["a.JPG"]);
        assert_eq!(new_ones(&files, &have(&to.path().join("2026"))).len(), 0, "all are as large as one that is there");
    }
}
