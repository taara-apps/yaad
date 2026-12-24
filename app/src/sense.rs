//! Search in one's own words: which networks there are for it, and the thread
//! that answers. Reading a photo takes long and happens once, in `work.rs`;
//! an answer takes a moment.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use yaad_fetch::Wanted;
use yaad_library::Library;
use yaad_meaning::{SIDE, Words};
use yaad_models::Net;

use crate::get::{self, Set};
use crate::grid::words;
use crate::ui::Ui;

/// The job in the settings.
pub const JOB: &str = "search";

/// The same in both. First the network that sees, then the one that reads.
const LIST: (&str, Wanted) = (
    "tokenizer.model",
    Wanted {
        from: "https://huggingface.co/onnx-community/siglip2-base-patch32-256-ONNX/resolve/7efccb86b5b6601bfe9e14326e1c11b40b68d44c/tokenizer.model",
        size: 4_241_003,
        sum: "61a7b147390c64585d6c3543dd6fc636906c9af3865a5548f27f31aee1d4c8e2",
    },
);

/// With 80 kinds of things in 2476 photos of COCO, the first finds 0.64 of what
/// could be found (mean average precision) and the second 0.69.
pub static SETS: [Set; 2] = [
    Set {
        job: JOB,
        id: "@siglip2-32",
        name: "SigLIP 2 Base",
        about: "Good for most computers",
        terms: "From Google on Hugging Face. Apache 2.0 licence.",
        files: &[
            (
                "siglip2-32-see.onnx",
                Wanted {
                    from: "https://huggingface.co/onnx-community/siglip2-base-patch32-256-ONNX/resolve/7efccb86b5b6601bfe9e14326e1c11b40b68d44c/onnx/vision_model_q4.onnx",
                    size: 69_938_403,
                    sum: "9e82237d9a1d89948502aff9df02129c28698d793e01f15f62e2267682615499",
                },
            ),
            (
                "siglip2-32-read.onnx",
                Wanted {
                    from: "https://huggingface.co/onnx-community/siglip2-base-patch32-256-ONNX/resolve/7efccb86b5b6601bfe9e14326e1c11b40b68d44c/onnx/text_model_int8.onnx",
                    size: 283_438_275,
                    sum: "a65f51ba64196b88b58566de1ac8dcc09437701c02094606da70fad27723fbb7",
                },
            ),
            LIST,
        ],
    },
    Set {
        job: JOB,
        id: "@siglip2-16",
        name: "SigLIP 2 Base, Fine",
        about: "Sees smaller things. Four times the work, for a strong computer",
        terms: "From Google on Hugging Face. Apache 2.0 licence.",
        files: &[
            (
                "siglip2-16-see.onnx",
                Wanted {
                    from: "https://huggingface.co/onnx-community/siglip2-base-patch16-256-ONNX/resolve/d1114256522a37ffa257a0a58017348ab0058db2/onnx/vision_model_q4.onnx",
                    size: 63_451_786,
                    sum: "712064dae0cce3fb4c94497c7dfd65d11f4ad34eadafe09442208474068cf777",
                },
            ),
            (
                "siglip2-16-read.onnx",
                Wanted {
                    from: "https://huggingface.co/onnx-community/siglip2-base-patch16-256-ONNX/resolve/d1114256522a37ffa257a0a58017348ab0058db2/onnx/text_model_int8.onnx",
                    size: 283_438_275,
                    sum: "6f59b39d880c413042314b79302b74d0dd93b273caf8fbfdb1eb2df61a7fefd4",
                },
            ),
            LIST,
        ],
    },
];

/// The answer is in the output with this name.
fn answer(out: Vec<(String, Vec<f32>)>) -> Result<Vec<f32>, String> {
    out.into_iter().find(|o| o.0 == "pooler_output").map(|o| o.1).ok_or("The network said nothing.".into())
}

/// The network that sees.
pub struct Seer(Net);

impl Seer {
    pub fn new(set: &Set, threads: usize) -> Result<Seer, String> {
        if !yaad_models::has_runtime() {
            return Err("it needs ONNX Runtime, which isn’t on this computer".into());
        }
        let [see, ..] = set.paths::<3>();
        Ok(Seer(Net::open(&see, threads)?))
    }

    /// What to keep of a photo. `copy` can be a small one.
    pub fn look(&mut self, copy: &Path) -> Result<Vec<u8>, String> {
        let rgb = yaad_thumb::sample(&yaad_thumb::make(copy, crate::thumbs::SIZE)?, SIDE as u32, SIDE as u32);
        Ok(yaad_meaning::small(&answer(self.0.run([1, 3, SIDE, SIDE], yaad_meaning::numbers(&rgb))?)?))
    }
}

/// The photos that look like some words, and how much.
pub type Near = Rc<HashMap<i64, f32>>;

enum Order {
    /// What answers from now on, and how close a photo must be.
    Use(Option<&'static Set>, f32),
    /// A search will come: get ready.
    Ready,
    /// `true`: an album needs it, now and the next time.
    Find(String, bool),
    /// What looks like this photo?
    Like(i64),
    /// There are other photos now.
    Photos,
}

pub enum Said {
    /// The photos for these words. None: newer words came before.
    Found(String, Option<Vec<(i64, f32)>>),
    /// Marks of the words that are no typing mistakes.
    Known(HashSet<u64>),
    /// What looks like this photo, the most alike first.
    Like(i64, Vec<i64>),
}

/// Asks the thread, and remembers what it said.
pub struct Sense {
    ask: Sender<Order>,
    on: Cell<bool>,
    /// Goes up when an answer may be different now.
    age: Cell<u32>,
    found: RefCell<HashMap<String, (u32, Near)>>,
    /// Those that albums need.
    keep: RefCell<HashSet<String>>,
    waits: RefCell<HashMap<String, u32>>,
    known: RefCell<HashSet<u64>>,
    /// What the last search found: it stays while somebody types on.
    last: RefCell<Option<Near>>,
}

impl Default for Sense {
    fn default() -> Sense {
        Sense::with(channel().0)
    }
}

impl Sense {
    pub fn start(db: PathBuf, tell: async_channel::Sender<Said>) -> Rc<Sense> {
        let (ask, orders) = channel();
        std::thread::spawn(move || {
            if let Ok(lib) = Library::open(&db) {
                Finder { lib, set: None, close: 0.5, reads: None, photos: None, before: HashMap::new() }.run(&orders, &tell);
            }
        });
        Rc::new(Sense::with(ask))
    }

    fn with(ask: Sender<Order>) -> Sense {
        Sense {
            ask,
            on: Cell::default(),
            age: Cell::default(),
            found: RefCell::default(),
            keep: RefCell::default(),
            waits: RefCell::default(),
            known: RefCell::default(),
            last: RefCell::default(),
        }
    }

    pub fn set(&self, set: Option<&'static Set>, close: f64) {
        self.on.set(set.is_some());
        if set.is_none() {
            self.found.borrow_mut().clear();
            self.known.borrow_mut().clear();
            self.last.take();
        }
        let _ = self.ask.send(Order::Use(set, (close / 100.0) as f32));
        self.age.set(self.age.get() + 1);
    }

    pub fn is_on(&self) -> bool {
        self.on.get()
    }

    pub fn ready(&self) {
        self.last.take();
        if self.on.get() {
            let _ = self.ask.send(Order::Ready);
        }
    }

    /// Ask for photos that look like this one. The window hears of them.
    pub fn like(&self, photo: i64) {
        if self.on.get() {
            let _ = self.ask.send(Order::Like(photo));
        }
    }

    /// The photos may be others now. What was found stays until there is
    /// something newer.
    pub fn photos(&self) {
        if self.on.get() {
            let _ = self.ask.send(Order::Photos);
            self.age.set(self.age.get() + 1);
        }
    }

    /// The photos that look like this. None if nobody can say, or not yet:
    /// then the window hears of it later.
    pub fn near(&self, scene: &str, album: bool) -> Option<Near> {
        if !self.on.get() {
            return None;
        }
        // An album's words are written down, even if a search found them already.
        let new = album && !self.keep.borrow().contains(scene);
        if new {
            self.keep.borrow_mut().insert(scene.into());
        }
        let has = self.found.borrow().get(scene).cloned();
        let now = self.age.get();
        if new || has.as_ref().is_none_or(|h| h.0 != now) && self.waits.borrow().get(scene) != Some(&now) {
            self.waits.borrow_mut().insert(scene.into(), now);
            let _ = self.ask.send(Order::Find(scene.into(), album));
        }
        match has {
            Some((_, near)) => {
                if !album {
                    self.last.replace(Some(near.clone()));
                }
                Some(near)
            }
            None => self.last.borrow().clone().filter(|_| !album),
        }
    }

    /// Is there no answer for this yet?
    pub fn waits(&self, scene: &str) -> bool {
        self.on.get() && !self.found.borrow().contains_key(scene) && self.waits.borrow().contains_key(scene)
    }

    /// Keeps what the thread said. True if the window should show it.
    pub fn heard(&self, said: Said) -> bool {
        match said {
            Said::Like(..) => false,
            Said::Known(k) => self.known.replace(k).is_empty(),
            Said::Found(scene, photos) => {
                let asked = self.waits.borrow_mut().remove(&scene);
                let (Some(age), Some(photos), true) = (asked, photos, self.on.get()) else { return false };
                let mut found = self.found.borrow_mut();
                if found.len() > 40 {
                    let keep = self.keep.borrow();
                    found.retain(|s, _| keep.contains(s));
                }
                let photos: HashMap<_, _> = photos.into_iter().collect();
                let other = found.get(&scene).is_none_or(|f| *f.1 != photos);
                found.insert(scene, (age, Rc::new(photos)));
                other
            }
        }
    }

    /// A word of a language, and no typing mistake.
    pub fn knows(&self, word: &str) -> bool {
        self.known.borrow().contains(&mark(word))
    }
}

fn mark(word: &str) -> u64 {
    let mut h = DefaultHasher::new();
    word.hash(&mut h);
    h.finish()
}

/// How long the network that reads stays in memory after a search.
const REST: Duration = Duration::from_secs(45);

struct Finder {
    lib: Library,
    set: Option<&'static Set>,
    close: f32,
    reads: Option<(Net, Words)>,
    /// Their numbers, and what the network said, one after the other.
    photos: Option<(Vec<i64>, Vec<u8>)>,
    /// Words that were asked for, in numbers. `true`: for an album.
    before: HashMap<String, (Vec<f32>, bool)>,
}

impl Finder {
    fn run(&mut self, orders: &Receiver<Order>, tell: &async_channel::Sender<Said>) {
        loop {
            let holds = self.reads.is_some() || self.photos.is_some();
            let first = if holds { orders.recv_timeout(REST) } else { orders.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            let first = match first {
                Ok(o) => o,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    (self.reads, self.photos) = (None, None);
                    crate::gentle::give_back();
                    continue;
                }
            };
            // Somebody types: only the last words count.
            let (mut searches, mut albums, mut ready) = (Vec::new(), Vec::new(), false);
            let mut like = None;
            for o in std::iter::once(first).chain(orders.try_iter()) {
                match o {
                    Order::Use(set, close) => {
                        if self.set.map(|s| s.id) != set.map(|s| s.id) {
                            (self.reads, self.photos) = (None, None);
                            self.before.clear();
                        }
                        (self.set, self.close) = (set, close);
                    }
                    Order::Like(photo) => like = Some(photo),
                    Order::Photos => self.photos = None,
                    Order::Ready => ready = true,
                    Order::Find(words, true) => albums.push(words),
                    Order::Find(words, false) => searches.push(words),
                }
            }
            let last = searches.pop();
            let mut said = searches.into_iter().map(|s| Said::Found(s, None)).collect::<Vec<_>>();
            for (words, album) in last.into_iter().map(|w| (w, false)).chain(albums.into_iter().map(|w| (w, true))) {
                let found = self.find(&words, album);
                if let Err(e) = &found {
                    eprintln!("yaad: search: {e}");
                }
                said.push(Said::Found(words, found.ok()));
            }
            if let Some(photo) = like {
                match self.like(photo) {
                    Ok(found) => said.push(Said::Like(photo, found)),
                    Err(e) => eprintln!("yaad: search: {e}"),
                }
            }
            if ready && self.set.is_some() {
                match self.reader() {
                    Ok((_, list)) => {
                        let right = |w: &&str| w.chars().count() > 2 && w.chars().all(|c| !c.is_uppercase());
                        said.push(Said::Known(list.whole().filter(right).map(mark).collect()));
                    }
                    Err(e) => eprintln!("yaad: search: {e}"),
                }
            }
            for s in said {
                if tell.send_blocking(s).is_err() {
                    return;
                }
            }
        }
    }

    fn reader(&mut self) -> Result<&mut (Net, Words), String> {
        if self.reads.is_none() {
            let [_, read, list] = self.set.ok_or("It is off.")?.paths();
            self.reads = Some((Net::open(&read, 2)?, Words::open(&list)?));
        }
        self.reads.as_mut().ok_or_else(String::new)
    }

    /// The words in numbers. Those of albums are in the library: a start
    /// doesn't need the network then.
    fn read(&mut self, words: &str, album: bool) -> Result<Vec<f32>, String> {
        let set = self.set.ok_or("It is off.")?;
        if let Some((numbers, kept)) = self.before.get(words)
            && (*kept || !album)
        {
            return Ok(numbers.clone());
        }
        let known = self.lib.phrase(set.id, words).map_err(|e| e.to_string())?;
        let new = known.is_none();
        let numbers = match known {
            Some(n) => n,
            None => {
                let (net, list) = self.reader()?;
                answer(net.read(list.numbers(words))?)?
            }
        };
        if self.before.len() > 200 {
            self.before.retain(|_, b| b.1);
        }
        self.before.insert(words.into(), (numbers.clone(), album));
        if album && new {
            let all: Vec<(&str, &[f32])> = self.before.iter().filter(|b| b.1.1).map(|(w, b)| (&**w, &*b.0)).collect();
            self.lib.set_phrases(set.id, &all).map_err(|e| e.to_string())?;
        }
        Ok(numbers)
    }

    fn find(&mut self, words: &str, album: bool) -> Result<Vec<(i64, f32)>, String> {
        let words = self.read(words, album)?;
        self.all(words.len())?;
        let Some((ids, all)) = &self.photos else { return Ok(Vec::new()) };
        let scores = ids.iter().zip(all.chunks_exact(words.len().max(1))).map(|(id, p)| (*id, yaad_meaning::fits(&words, p)));
        Ok(yaad_meaning::best(scores.collect(), self.close))
    }

    /// Have the numbers of all photos in memory.
    fn all(&mut self, long: usize) -> Result<(), String> {
        let set = self.set.ok_or("It is off.")?;
        if self.photos.is_none() {
            let (mut ids, mut all) = (Vec::new(), Vec::new());
            let each = |id, numbers: &[u8]| {
                if numbers.len() == long {
                    ids.push(id);
                    all.extend_from_slice(numbers);
                }
            };
            self.lib.meanings(set.id, each).map_err(|e| e.to_string())?;
            self.photos = Some((ids, all));
        }
        Ok(())
    }

    fn like(&mut self, photo: i64) -> Result<Vec<i64>, String> {
        let set = self.set.ok_or("It is off.")?;
        let Some(own) = self.lib.meaning(photo, set.id).map_err(|e| e.to_string())? else { return Ok(Vec::new()) };
        self.all(own.len())?;
        let Some((ids, all)) = &self.photos else { return Ok(Vec::new()) };
        let own: Vec<f32> = own.iter().map(|n| f32::from(*n as i8)).collect();
        let scores = ids.iter().zip(all.chunks_exact(own.len().max(1))).map(|(id, p)| (*id, yaad_meaning::fits(&own, p)));
        let mut near: Vec<_> = scores.filter(|s| s.0 != photo && s.1 >= yaad_meaning::ALIKE).collect();
        near.sort_by(|a, b| b.1.total_cmp(&a.1));
        near.truncate(24);
        Ok(near.into_iter().map(|s| s.0).collect())
    }
}

// ----------------------------------------------------------- the window

/// The set that suits this computer.
pub fn suits(ui: &Ui) -> &'static Set {
    let s = ui.settings.borrow();
    get::chosen(&s, JOB).unwrap_or(&SETS[usize::from(s.level() == yaad_choose::Level::Best)])
}

/// On the search page, while it's off: what it is, and the button.
pub fn offer(ui: &Rc<Ui>) -> Option<gtk::Box> {
    use gtk::prelude::*;
    let set = suits(ui);
    let on = get::chosen(&ui.settings.borrow(), JOB).is_some_and(Set::here);
    if (on || !yaad_models::has_runtime()) && !ui.fetch.busy(JOB) {
        return None;
    }
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    b.append(&words("Search in Your Own Words", "section"));
    if ui.fetch.busy(JOB) {
        b.append(&words("Yaad downloads what it needs to understand your words. This happens once.", "dim"));
        b.append(&get::progress(ui));
    } else {
        let about = "“Dog in the snow” finds the photo, even if nobody wrote that down. \
                     It happens on this computer. No photo and no search leaves it.";
        b.append(&words(about, "dim"));
        get::offer(ui, set).iter().for_each(|w| b.append(w));
    }
    Some(b)
}

/// The page in Preferences.
pub fn fill(ui: &Rc<Ui>, page: &gtk::Box, again: impl Fn() + Clone + 'static) {
    use gtk::prelude::*;
    get::choices(ui, page, "Search", JOB, "Search uses dates, colours, names and file names.", again.clone());
    if !yaad_models::has_runtime() {
        page.append(&words("This needs ONNX Runtime, which isn’t on this computer.", "danger-text"));
    }
    let how = crate::dialogs::group(page, "How It Works");
    let now = ui.settings.borrow().close;
    let close = crate::dialogs::slider(ui, "Match", now, |s, v| s.close = v, |ui| {
        ui.send_sense();
        ui.later();
    });
    how.append(&crate::dialogs::row("Match", "How close a photo must be to your words. Left: more photos. Right: closest only.", Some(&close)));
    if let Some(b) = how.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) {
        let note = words("This search understands English best.", "sub");
        note.set_margin_start(16);
        b.append(&note);
    }
    get::on_disk(ui, page, JOB, "Removes the download. What Yaad learned from your photos stays.", again);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_once_and_keeps_what_it_heard() {
        let (ask, orders) = channel();
        let s = Sense::with(ask);
        assert!(s.near("dog", false).is_none() && orders.try_iter().count() == 0, "it's off");
        s.set(Some(&SETS[0]), 50.0);
        assert!(s.near("dog", false).is_none() && s.near("dog", false).is_none() && s.waits("dog"));
        assert_eq!(orders.try_iter().filter(|o| matches!(o, Order::Find(..))).count(), 1);
        assert!(s.heard(Said::Found("dog".into(), Some(vec![(1, 0.1)]))));
        assert!(s.near("dog", false).unwrap().contains_key(&1) && !s.waits("dog"));
        assert_eq!(orders.try_iter().count(), 0);
        // New photos: the old answer serves until there is a new one.
        s.photos();
        assert!(s.near("dog", false).is_some());
        assert_eq!(orders.try_iter().filter(|o| matches!(o, Order::Find(..))).count(), 1);
        assert!(!s.heard(Said::Found("dog".into(), Some(vec![(1, 0.1)]))), "nothing new to show");
        s.heard(Said::Found("dog".into(), Some(vec![(1, 0.1)])));
        assert!(s.near("dog", true).is_some() && s.near("dog", true).is_some());
        assert_eq!(orders.try_iter().filter(|o| matches!(o, Order::Find(_, true))).count(), 1, "an album has it now");
        // Skipped, because somebody typed on: it can be asked for again.
        s.near("cat", false);
        assert!(!s.heard(Said::Found("cat".into(), None)) && !s.waits("cat"));
        s.near("cat", false);
        assert!(s.waits("cat"));
    }
}
