//! From a file to a picture, whatever kind of file it is.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;

use yaad_scan::raw;
use yaad_thumb::Pixels;

/// How Yaad starts itself to develop one RAW photo.
const DEVELOP: &str = "--develop";
/// Enough of the camera's own picture for a window.
const WINDOW: u32 = 1600;

/// Upright, and `size` pixels on the long side if there are as many.
pub fn make(path: &Path, size: u32) -> Result<Pixels, String> {
    if let Some(face) = crate::eyes::square(path, size) {
        return face;
    }
    if raw::is(path) { of_raw(path, size) } else { yaad_thumb::make(path, size) }
}

/// The camera's own picture, if it's good enough. It's there much sooner,
/// and it looks as the camera showed it.
fn of_raw(path: &Path, size: u32) -> Result<Pixels, String> {
    let mut r = raw::look(path, false)?;
    let need = |r: &raw::Raw| if size <= WINDOW * 2 { size.min(WINDOW) } else { size.min(r.width.max(r.height) / 2) };
    let best = |r: &raw::Raw| {
        let mut whole = r.pictures.iter().filter(|p| r.whole(p));
        let last = whole.clone().next_back();
        whole.find(|p| p.long() >= size).or(last).copied()
    };
    if best(&r).is_none_or(|p| p.long() < need(&r)) {
        r = raw::look(path, true)?;
    }
    let inside = best(&r);
    let camera = |p: raw::Inside| yaad_thumb::inside(path, p.from, p.turn, size);
    match inside {
        Some(p) if p.long() >= need(&r) => camera(p).or_else(|_| develop(path, size)),
        // A small one is better than none.
        _ => develop(path, size).or_else(|e| camera(inside.or(r.pictures.last().copied()).ok_or(e)?)),
    }
}

/// A soft first picture, if the file has one at hand.
pub fn first(path: &Path) -> Option<Pixels> {
    let small = yaad_scan::preview(path).and_then(|s| yaad_thumb::upright(&s.jpeg, s.turn, s.shape));
    small.or_else(|| yaad_thumb::hint(path))
}

/// What the sensor saw. Another Yaad does the work: a broken file can take
/// it down, and its memory goes back at once.
pub fn develop(path: &Path, size: u32) -> Result<Pixels, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _alone = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // Itself, even if an update has put another in its place.
    let mut child = Command::new("/proc/self/exe")
        .arg(DEVELOP)
        .arg(path)
        .arg(size.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("no answer")?;
    let read = (|| {
        let mut head = [0; 8];
        out.read_exact(&mut head).ok()?;
        let side = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
        let (w, h) = (side(0), side(4));
        let mut rgb = Vec::new();
        out.read_to_end(&mut rgb).ok()?;
        Pixels::from_raw(w, h, rgb).filter(|p| p.width() > 0 && p.height() > 0)
    })();
    drop(out);
    let _ = child.wait();
    Ok(yaad_thumb::fit(read.ok_or("this RAW file can't be developed")?, size))
}

/// Was Yaad started only to develop a photo? Then do that, and say if it
/// worked.
pub fn only_develop() -> Option<bool> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [what, path, size] = &args[..] else { return None };
    if what != DEVELOP {
        return None;
    }
    let most = |what, n| {
        let l = libc::rlimit { rlim_cur: n, rlim_max: n };
        // SAFETY: the call reads the limit and nothing else.
        unsafe { libc::setrlimit(what, &l) };
    };
    most(libc::RLIMIT_AS, 4 << 30);
    most(libc::RLIMIT_CPU, 120);
    // No reports about a program that was meant to stop.
    most(libc::RLIMIT_CORE, 0);
    let size = size.to_str().and_then(|s| s.parse().ok())?;
    let done = yaad_raw::develop(path.as_ref(), size).and_then(|p| {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let head = [(p.width as u32).to_le_bytes(), (p.height as u32).to_le_bytes()].concat();
        out.write_all(&head).and_then(|()| out.write_all(&p.rgb)).and_then(|()| out.flush()).map_err(|e| e.to_string())
    });
    Some(done.is_ok())
}
