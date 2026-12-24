//! Puts small copies of photos in the window without making it wait.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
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

/// A copy of a photo, this large.
type Copy = (Key, u32);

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

type Jobs = Arc<(Mutex<Vec<Copy>>, Condvar)>;

pub struct Thumbs {
    jobs: Jobs,
    ready: RefCell<HashMap<Copy, (gdk::Texture, u64)>>,
    waiting: RefCell<HashMap<Copy, Vec<(Slot, u64)>>>,
    clock: Cell<u64>,
}

impl Thumbs {
    pub fn new(cache: PathBuf) -> Rc<Thumbs> {
        let jobs: Jobs = Arc::default();
        let (send, done) = async_channel::unbounded::<(Copy, Option<gdk::Texture>)>();
        let hands = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 6));
        for _ in 0..hands {
            let (jobs, send, cache) = (jobs.clone(), send.clone(), cache.clone());
            std::thread::spawn(move || loop {
                let copy = {
                    let mut queue = jobs.0.lock().expect("thumbnail queue");
                    loop {
                        // The last wish first: that's what is on screen now.
                        match queue.pop() {
                            Some(c) => break c,
                            None => queue = jobs.1.wait(queue).expect("thumbnail queue"),
                        }
                    }
                };
                let texture = yaad_thumb::cached(&cache, copy.0.0.as_ref(), copy.0.1, copy.1)
                    .ok()
                    .and_then(|p| gdk::Texture::from_filename(p).ok());
                if send.send_blocking((copy, texture)).is_err() {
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
            while let Ok((copy, texture)) = done.recv().await {
                let Some(me) = weak.upgrade() else { return };
                me.arrived(copy, texture);
            }
        });
        me
    }

    fn tick(&self) -> u64 {
        self.clock.set(self.clock.get() + 1);
        self.clock.get()
    }

    pub fn ready(&self, key: &Key) -> Option<gdk::Texture> {
        self.at_hand(&(key.clone(), SIZE))
    }

    fn at_hand(&self, copy: &Copy) -> Option<gdk::Texture> {
        let now = self.tick();
        let mut ready = self.ready.borrow_mut();
        let entry = ready.get_mut(copy)?;
        entry.1 = now;
        Some(entry.0.clone())
    }

    /// Show a photo in a slot, now or as soon as it's there. The slot is
    /// `side` pixels on its longest side.
    pub fn show(&self, slot: &Slot, key: &Key, side: i32) {
        let now = self.tick();
        slot.want.set(now);
        // A little larger than the copy does no harm.
        let copy = (key.clone(), if side > SIZE as i32 * 5 / 4 { LARGE } else { SIZE });
        let texture = self.at_hand(&copy);
        slot.missing.set(texture.is_none());
        slot.picture.set_paintable(texture.clone().or_else(|| self.ready(key)).as_ref());
        if texture.is_some() {
            return;
        }
        let mut waiting = self.waiting.borrow_mut();
        waiting.entry(copy.clone()).or_default().push((slot.clone(), now));
        let mut queue = self.jobs.0.lock().expect("thumbnail queue");
        queue.retain(|c| *c != copy);
        queue.push(copy);
        if queue.len() > QUEUE {
            let old = queue.remove(0);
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
    pub fn hurry(&self, slot: &Slot, key: &Key, side: i32) {
        if slot.missing.get() {
            self.show(slot, key, side);
        }
    }

    /// Nobody sees the slot now.
    pub fn hide(&self, slot: &Slot) {
        self.done(slot);
        slot.picture.set_paintable(gdk::Paintable::NONE);
    }

    fn arrived(&self, copy: Copy, texture: Option<gdk::Texture>) {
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
        let bytes = |t: &gdk::Texture| t.width() as usize * t.height() as usize * 4;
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

/// A photo as large as a screen needs it, decoded on another thread.
pub async fn large(path: String) -> Option<gdk::MemoryTexture> {
    let (send, done) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let texture = yaad_thumb::make(path.as_ref(), 2560).ok().map(|img| {
            let (w, h) = img.dimensions();
            let bytes = glib::Bytes::from_owned(img.into_raw());
            gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8, &bytes, w as usize * 3)
        });
        let _ = send.send_blocking(texture);
    });
    done.recv().await.ok().flatten()
}
