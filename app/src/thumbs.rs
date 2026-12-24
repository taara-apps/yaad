//! Puts small copies of photos in the window without making it wait.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};

use gtk::prelude::TextureExt;
use gtk::{gdk, glib};

pub const SIZE: u32 = 512;
/// For photos that are shown larger than that.
const LARGE: u32 = 1024;
/// Bytes of textures kept in memory: several screens' worth.
const KEEP: usize = 160 << 20;
/// Pictures waited for. Older wishes have scrolled away.
const QUEUE: usize = 300;

/// A photo's file, and when it changed.
pub type Key = (String, i64);

/// Width and height in pixels. Nothing: the whole small copy.
pub type Size = (u32, u32);

/// A photo for a place of this size.
type Copy = (Key, Size);

/// A place in the window for one photo at a time.
#[derive(Clone)]
pub struct Slot {
    pub picture: gtk::Picture,
    want: Rc<Cell<u64>>,
    missing: Rc<Cell<bool>>,
}

impl Slot {
    pub fn new(fit: gtk::ContentFit) -> Slot {
        let picture = gtk::Picture::builder().content_fit(fit).can_shrink(true).can_target(false).build();
        Slot { picture, want: Rc::default(), missing: Rc::default() }
    }
}

/// Copies to make, and if a first look at them has been shown already.
type Jobs = Arc<(Mutex<Vec<(Copy, bool)>>, Condvar)>;

enum Made {
    /// Small and soft, but better than a grey place.
    First(gdk::MemoryTexture),
    Done(Option<gdk::MemoryTexture>),
}

pub struct Thumbs {
    jobs: Jobs,
    ready: RefCell<HashMap<Copy, (gdk::MemoryTexture, u64)>>,
    waiting: RefCell<HashMap<Copy, Vec<(Slot, u64)>>>,
    clock: Cell<u64>,
}

impl Thumbs {
    pub fn new(cache: PathBuf) -> Rc<Thumbs> {
        let jobs: Jobs = Arc::default();
        let (send, done) = async_channel::unbounded::<(Copy, Made)>();
        let hands = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 6));
        for _ in 0..hands {
            let (jobs, send, cache) = (jobs.clone(), send.clone(), cache.clone());
            std::thread::spawn(move || loop {
                let (copy, seen) = {
                    let mut queue = jobs.0.lock().expect("thumbnail queue");
                    loop {
                        // The last wish first: that's what is on screen now.
                        match queue.pop() {
                            Some(c) => break c,
                            None => queue = jobs.1.wait(queue).expect("thumbnail queue"),
                        }
                    }
                };
                let first = if seen { None } else { first(&cache, &copy) };
                let made = match first {
                    Some(t) => {
                        // The real one is made when every place has something.
                        jobs.0.lock().expect("thumbnail queue").insert(0, (copy.clone(), true));
                        jobs.1.notify_one();
                        Made::First(t)
                    }
                    None => Made::Done(texture(&cache, &copy).ok()),
                };
                if send.send_blocking((copy, made)).is_err() {
                    return;
                }
            });
        }
        let me = Rc::new(Thumbs {
            jobs,
            ready: RefCell::default(),
            waiting: RefCell::default(),
            clock: Cell::new(1),
        });
        let weak = Rc::downgrade(&me);
        glib::spawn_future_local(async move {
            while let Ok((copy, made)) = done.recv().await {
                let Some(me) = weak.upgrade() else { return };
                match made {
                    Made::First(t) => me.first(&copy, &t),
                    Made::Done(t) => me.arrived(copy, t),
                }
            }
        });
        me
    }

    fn tick(&self) -> u64 {
        self.clock.set(self.clock.get() + 1);
        self.clock.get()
    }

    fn at_hand(&self, copy: &Copy) -> Option<gdk::MemoryTexture> {
        let now = self.tick();
        let mut ready = self.ready.borrow_mut();
        let entry = ready.get_mut(copy)?;
        entry.1 = now;
        Some(entry.0.clone())
    }

    /// Show a photo in a slot, now or as soon as it's there.
    pub fn show(&self, slot: &Slot, key: &Key, size: Size) {
        let now = self.tick();
        slot.want.set(now);
        let copy = (key.clone(), size);
        let texture = self.at_hand(&copy);
        slot.missing.set(texture.is_none());
        slot.picture.set_paintable(texture.clone().or_else(|| self.at_hand(&(key.clone(), (0, 0)))).as_ref());
        if texture.is_none() {
            self.ask(slot, copy, now);
        }
    }

    fn ask(&self, slot: &Slot, copy: Copy, now: u64) {
        let mut waiting = self.waiting.borrow_mut();
        waiting.entry(copy.clone()).or_default().push((slot.clone(), now));
        let mut queue = self.jobs.0.lock().expect("thumbnail queue");
        let seen = queue.iter().any(|(c, seen)| *c == copy && *seen);
        queue.retain(|(c, _)| *c != copy);
        queue.push((copy, seen));
        if queue.len() > QUEUE {
            let (old, _) = queue.remove(0);
            waiting.remove(&old);
        }
        self.jobs.1.notify_one();
    }

    /// The slot has something better now: what it waited for can stay away.
    pub fn done(&self, slot: &Slot) {
        slot.want.set(self.tick());
        slot.missing.set(false);
    }

    /// The slot is in sight: if it still waits, it goes before all others.
    pub fn hurry(&self, slot: &Slot, key: &Key, size: Size) {
        if slot.missing.get() {
            let now = self.tick();
            slot.want.set(now);
            self.ask(slot, (key.clone(), size), now);
        }
    }

    /// Nobody sees the slot now.
    pub fn hide(&self, slot: &Slot) {
        self.done(slot);
        slot.picture.set_paintable(gdk::Paintable::NONE);
    }

    /// Nobody sees the window, or the system is short of memory.
    pub fn forget(&self) {
        self.ready.borrow_mut().clear();
        crate::gentle::give_back();
    }

    fn first(&self, copy: &Copy, texture: &gdk::MemoryTexture) {
        for (slot, asked) in self.waiting.borrow().get(copy).into_iter().flatten() {
            if slot.want.get() == *asked && slot.picture.paintable().is_none() {
                slot.picture.set_paintable(Some(texture));
            }
        }
    }

    fn arrived(&self, copy: Copy, texture: Option<gdk::MemoryTexture>) {
        let slots = self.waiting.borrow_mut().remove(&copy).unwrap_or_default();
        let Some(texture) = texture else {
            // It can't be read: don't ask again.
            slots.iter().for_each(|s| s.0.missing.set(false));
            return;
        };
        for (slot, asked) in slots {
            if slot.want.get() == asked {
                slot.missing.set(false);
                slot.picture.set_paintable(Some(&texture));
            }
        }
        let now = self.tick();
        let mut ready = self.ready.borrow_mut();
        ready.insert(copy, (texture, now));
        let bytes = |t: &gdk::MemoryTexture| t.width() as usize * t.height() as usize * 3;
        let mut used: usize = ready.values().map(|v| bytes(&v.0)).sum();
        if used > KEEP {
            // The oldest go, until a fifth is free.
            let mut ages: Vec<(u64, usize)> = ready.values().map(|v| (v.1, bytes(&v.0))).collect();
            ages.sort_unstable();
            let mut cut = 0;
            for (age, size) in ages {
                if used <= KEEP / 5 * 4 {
                    break;
                }
                (cut, used) = (age, used - size);
            }
            ready.retain(|_, v| v.1 > cut);
        }
    }
}

/// The camera's own small copy, if there is nothing better in the cache.
fn first(cache: &Path, (key, size): &Copy) -> Option<gdk::MemoryTexture> {
    let path = Path::new(&key.0);
    if yaad_thumb::place(cache, path, key.1, side(size)).exists() {
        return None;
    }
    crate::photo::first(path).map(to_texture)
}

/// How large the copy in the cache is. A little small does no harm.
fn side((w, h): &Size) -> u32 {
    if *w.max(h) > SIZE * 5 / 4 { LARGE } else { SIZE }
}

/// Made for its place: no more memory than it fills on the screen, and
/// nothing left to do for the drawing but to copy it.
fn texture(cache: &Path, (key, size): &Copy) -> Result<gdk::MemoryTexture, String> {
    let (w, h) = size;
    let small = yaad_thumb::cached(cache, key.0.as_ref(), key.1, side(size), crate::photo::make)?;
    let whole = (*w, *h) == (0, 0);
    Ok(to_texture(if whole { yaad_thumb::make(&small, SIZE)? } else { yaad_thumb::exact(&small, *w, *h)? }))
}

fn to_texture(img: yaad_thumb::Pixels) -> gdk::MemoryTexture {
    let (w, h) = img.dimensions();
    let bytes = glib::Bytes::from_owned(img.into_raw());
    gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8, &bytes, w as usize * 3)
}

/// A photo with this many pixels on its long side, made on another thread:
/// as the camera shows it, or developed from what the sensor saw.
pub async fn large(path: String, side: u32, develop: bool) -> Option<gdk::MemoryTexture> {
    let (send, done) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let texture = if develop { crate::photo::develop } else { crate::photo::make }(path.as_ref(), side);
        let texture = texture.ok().map(to_texture);
        let _ = send.send_blocking(texture);
    });
    done.recv().await.ok().flatten()
}
