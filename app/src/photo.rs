//! From a file to a picture, whatever kind of file it is.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use yaad_edit::{Balance, Edit};
use yaad_scan::{Found, film, raw};
use yaad_thumb::Pixels;

/// How Yaad starts itself to develop one RAW photo.
const DEVELOP: &str = "--develop";
/// And to take a picture out of a video.
const FILM: &str = "--film";
/// And to make a new video from a part of one.
const CUT: &str = "--cut";
/// Enough of the camera's own picture for a window.
const WINDOW: u32 = 1600;

/// Upright, and `size` pixels on the long side if there are as many.
pub fn make(path: &Path, size: u32) -> Result<Pixels, String> {
    if let Some(face) = crate::eyes::square(path, size) {
        return face;
    }
    if let Some(done) = crate::locked::picture(path, size) {
        return done;
    }
    if film::is(path) {
        return of_film(path, size).map(|f| f.2);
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
    if film::is(path) {
        return None;
    }
    let small = yaad_scan::preview(path).and_then(|s| yaad_thumb::upright(&s.jpeg, s.turn, s.shape));
    small.or_else(|| yaad_thumb::hint(path))
}

/// What a file says about itself. A few kinds of video don't, and are asked
/// by playing them.
pub fn read(path: &Path) -> Result<Found, String> {
    yaad_scan::read(path).or_else(|e| {
        if !film::is(path) {
            return Err(e);
        }
        let ((width, height), seconds, _) = of_film(path, 64)?;
        film::found(path, width, height, seconds)
    })
}

/// The picture of a video at this second.
pub fn still(path: &Path, size: u32, at: f64) -> Result<Pixels, String> {
    film_at(path, &format!("{size}@{at}")).map(|f| f.2)
}

/// How large and how long a video is, and a picture out of it.
fn of_film(path: &Path, size: u32) -> Result<((u32, u32), f64, Pixels), String> {
    film_at(path, &size.to_string())
}

fn film_at(path: &Path, size: &str) -> Result<((u32, u32), f64, Pixels), String> {
    // Two at a time: each takes all of the processor that it can get.
    static TWO: [Mutex<()>; 2] = [Mutex::new(()), Mutex::new(())];
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let _turn = TWO[NEXT.fetch_add(1, Ordering::Relaxed) % 2].lock().unwrap_or_else(|e| e.into_inner());
    let (head, img) = other_yaad::<5>(FILM, path, size).ok_or("this video can't be read")?;
    Ok(((head[2], head[3]), f64::from(head[4]) / 1000.0, img))
}

/// What the sensor saw.
pub fn develop(path: &Path, size: u32) -> Result<Pixels, String> {
    crate::locked::whole(path)?;
    static ONE: Mutex<()> = Mutex::new(());
    let _alone = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (_, img) = other_yaad::<2>(DEVELOP, path, &size.to_string()).ok_or("this RAW file can't be developed")?;
    Ok(yaad_thumb::fit(img, size))
}

/// Another Yaad does the work: a broken file can take it down, and its memory
/// goes back at once. It answers with some numbers, of which the first two are
/// the picture's width and height, and the picture.
fn other_yaad<const N: usize>(what: &str, path: &Path, size: &str) -> Option<([u32; N], Pixels)> {
    // Itself, even if an update has put another in its place.
    let mut child = Command::new("/proc/self/exe")
        .arg(what)
        .arg(path)
        .arg(size)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let read = (|| {
        let mut head = [0; N];
        for n in &mut head {
            let mut b = [0; 4];
            out.read_exact(&mut b).ok()?;
            *n = u32::from_le_bytes(b);
        }
        let mut rgb = Vec::new();
        out.read_to_end(&mut rgb).ok()?;
        let img = Pixels::from_raw(head[0], head[1], rgb).filter(|p| p.width() > 0 && p.height() > 0)?;
        Some((head, img))
    })();
    drop(out);
    let _ = child.wait();
    read
}

/// A new video from `part` of one, in seconds, in another Yaad: `tell` hears
/// how much is done. `to` has no ending yet.
pub fn cut(from: &Path, to: &Path, part: (f64, f64), taken: Option<i64>, edit: &Edit, stop: &AtomicBool, tell: impl Fn(f64)) -> Result<(), String> {
    let mut child = Command::new("/proc/self/exe")
        .args([CUT.as_ref(), from.as_os_str(), to.as_os_str()])
        .args([part.0.to_string(), part.1.to_string(), taken.map_or("-".into(), |t| t.to_string()), edit.numbers()])
        // It stops when this end closes, even if this Yaad crashes.
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut leash = child.stdin.take();
    let said = BufReader::new(child.stdout.take().ok_or("no answer")?);
    let (mut why, mut done, over) = (String::new(), false, AtomicBool::new(false));
    std::thread::scope(|s| {
        s.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                if stop.load(Ordering::Relaxed) {
                    leash.take();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        for line in said.lines().map_while(Result::ok) {
            match line.split_once(' ') {
                Some(("part", n)) => tell(n.parse().unwrap_or(0.0)),
                Some(("no", e)) => why = e.to_owned(),
                _ => done = line == "done",
            }
        }
        over.store(true, Ordering::Relaxed);
    });
    let _ = child.wait();
    if done {
        return Ok(());
    }
    // One that crashed can't have cleaned up.
    let _ = std::fs::remove_file(to.with_added_extension("part"));
    Err(if why.is_empty() { "this video can't be read".into() } else { why })
}

fn cut_here(from: &Path, to: &Path, part: (f64, f64), taken: Option<i64>, edit: &Edit) -> bool {
    // Nobody else on this computer has to wait for it.
    crate::gentle::background();
    let stop = AtomicBool::new(false);
    let paint = |w: u32, h: u32, rgb: &[u8]| {
        let Some(img) = Pixels::from_raw(w, h, rgb.to_vec()) else { return (0, 0, Vec::new()) };
        let new = edit.apply(&img, Balance::default());
        (new.width(), new.height(), new.into_raw())
    };
    let plan = yaad_film::Plan { from: part.0, to: part.1, paint: (!edit.is_nothing()).then_some(&paint), taken };
    std::thread::scope(|s| {
        let done = s.spawn(|| yaad_film::cut(from, to, &plan, &stop, |n| println!("part {n:.3}")));
        let mut wait = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        while !done.is_finished() {
            // SAFETY: one descriptor, for as long as the call takes.
            if unsafe { libc::poll(&raw mut wait, 1, 100) } > 0 {
                stop.store(true, Ordering::Relaxed);
                break;
            }
        }
        match done.join() {
            Ok(Ok(_)) => {
                println!("done");
                true
            }
            Ok(Err(e)) => {
                println!("no {}", e.replace('\n', " "));
                false
            }
            Err(_) => false,
        }
    })
}

fn answer(numbers: &[u32], rgb: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let head: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
    out.write_all(&head).and_then(|()| out.write_all(rgb)).and_then(|()| out.flush()).map_err(|e| e.to_string())
}

/// Was Yaad started only for one photo or video? Then do that, and say if it
/// worked.
pub fn only_one() -> Option<bool> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [what, from, to, start, end, taken, edit] = &args[..]
        && what == CUT
    {
        let text = |a: &std::ffi::OsString| a.to_str().map(str::to_owned);
        let number = |a| text(a)?.parse::<f64>().ok();
        let edit = Edit::from_numbers(&text(edit)?)?;
        return Some(cut_here(Path::new(from), Path::new(to), (number(start)?, number(end)?), text(taken)?.parse().ok(), &edit));
    }
    let [what, path, size] = &args[..] else { return None };
    if what != DEVELOP && what != FILM {
        return None;
    }
    let most = |what, n| {
        let l = libc::rlimit { rlim_cur: n, rlim_max: n };
        // SAFETY: the call reads the limit and nothing else.
        unsafe { libc::setrlimit(what, &l) };
    };
    // No reports about a program that was meant to stop.
    most(libc::RLIMIT_CORE, 0);
    let size = size.to_str()?;
    let (size, at) = size.split_once('@').map_or((size, None), |(s, at)| (s, at.parse::<f64>().ok()));
    let (path, size) = (Path::new(path), size.parse().ok()?);
    if what == FILM {
        // A driver may take much of the address space without using it.
        most(libc::RLIMIT_DATA, 4 << 30);
        // SAFETY: it ends this program if a decoder waits for ever.
        unsafe { libc::alarm(25) };
        let wait = Duration::from_secs(12);
        let seen = at.map_or_else(|| yaad_film::look(path, size, wait), |at| yaad_film::still(path, size, at, wait));
        let done = seen.and_then(|f| {
            let (w, h, rgb) = f.picture;
            answer(&[w, h, f.width, f.height, (f.seconds * 1000.0) as u32], &rgb)
        });
        return Some(done.is_ok());
    }
    most(libc::RLIMIT_AS, 4 << 30);
    most(libc::RLIMIT_CPU, 120);
    let done = yaad_raw::develop(path, size as usize).and_then(|p| answer(&[p.width as u32, p.height as u32], &p.rgb));
    Some(done.is_ok())
}
