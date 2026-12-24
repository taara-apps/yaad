//! Puts small copies of photos in the window without making it wait.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};

use gtk::{gdk, glib};

pub const SIZE: u32 = 512;
/// Textures kept in memory: several screens' worth.
const KEEP: usize = 500;
/// Pictures waited for. Older wishes have scrolled away.
const QUEUE: usize = 300;

/// A photo's file, and when it changed.
pub type Key = (String, i64);

/// A place in the window for one photo at a time.
#[derive(Clone)]
pub struct Slot {
    pub picture: gtk::Picture,
    want: Rc<Cell<u64>>,
}

impl Slot {
    pub fn new(fit: gtk::ContentFit) -> Slot {
        let picture = gtk::Picture::builder().content_fit(fit).can_shrink(true).can_target(false).build();
        Slot { picture, want: Rc::default() }
    }
}

type Jobs = Arc<(Mutex<Vec<Key>>, Condvar)>;

pub struct Thumbs {
    jobs: Jobs,
    ready: RefCell<HashMap<Key, (gdk::Texture, u64)>>,
    waiting: RefCell<HashMap<Key, Vec<(Slot, u64)>>>,
    clock: Cell<u64>,
}

impl Thumbs {
    pub fn new(cache: PathBuf) -> Rc<Thumbs> {
        let jobs: Jobs = Arc::default();
        let (send, done) = async_channel::unbounded::<(Key, Option<gdk::Texture>)>();
        let hands = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 6));
        for _ in 0..hands {
            let (jobs, send, cache) = (jobs.clone(), send.clone(), cache.clone());
            std::thread::spawn(move || loop {
                let key = {
                    let mut queue = jobs.0.lock().expect("thumbnail queue");
                    loop {
                        // The last wish first: that's what is on screen now.
                        match queue.pop() {
                            Some(k) => break k,
                            None => queue = jobs.1.wait(queue).expect("thumbnail queue"),
                        }
                    }
                };
                let texture = yaad_thumb::cached(&cache, key.0.as_ref(), key.1, SIZE)
                    .ok()
                    .and_then(|p| gdk::Texture::from_filename(p).ok());
                if send.send_blocking((key, texture)).is_err() {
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
            while let Ok((key, texture)) = done.recv().await {
                let Some(me) = weak.upgrade() else { return };
                me.arrived(key, texture);
            }
        });
        me
    }

    fn tick(&self) -> u64 {
        self.clock.set(self.clock.get() + 1);
        self.clock.get()
    }

    pub fn ready(&self, key: &Key) -> Option<gdk::Texture> {
        let now = self.tick();
        let mut ready = self.ready.borrow_mut();
        let entry = ready.get_mut(key)?;
        entry.1 = now;
        Some(entry.0.clone())
    }

    /// Show a photo in a slot, now or as soon as it's there.
    pub fn show(&self, slot: &Slot, key: &Key) {
        let now = self.tick();
        slot.want.set(now);
        let texture = self.ready(key);
        slot.picture.set_paintable(texture.as_ref());
        if texture.is_some() {
            return;
        }
        let mut waiting = self.waiting.borrow_mut();
        waiting.entry(key.clone()).or_default().push((slot.clone(), now));
        let mut queue = self.jobs.0.lock().expect("thumbnail queue");
        queue.retain(|k| k != key);
        queue.push(key.clone());
        if queue.len() > QUEUE {
            let old = queue.remove(0);
            waiting.remove(&old);
        }
        self.jobs.1.notify_one();
    }

    /// The slot has something better now: what it waited for can stay away.
    pub fn done(&self, slot: &Slot) {
        slot.want.set(self.tick());
    }

    fn arrived(&self, key: Key, texture: Option<gdk::Texture>) {
        let slots = self.waiting.borrow_mut().remove(&key).unwrap_or_default();
        let Some(texture) = texture else { return };
        for (slot, asked) in slots {
            if slot.want.get() == asked {
                slot.picture.set_paintable(Some(&texture));
            }
        }
        let now = self.tick();
        let mut ready = self.ready.borrow_mut();
        ready.insert(key, (texture, now));
        if ready.len() > KEEP {
            let mut ages: Vec<u64> = ready.values().map(|v| v.1).collect();
            ages.sort_unstable();
            let cut = ages[KEEP / 5];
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
