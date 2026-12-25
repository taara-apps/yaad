//! What Yaad does in the background: one thread keeps up with the folder,
//! another shows photos to the models that are on. Both have their own
//! connection to the library and tell the window when something changed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::Watcher;
use yaad_library::{Library, New};
use yaad_models::{Pack, Session};

use crate::eyes::{self, Eyes};
use crate::gentle;
use crate::get::Set;
use crate::sense::Seer;
use crate::thumbs::SIZE;

pub enum Event {
    /// So many photos are left to measure.
    Measuring(usize),
    /// The library is different now.
    Changed,
    /// Finding photos: true when it begins, false when it's done.
    Scanning(bool),
    /// The folder, or part of it, can't be read.
    Folder(String),
    /// Files that can't be shown because of their names.
    Unnamed(usize),
    /// How many photos a model still has to see. 0: done.
    Learning { model: String, left: usize },
    /// The models wait until the processor has cooled down.
    TooHot,
    /// The search knows more photos.
    Scenes,
    /// A model gave up.
    Trouble { model: String, error: String },
}

enum Files {
    /// Measure how blurry all photos are.
    Measure,
    Folder(PathBuf, bool),
    Touched,
    Quit,
}

enum Learn {
    /// The models that are on, what knows faces, what sees for the search,
    /// and when to wait.
    Models(Vec<Pack>, Option<Eyes>, Option<&'static Set>, Limits),
    /// Somebody said who is who, or (`true`) how alike faces must be.
    Group(bool),
    /// There may be new photos.
    Wake,
    /// Forget what one model said, or all of them. Names of people stay.
    Forget(Option<String>),
    ForgetFaces,
    Quit,
}

pub struct Work {
    files: Sender<Files>,
    learn: Sender<Learn>,
    /// Ends the model's current photo, so an order is heard at once.
    stop: Arc<AtomicBool>,
    learner: std::cell::RefCell<Option<JoinHandle<()>>>,
}

impl Work {
    pub fn start(db: PathBuf, cache: PathBuf, tell: async_channel::Sender<Event>) -> Work {
        let (files, orders) = channel();
        let (learn, lessons) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        {
            let (db, tell, touch, learn) = (db.clone(), tell.clone(), files.clone(), learn.clone());
            let thumbs = cache.join("thumbs");
            std::thread::spawn(move || {
                gentle::background();
                match Library::open(&db).and_then(|l| l.in_a_hurry().map(|()| l)) {
                    Ok(lib) => keep_up(lib, &thumbs, &orders, touch, &learn, &tell),
                    Err(e) => drop(say(&tell, Event::Folder(e.to_string()))),
                }
            });
        }
        let stopped = stop.clone();
        let learner = std::thread::spawn(move || {
            gentle::background();
            if let Ok(lib) = Library::open(&db).and_then(|l| l.in_a_hurry().map(|()| l)) {
                Learner { lib, tell, stop: stopped, photo: cache.join("for-models.jpg"), thumbs: cache.join("thumbs"), broken: HashSet::new() }.run(&lessons);
            }
        });
        Work { files, learn, stop, learner: Some(learner).into() }
    }

    pub fn folder(&self, folder: &Path, watch: bool) {
        let _ = self.files.send(Files::Folder(folder.to_owned(), watch));
    }

    /// Somebody wants to know which photos are blurry.
    pub fn measure(&self) {
        let _ = self.files.send(Files::Measure);
    }

    pub fn models(&self, on: Vec<Pack>, eyes: Option<Eyes>, sense: Option<&'static Set>, limits: Limits) {
        self.order(Learn::Models(on, eyes, sense, limits));
    }

    /// Put the faces in groups again; `anew`: from the beginning.
    pub fn group(&self, anew: bool) {
        self.order(Learn::Group(anew));
    }

    pub fn forget_faces(&self) {
        self.order(Learn::ForgetFaces);
    }

    /// The system saves power, or no longer does.
    pub fn rest(&self, on: bool) {
        gentle::rest(on);
        let _ = self.learn.send(Learn::Wake);
    }

    pub fn forget(&self, model: Option<&str>) {
        self.order(Learn::Forget(model.map(str::to_owned)));
    }

    fn order(&self, o: Learn) {
        let _ = self.learn.send(o);
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Stop, and take the models' programs along.
    pub fn quit(&self) {
        let _ = self.files.send(Files::Quit);
        self.order(Learn::Quit);
        if let Some(t) = self.learner.take() {
            let start = Instant::now();
            while !t.is_finished() && start.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// False when the window is gone.
fn say(tell: &async_channel::Sender<Event>, e: Event) -> bool {
    tell.send_blocking(e).is_ok()
}

// ------------------------------------------------------------ the folder

fn keep_up(
    mut lib: Library,
    thumbs: &Path,
    orders: &Receiver<Files>,
    touch: Sender<Files>,
    learn: &Sender<Learn>,
    tell: &async_channel::Sender<Event>,
) {
    let mut folder = PathBuf::new();
    // Held for as long as it should watch.
    let mut _watcher = None;
    let (mut watched, mut state) = (false, Place::Gone);
    // Photos to measure when there is nothing else to do.
    let mut todo: Vec<yaad_library::Photo> = Vec::new();
    let mut told = Instant::now();
    loop {
        // A folder that isn't there can't be watched, and a disk that is
        // plugged in makes no event: look for it now and then.
        let order = if !todo.is_empty() {
            match orders.try_recv() {
                Ok(o) => o,
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => {
                    let some: Vec<_> = todo.drain(todo.len().saturating_sub(32)..).collect();
                    blur(&mut lib, thumbs, &some);
                    // Not each time: the page is drawn again for it.
                    if todo.len() % 256 < 32 {
                        say(tell, Event::Measuring(todo.len()));
                    }
                    if todo.is_empty() || told.elapsed() > Duration::from_secs(5) {
                        say(tell, Event::Changed);
                        told = Instant::now();
                    }
                    continue;
                }
            }
        } else if watched && state != Place::Filled {
            match orders.recv_timeout(Duration::from_secs(5)) {
                Ok(o) => o,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) if place(&folder) == state => continue,
                Err(RecvTimeoutError::Timeout) => Files::Folder(folder.clone(), true),
            }
        } else {
            let Ok(o) = orders.recv() else { return };
            o
        };
        match order {
            Files::Quit => return,
            Files::Measure => {
                todo = unmeasured(&lib, thumbs, true).unwrap_or_default();
                continue;
            }
            Files::Folder(f, watch) => {
                (folder, watched) = (f, watch);
                _watcher = if watch { watch_folder(&folder, touch.clone()) } else { None };
            }
            Files::Touched => {
                // A copy of many photos is many events: wait until it's quiet.
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(20) {
                    match orders.recv_timeout(Duration::from_millis(1200)) {
                        Ok(Files::Touched) => {}
                        Ok(Files::Measure) => todo = unmeasured(&lib, thumbs, true).unwrap_or_default(),
                        Ok(Files::Folder(f, watch)) => {
                            (folder, watched) = (f, watch);
                            _watcher = if watch { watch_folder(&folder, touch.clone()) } else { None };
                        }
                        Ok(Files::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                }
            }
        }
        state = place(&folder);
        say(tell, Event::Scanning(true));
        if let Err(e) = scan(&mut lib, &folder, tell).and_then(|()| name(&mut lib, tell)).and_then(|()| look(&mut lib, thumbs, tell)) {
            say(tell, Event::Folder(e));
        }
        if !say(tell, Event::Scanning(false)) {
            return;
        }
        let _ = learn.send(Learn::Wake);
        for p in unmeasured(&lib, thumbs, false).unwrap_or_default() {
            if !todo.iter().any(|t| t.id == p.id) {
                todo.push(p);
            }
        }
        // The watcher of a folder that went away watches nothing.
        if state == Place::Gone {
            _watcher = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Gone,
    Empty,
    Filled,
}

fn place(folder: &Path) -> Place {
    match std::fs::read_dir(folder) {
        Err(_) => Place::Gone,
        Ok(mut d) => if d.next().is_some() { Place::Filled } else { Place::Empty },
    }
}

/// Files that have another name or place now, with the old one before it.
/// The size and the time of change stay when a file moves.
fn moves(files: Vec<(String, u64, i64)>, found: &[PathBuf]) -> Vec<(String, String)> {
    let known: HashSet<&str> = files.iter().map(|f| f.0.as_str()).collect();
    let new: Vec<&str> = found.iter().filter_map(|p| p.to_str()).filter(|p| !known.contains(p)).collect();
    if new.is_empty() {
        return Vec::new();
    }
    let mut lost: HashMap<(u64, i64), Vec<&str>> = HashMap::new();
    for (path, size, modified) in files.iter().filter(|f| !Path::new(&f.0).exists()) {
        lost.entry((*size, *modified)).or_default().push(path);
    }
    let name = |p: &str| Path::new(p).file_name().map(ToOwned::to_owned);
    let mut moved = Vec::new();
    // Those that kept their name first: they are the surest.
    for sure in [true, false] {
        for to in &new {
            if moved.iter().any(|(_, t)| t == to) {
                continue;
            }
            let Some(l) = yaad_scan::stamp(Path::new(to)).ok().and_then(|s| lost.get_mut(&s)) else { continue };
            let at = if sure { l.iter().position(|f| name(f) == name(to)) } else { (l.len() == 1).then_some(0) };
            if let Some(at) = at {
                moved.push((l.remove(at).to_owned(), (*to).to_owned()));
            }
        }
    }
    moved
}

fn watch_folder(folder: &Path, touch: Sender<Files>) -> Option<notify::RecommendedWatcher> {
    let mut w = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        use notify::EventKind::{Access, Modify};
        use notify::event::ModifyKind::Metadata;
        // Looking at a photo isn't changing it.
        let labels = |p: &std::path::PathBuf| p.extension().is_some_and(|e| e == "xmp");
        if e.is_ok_and(|e| !matches!(e.kind, Access(_) | Modify(Metadata(_))) && !e.paths.iter().all(labels)) {
            let _ = touch.send(Files::Touched);
        }
    })
    .ok()?;
    w.watch(folder, notify::RecursiveMode::Recursive).ok()?;
    Some(w)
}

/// What the library keeps of a file.
pub fn new(f: yaad_scan::Found, path: String) -> New {
    New {
        path,
        size: f.size,
        modified: f.modified,
        taken: f.taken,
        width: f.width,
        height: f.height,
        place: f.place,
        camera: f.camera,
        exposure: f.exposure,
        length: f.length,
    }
}

/// Bring the library up to date with the folder.
fn scan(lib: &mut Library, folder: &Path, tell: &async_channel::Sender<Event>) -> Result<(), String> {
    let say_db = |e: yaad_library::Error| e.to_string();
    let (found, trouble) = yaad_scan::walk(folder);
    let moved = moves(lib.files().map_err(say_db)?, &found);
    if !moved.is_empty() {
        lib.moved(&moved).map_err(say_db)?;
        say(tell, Event::Changed);
    }
    let mut known = lib.known().map_err(say_db)?;
    let mut fresh = Vec::new();
    let (mut unnamed, mut told) = (0, None::<Instant>);
    for path in found {
        // Names that aren't UTF-8 can't be remembered yet.
        let Some(name) = path.to_str() else {
            unnamed += 1;
            continue;
        };
        let before = known.remove(name);
        if before.is_some() && before == yaad_scan::stamp(&path).ok() {
            continue;
        }
        match crate::photo::read(&path) {
            Ok(f) => fresh.push(new(f, name.to_owned())),
            Err(e) => eprintln!("yaad: {name}: {e}"),
        }
        if fresh.len() == 200 {
            lib.put(&fresh).map_err(say_db)?;
            fresh.clear();
            // The window reads everything again each time.
            if told.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
                say(tell, Event::Changed);
                told = Some(Instant::now());
            }
        }
    }
    say(tell, Event::Unnamed(unnamed));
    lib.put(&fresh).map_err(say_db)?;
    // Only a complete listing can say that a photo is gone.
    let gone: Vec<String> = known.into_keys().collect();
    if trouble.is_none() && !gone.is_empty() {
        lib.gone(&gone).map_err(say_db)?;
    }
    if told.is_some() || !fresh.is_empty() || !gone.is_empty() {
        say(tell, Event::Changed);
    }
    trouble.map_or(Ok(()), Err)
}

/// The other files of a shot: the first says enough about it.
fn doubles(lib: &Library) -> Result<HashSet<String>, yaad_library::Error> {
    let known = lib.lengths()?;
    let files: Vec<_> = known.iter().map(|k| (k.0.as_str(), k.1)).collect();
    Ok(yaad_scan::shots(&files).into_iter().flat_map(|s| s.into_iter().skip(1)).map(|i| known[i].0.clone()).collect())
}

/// What the places are called where photos were taken.
fn name(lib: &mut Library, tell: &async_channel::Sender<Event>) -> Result<(), String> {
    let new = lib.unnamed().map_err(|e| e.to_string())?;
    if new.is_empty() {
        return Ok(());
    }
    // Only opened when there is something to look up.
    let towns = yaad_place::Towns::open();
    let spots: Vec<_> = new.iter().map(|(id, at)| (*id, towns.at(at.0, at.1).as_ref().map(crate::places::write).unwrap_or_default())).collect();
    lib.set_spots(&spots).map_err(|e| e.to_string())?;
    say(tell, Event::Changed);
    Ok(())
}

/// Colours, sharpness and likeness, for photos that don't have them.
fn look(lib: &mut Library, thumbs: &Path, tell: &async_channel::Sender<Event>) -> Result<(), String> {
    let doubles = doubles(lib).map_err(|e| e.to_string())?;
    let new: Vec<_> = lib
        .photos()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|p| p.hash.is_none() && !doubles.contains(&p.file.path))
        .collect();
    let side = yaad_tidy::SIDE as u32;
    let mut told = Instant::now();
    // Half of the processor stays free for everything else.
    let hands = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 4));
    let next = AtomicUsize::new(0);
    let (send, seen) = std::sync::mpsc::sync_channel(64);
    std::thread::scope(|s| {
        for _ in 0..hands {
            let (send, next, new) = (send.clone(), &next, &new);
            s.spawn(move || {
                while let Some(p) = new.get(next.fetch_add(1, Ordering::Relaxed)) {
                    gentle::wait();
                    let path = Path::new(&p.file.path);
                    // The camera's own small copy is enough for this, and saves
                    // the work of decoding millions of pixels.
                    // A file that can't be decoded is tried again next time.
                    let small = || match p.file.length {
                        // The window needs that one, too, and it's more work.
                        Some(_) => yaad_thumb::make(&yaad_thumb::cached(thumbs, path, p.file.modified, SIZE, crate::photo::make)?, SIZE),
                        None => crate::photo::make(path, side * 2),
                    };
                    let Some(img) = crate::photo::first(path).or_else(|| small().ok()) else { continue };
                    let look = yaad_tidy::look(&yaad_thumb::sample(&img, side, side));
                    if look.is_some_and(|l| send.send((p.id, l)).is_err()) {
                        return;
                    }
                }
            });
        }
        drop(send);
        for (id, l) in seen {
            lib.set_look(id, l.hash, l.sharpness, &l.colours).map_err(|e| e.to_string())?;
            if told.elapsed() > Duration::from_secs(5) {
                say(tell, Event::Changed);
                told = Instant::now();
            }
        }
        Ok::<(), String>(())
    })?;
    if !new.is_empty() {
        say(tell, Event::Changed);
    }
    Ok(())
}

/// The photos of which nobody knows yet how blurry they are. This needs a
/// larger copy than the other looks, which is much work for a large library.
/// Until somebody opens Clean Up, `all` is false: then it's only those that
/// have such a copy already. The newest are at the end, and measured first.
fn unmeasured(lib: &Library, thumbs: &Path, all: bool) -> Result<Vec<yaad_library::Photo>, yaad_library::Error> {
    let doubles = doubles(lib)?;
    let new = lib.photos()?.into_iter().filter(|p| p.blur.is_none() && p.file.length.is_none() && !doubles.contains(&p.file.path)).rev();
    Ok(new.filter(|p| all || yaad_thumb::place(thumbs, Path::new(&p.file.path), p.file.modified, SIZE).exists()).collect())
}

/// Measures these. No copies are kept for it.
fn blur(lib: &mut Library, thumbs: &Path, some: &[yaad_library::Photo]) {
    let one = |p: &yaad_library::Photo| {
        gentle::wait();
        let path = Path::new(&p.file.path);
        let copy = yaad_thumb::place(thumbs, path, p.file.modified, SIZE);
        let img = if copy.exists() { yaad_thumb::make(&copy, SIZE) } else { crate::photo::make(path, SIZE) }.ok()?;
        Some((p.id, yaad_tidy::blur(&img, img.width() as usize).unwrap_or(-1.0)))
    };
    // One at a time: a large RAW file takes much memory, and nobody waits.
    let done: Vec<_> = some.iter().filter_map(one).collect();
    if let Err(e) = lib.set_blur(&done) {
        eprintln!("yaad: {e}");
    }
}

// ------------------------------------------------------------ the models

/// The number, the file, when it changed, and the shape.
type Photo = (i64, String, i64, f64);

struct Learner {
    lib: Library,
    tell: async_channel::Sender<Event>,
    stop: Arc<AtomicBool>,
    /// The copy the model gets to see.
    photo: PathBuf,
    thumbs: PathBuf,
    /// Files that can't be read: the number, and when it changed.
    broken: HashSet<(i64, i64)>,
}

impl Learner {
    /// A copy with as many pixels as the model reads, and no more.
    fn copy(&self, m: &Pack, path: &Path, modified: i64, shape: f64) -> Result<PathBuf, String> {
        let side = m.side(shape).unwrap_or(1600);
        if side <= SIZE {
            // The window needs that one, too.
            return yaad_thumb::cached(&self.thumbs, path, modified, SIZE, crate::photo::make);
        }
        yaad_thumb::save(&crate::photo::make(path, side)?, &self.photo)?;
        Ok(self.photo.clone())
    }

    fn run(&mut self, orders: &Receiver<Learn>) {
        let (mut eyes, mut sense) = (None, None);
        let (mut models, mut limits) = (Vec::new(), Limits { plugged: true, cool: true, threads: 1 });
        let mut waiting = false;
        loop {
            // While waiting for the charger, look again each minute.
            let order = match waiting {
                true => orders.recv_timeout(Duration::from_secs(60)),
                false => orders.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            self.stop.store(false, Ordering::Relaxed);
            let mut next = order.ok();
            if next.is_none() && !waiting {
                return;
            }
            let mut group = None;
            while let Some(o) = next {
                match o {
                    Learn::Quit => return,
                    Learn::Wake => {}
                    Learn::Models(on, e, s, l) => (models, eyes, sense, limits) = (on, e, s, l),
                    Learn::Group(anew) => group = Some(anew || group == Some(true)),
                    Learn::ForgetFaces => {
                        if let Err(e) = self.lib.forget_faces() {
                            eprintln!("yaad: couldn't forget: {e}");
                        }
                        say(&self.tell, Event::Changed);
                    }
                    Learn::Forget(m) => {
                        if let Err(e) = self.lib.forget(m.as_deref()) {
                            eprintln!("yaad: couldn't forget: {e}");
                        }
                        say(&self.tell, Event::Changed);
                    }
                }
                next = orders.try_recv().ok();
            }
            // Somebody waits for this, and it's little work.
            if let Some((anew, eyes)) = group.zip(eyes) {
                self.group(&eyes, anew);
            }
            let any = !models.is_empty() || eyes.is_some() || sense.is_some();
            waiting = any && later(limits.plugged);
            if waiting {
                continue;
            }
            let done = [
                eyes.map(|e| ("People", self.faces(&e, limits))),
                sense.filter(|_| !self.stop.load(Ordering::Relaxed)).map(|s| ("Search", self.scenes(s, limits))),
            ];
            for (model, done) in done.into_iter().flatten() {
                if let Err(error) = done {
                    say(&self.tell, Event::Trouble { model: model.into(), error });
                }
                say(&self.tell, Event::Learning { model: model.into(), left: 0 });
            }
            for m in &models {
                if self.stop.load(Ordering::Relaxed) {
                    break;
                }
                if let Err(error) = self.show(m, limits) {
                    say(&self.tell, Event::Trouble { model: m.name.clone(), error });
                }
                say(&self.tell, Event::Learning { model: m.name.clone(), left: 0 });
            }
            waiting = any && later(limits.plugged);
        }
    }

    fn group(&mut self, eyes: &Eyes, anew: bool) {
        if let Err(e) = eyes::group(&mut self.lib, eyes, anew) {
            eprintln!("yaad: faces: {e}");
        }
        say(&self.tell, Event::Changed);
    }

    /// Is it time to stop? Waits first while the processor is too hot, and
    /// then says so in `cooled`.
    fn enough(&self, limits: Limits, cooled: &mut bool) -> bool {
        if limits.cool && hot(false) {
            say(&self.tell, Event::TooHot);
            while hot(true) && !self.stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(1));
            }
            *cooled = true;
        }
        self.stop.load(Ordering::Relaxed) || later(limits.plugged)
    }

    /// Look for faces in photos that weren't looked at yet.
    fn faces(&mut self, eyes: &Eyes, limits: Limits) -> Result<(), String> {
        let mut open = None;
        let id = eyes.pair.set.id;
        let one = |me: &mut Learner, (photo, path, ..): &Photo| {
            let open = ready(&mut open, || eyes::Open::new(eyes.pair, limits.threads))?;
            let Ok(copy) = eyes::Open::copy(Path::new(path)) else { return Ok(false) };
            let found = open.look(&copy)?;
            // The photo may have left the library meanwhile.
            drop(me.lib.set_faces(*photo, id, &found));
            Ok(true)
        };
        self.each("People", id, limits, one, |me| me.group(eyes, false))
    }

    /// Remember what photos are about, for the search.
    fn scenes(&mut self, set: &'static Set, limits: Limits) -> Result<(), String> {
        let mut seer = None;
        let one = |me: &mut Learner, (photo, path, modified, _): &Photo| {
            let seer = ready(&mut seer, || Seer::new(set, limits.threads))?;
            // The window needs that copy, too.
            let Ok(copy) = yaad_thumb::cached(&me.thumbs, Path::new(path), *modified, SIZE, crate::photo::make) else { return Ok(false) };
            let about = seer.look(&copy)?;
            drop(me.lib.set_meaning(*photo, set.id, &about));
            Ok(true)
        };
        self.each("Search", set.id, limits, one, |me| {
            say(&me.tell, Event::Scenes);
        })
    }

    /// Goes through the photos that `source` hasn't seen, newest first. `show`
    /// is called soon, then less and less often, and at the end. `one` says
    /// false when the file can't be read: a computer without the codec for a
    /// phone's videos has hundreds of those, and the model can't help it.
    fn each(
        &mut self,
        name: &str,
        source: &str,
        limits: Limits,
        mut one: impl FnMut(&mut Learner, &Photo) -> Result<bool, String>,
        show: impl Fn(&mut Learner),
    ) -> Result<(), String> {
        let doubles = doubles(&self.lib).map_err(|e| e.to_string())?;
        let mut new = self.lib.unseen(source).map_err(|e| e.to_string())?;
        // Those that can't be read are tried again when Yaad starts.
        new.retain(|p| !doubles.contains(&p.1) && !self.broken.contains(&(p.0, p.2)));
        let (mut told, mut shown, mut every) = (None::<Instant>, Instant::now(), 10);
        let (mut cooled, mut failed, mut done) = (false, 0, 0);
        for (n, photo) in new.iter().enumerate() {
            if self.enough(limits, &mut cooled) {
                break;
            }
            if std::mem::take(&mut cooled) || told.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
                say(&self.tell, Event::Learning { model: name.into(), left: new.len() - n });
                told = Some(Instant::now());
            }
            match one(self, photo) {
                Ok(true) => (failed, done) = (0, done + 1),
                Ok(false) => drop(self.broken.insert((photo.0, photo.2))),
                Err(e) => {
                    failed += 1;
                    // A model can fail at one photo, but not at so many.
                    if failed == 20 {
                        return Err(e);
                    }
                }
            }
            if shown.elapsed() > Duration::from_secs(every) {
                show(self);
                every = (every * 2).min(300);
                shown = Instant::now();
            }
        }
        if done > 0 {
            show(self);
        }
        Ok(())
    }

    /// Show a model the photos it hasn't seen.
    fn show(&mut self, m: &Pack, limits: Limits) -> Result<(), String> {
        let doubles = doubles(&self.lib).map_err(|e| e.to_string())?;
        let mut new = self.lib.unseen(&m.id).map_err(|e| e.to_string())?;
        new.retain(|p| !doubles.contains(&p.1));
        let mut session = None;
        let mut failed = 0;
        let mut told = Instant::now();
        let mut cooled = false;
        for (n, (id, path, modified, shape)) in new.iter().enumerate() {
            if self.enough(limits, &mut cooled) {
                break;
            }
            if n == 0 || std::mem::take(&mut cooled) || told.elapsed() > Duration::from_secs(3) {
                say(&self.tell, Event::Learning { model: m.name.clone(), left: new.len() - n });
                if n > 0 {
                    say(&self.tell, Event::Changed);
                }
                told = Instant::now();
            }
            let Ok(copy) = self.copy(m, Path::new(path), *modified, *shape) else { continue };
            let s = match &mut session {
                Some(s) => s,
                None => session.insert(Session::open(m, limits.threads)?),
            };
            match s.look(&copy, Duration::from_secs(300), &self.stop) {
                Ok(a) => {
                    failed = 0;
                    let mut said: Vec<(&str, &str)> = a.tags.iter().map(|t| ("thing", &**t)).collect();
                    for (kind, value) in [("caption", &a.caption), ("text", &a.text)] {
                        if !value.is_empty() {
                            said.push((kind, value));
                        }
                    }
                    // The photo may have left the library meanwhile.
                    let _ = self.lib.learn(*id, &m.id, &said);
                }
                Err(_) if self.stop.load(Ordering::Relaxed) => break,
                Err(e) => {
                    session = None;
                    failed += 1;
                    if failed == 3 {
                        let _ = std::fs::remove_file(&self.photo);
                        return Err(e);
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&self.photo);
        if !new.is_empty() {
            say(&self.tell, Event::Changed);
        }
        Ok(())
    }
}

/// A network is opened only when there is a photo for it. If it can't be, that
/// is said at once and not for each photo.
fn ready<T>(kept: &mut Option<T>, open: impl FnOnce() -> Result<T, String>) -> Result<&mut T, String> {
    if kept.is_none() {
        *kept = Some(open()?);
    }
    kept.as_mut().ok_or_else(String::new)
}

/// When and how hard the models may work.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Only while the charger is in.
    pub plugged: bool,
    /// Not while the processor is hot.
    pub cool: bool,
    /// How many parts of the processor.
    pub threads: usize,
}

/// Is this a bad time for the models?
fn later(plugged: bool) -> bool {
    gentle::resting() || (plugged && !yaad_choose::plugged_in())
}

/// Is the processor too hot for more work, or, if it was, still?
fn hot(was: bool) -> bool {
    yaad_choose::Heat::here().is_some_and(|h| h.pause(was))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renamed_photos_are_known_again() {
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str| d.path().join(n).to_str().unwrap().to_owned();
        std::fs::create_dir(at("trip")).unwrap();
        std::fs::write(at("trip/a.jpg"), b"one").unwrap();
        std::fs::write(at("copy.jpg"), b"copy").unwrap();
        std::fs::write(at("here.jpg"), b"copy").unwrap();
        let stamp = |n: &str| yaad_scan::stamp(Path::new(&at(n))).unwrap();
        let (a, c) = (stamp("trip/a.jpg"), stamp("here.jpg"));
        let files = vec![(at("old/a.jpg"), a.0, a.1), (at("here.jpg"), c.0, c.1)];
        let found: Vec<PathBuf> = ["trip/a.jpg", "copy.jpg", "here.jpg"].iter().map(|n| at(n).into()).collect();
        // A copy is a new photo: the first one is still there.
        assert_eq!(moves(files, &found), [(at("old/a.jpg"), at("trip/a.jpg"))]);
    }

    #[test]
    fn files_that_cannot_be_read_do_not_stop_a_model() {
        let d = tempfile::tempdir().unwrap();
        let mut lib = Library::open(&d.path().join("library.db")).unwrap();
        // The newest come first: 25 videos without a codec, then the photos.
        let file = |n: i64| New {
            path: format!("/{n}"),
            size: 1,
            modified: n,
            taken: format!("2026-01-{:02} 10:00:00", n + 1),
            width: 4,
            height: 3,
            length: (n >= 5).then_some(1.0),
            ..New::default()
        };
        lib.put(&(0..30).map(file).collect::<Vec<_>>()).unwrap();
        let (tell, _heard) = async_channel::unbounded();
        let (photo, thumbs) = (d.path().join("photo.jpg"), d.path().join("thumbs"));
        let mut l = Learner { lib, tell, stop: Arc::default(), photo, thumbs, broken: HashSet::new() };
        let limits = Limits { plugged: false, cool: false, threads: 1 };
        let mut seen = Vec::new();
        l.each("Test", "@test", limits, |_, p| {
            seen.push(p.2);
            Ok(p.2 < 5)
        }, |_| ()).unwrap();
        assert_eq!(seen.len(), 30);
        // They are left alone until Yaad starts again.
        seen.clear();
        l.each("Test", "@test", limits, |_, p| {
            seen.push(p.2);
            Ok(true)
        }, |_| ()).unwrap();
        assert_eq!(seen, [4, 3, 2, 1, 0]);
        // A model that fails at everything does stop.
        l.broken.clear();
        let mut asked = 0;
        let done = l.each("Test", "@test", limits, |_, _| {
            asked += 1;
            Err("no".into())
        }, |_| ());
        assert_eq!((done, asked), (Err("no".into()), 20));
    }
}
