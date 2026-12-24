//! What Yaad does in the background: one thread keeps up with the folder,
//! another shows photos to the models that are on. Both have their own
//! connection to the library and tell the window when something changed.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::Watcher;
use yaad_library::{Library, New};
use yaad_models::{Pack, Session};

use crate::gentle;

pub enum Event {
    /// The library is different now.
    Changed,
    /// Finding photos: true when it begins, false when it's done.
    Scanning(bool),
    /// The folder, or part of it, can't be read.
    Folder(String),
    /// How many photos a model still has to see. 0: done.
    Learning { model: String, left: usize },
    /// A model gave up.
    Trouble { model: String, error: String },
}

enum Files {
    Folder(PathBuf, bool),
    Touched,
    Quit,
}

enum Learn {
    /// The models that are on, and whether to wait for the charger.
    Models(Vec<Pack>, bool),
    /// There may be new photos.
    Wake,
    /// Forget what one model said, or all of them.
    Forget(Option<String>),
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
            std::thread::spawn(move || {
                gentle::background();
                match Library::open(&db).and_then(|l| l.in_a_hurry().map(|()| l)) {
                    Ok(lib) => keep_up(lib, &orders, touch, &learn, &tell),
                    Err(e) => drop(say(&tell, Event::Folder(e.to_string()))),
                }
            });
        }
        let stopped = stop.clone();
        let learner = std::thread::spawn(move || {
            gentle::background();
            if let Ok(lib) = Library::open(&db).and_then(|l| l.in_a_hurry().map(|()| l)) {
                Learner { lib, tell, stop: stopped, photo: cache.join("for-models.jpg") }.run(&lessons);
            }
        });
        Work { files, learn, stop, learner: Some(learner).into() }
    }

    pub fn folder(&self, folder: &Path, watch: bool) {
        let _ = self.files.send(Files::Folder(folder.to_owned(), watch));
    }

    pub fn models(&self, on: Vec<Pack>, plugged: bool) {
        self.order(Learn::Models(on, plugged));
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
    orders: &Receiver<Files>,
    touch: Sender<Files>,
    learn: &Sender<Learn>,
    tell: &async_channel::Sender<Event>,
) {
    let mut folder = PathBuf::new();
    let mut watcher = None;
    while let Ok(order) = orders.recv() {
        match order {
            Files::Quit => return,
            Files::Folder(f, watch) => {
                folder = f;
                watcher = if watch { watch_folder(&folder, touch.clone()) } else { None };
            }
            Files::Touched => {
                // A copy of many photos is many events: wait until it's quiet.
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(20) {
                    match orders.recv_timeout(Duration::from_millis(1200)) {
                        Ok(Files::Touched) => {}
                        Ok(Files::Folder(f, watch)) => {
                            folder = f;
                            watcher = if watch { watch_folder(&folder, touch.clone()) } else { None };
                        }
                        Ok(Files::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                }
            }
        }
        say(tell, Event::Scanning(true));
        if let Err(e) = scan(&mut lib, &folder, tell).and_then(|()| look(&mut lib, tell)) {
            say(tell, Event::Folder(e));
        }
        if !say(tell, Event::Scanning(false)) {
            return;
        }
        let _ = learn.send(Learn::Wake);
    }
    drop(watcher);
}

fn watch_folder(folder: &Path, touch: Sender<Files>) -> Option<notify::RecommendedWatcher> {
    let mut w = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
        use notify::EventKind::{Access, Modify};
        use notify::event::ModifyKind::Metadata;
        // Looking at a photo isn't changing it.
        if e.is_ok_and(|e| !matches!(e.kind, Access(_) | Modify(Metadata(_)))) {
            let _ = touch.send(Files::Touched);
        }
    })
    .ok()?;
    w.watch(folder, notify::RecursiveMode::Recursive).ok()?;
    Some(w)
}

/// Bring the library up to date with the folder.
fn scan(lib: &mut Library, folder: &Path, tell: &async_channel::Sender<Event>) -> Result<(), String> {
    let say_db = |e: yaad_library::Error| e.to_string();
    let mut known = lib.known().map_err(say_db)?;
    let (found, trouble) = yaad_scan::walk(folder);
    let mut fresh = Vec::new();
    for path in found {
        // Names that aren't UTF-8 can't be remembered yet.
        let Some(name) = path.to_str() else { continue };
        let before = known.remove(name);
        if before.is_some() && before == yaad_scan::stamp(&path).ok() {
            continue;
        }
        match yaad_scan::read(&path) {
            Ok(f) => fresh.push(New {
                path: name.to_owned(),
                size: f.size,
                modified: f.modified,
                taken: f.taken,
                width: f.width,
                height: f.height,
                place: f.place,
                camera: f.camera,
                exposure: f.exposure,
            }),
            Err(e) => eprintln!("yaad: {name}: {e}"),
        }
        if fresh.len() == 200 {
            lib.put(&fresh).map_err(say_db)?;
            fresh.clear();
            say(tell, Event::Changed);
        }
    }
    lib.put(&fresh).map_err(say_db)?;
    // Only a complete listing can say that a photo is gone.
    let gone: Vec<String> = known.into_keys().collect();
    if trouble.is_none() && !gone.is_empty() {
        lib.gone(&gone).map_err(say_db)?;
    }
    if !fresh.is_empty() || !gone.is_empty() {
        say(tell, Event::Changed);
    }
    trouble.map_or(Ok(()), Err)
}

/// Colours, sharpness and likeness, for photos that don't have them.
fn look(lib: &mut Library, tell: &async_channel::Sender<Event>) -> Result<(), String> {
    let new: Vec<_> = lib
        .photos()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|p| p.hash.is_none())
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
                    // A file that can't be decoded is tried again next time.
                    let Ok(img) = yaad_thumb::make(Path::new(&p.file.path), 512) else { continue };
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

// ------------------------------------------------------------ the models

struct Learner {
    lib: Library,
    tell: async_channel::Sender<Event>,
    stop: Arc<AtomicBool>,
    /// The copy the model gets to see.
    photo: PathBuf,
}

impl Learner {
    fn run(&mut self, orders: &Receiver<Learn>) {
        let (mut models, mut plugged) = (Vec::new(), true);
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
            while let Some(o) = next {
                match o {
                    Learn::Quit => return,
                    Learn::Wake => {}
                    Learn::Models(m, p) => (models, plugged) = (m, p),
                    Learn::Forget(m) => {
                        if let Err(e) = self.lib.forget(m.as_deref()) {
                            eprintln!("yaad: couldn't forget: {e}");
                        }
                        say(&self.tell, Event::Changed);
                    }
                }
                next = orders.try_recv().ok();
            }
            waiting = !models.is_empty() && later(plugged);
            if waiting {
                continue;
            }
            for m in &models {
                if self.stop.load(Ordering::Relaxed) {
                    break;
                }
                if let Err(error) = self.show(m, plugged) {
                    say(&self.tell, Event::Trouble { model: m.name.clone(), error });
                }
                say(&self.tell, Event::Learning { model: m.name.clone(), left: 0 });
            }
            waiting = !models.is_empty() && later(plugged);
        }
    }

    /// Show a model the photos it hasn't seen.
    fn show(&mut self, m: &Pack, plugged: bool) -> Result<(), String> {
        let new = self.lib.unseen(&m.id).map_err(|e| e.to_string())?;
        let mut session = None;
        let mut failed = 0;
        let mut told = Instant::now();
        for (n, (id, path, _)) in new.iter().enumerate() {
            if self.stop.load(Ordering::Relaxed) || later(plugged) {
                break;
            }
            if n == 0 || told.elapsed() > Duration::from_secs(3) {
                say(&self.tell, Event::Learning { model: m.name.clone(), left: new.len() - n });
                if n > 0 {
                    say(&self.tell, Event::Changed);
                }
                told = Instant::now();
            }
            let copy = yaad_thumb::make(Path::new(path), 1600)
                .and_then(|img| yaad_thumb::save(&img, &self.photo));
            if copy.is_err() {
                continue;
            }
            let s = match &mut session {
                Some(s) => s,
                None => session.insert(Session::open(m)?),
            };
            match s.look(&self.photo, Duration::from_secs(300), &self.stop) {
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

/// Is this a bad time for the models?
fn later(plugged: bool) -> bool {
    gentle::resting() || (plugged && !on_mains())
}

/// Is the charger in? A computer without a battery is always plugged in.
fn on_mains() -> bool {
    let read = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default().trim().to_owned();
    let mut battery = false;
    for supply in std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten() {
        let at = |f: &str| read(supply.path().join(f));
        match at("type").as_str() {
            "Mains" | "USB" if at("online") == "1" => return true,
            // A mouse has a battery too.
            "Battery" if at("scope") != "Device" => battery |= at("status") == "Discharging",
            _ => {}
        }
    }
    !battery
}
