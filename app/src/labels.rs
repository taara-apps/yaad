//! Keeps an XMP file beside each photo that has labels, for other apps.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib};
use yaad_labels::Labels;
use yaad_library::Own;

use crate::state::State;
use crate::ui::Ui;

/// So long after a change, for more of them to come.
const WAIT: Duration = Duration::from_secs(8);

#[derive(Default)]
pub struct Beside {
    /// The files Yaad has written: of which photo, and a sum of what's in them.
    done: RefCell<HashMap<PathBuf, (PathBuf, u64)>>,
    soon: Cell<bool>,
    busy: Cell<bool>,
}

impl Beside {
    /// The file with the labels of this photo, if there is one.
    pub fn of(&self, photo: &str) -> Option<String> {
        let done = self.done.borrow();
        names(Path::new(photo)).iter().find(|n| done.get(*n).is_some_and(|d| d.0 == Path::new(photo)))?.file_name()?.to_str().map(str::to_owned)
    }
}

/// The two names that apps use: `a.xmp`, and `a.jpg.xmp`.
fn names(photo: &Path) -> [PathBuf; 2] {
    [photo.with_extension("xmp"), photo.with_added_extension("xmp")]
}

/// The files beside a photo that are of no other photo. `shared`: there is
/// another one with the same name and another ending.
pub fn beside(photo: &Path, shared: bool) -> Vec<PathBuf> {
    names(photo).into_iter().skip(usize::from(shared)).filter(|p| p.is_file()).collect()
}

pub fn is_ours(file: &Path) -> bool {
    std::fs::read_to_string(file).is_ok_and(|t| yaad_labels::ours(&t))
}

/// Which names are of more than one photo, without their endings.
pub fn shared(state: &State) -> HashSet<PathBuf> {
    let mut seen = HashSet::new();
    let bases = state.items.iter().map(|i| Path::new(&i.key.0).with_extension(""));
    bases.filter(|b| !seen.insert(b.clone())).collect()
}

/// What there is to write, for each photo that has labels.
fn all(state: &State, mut own: HashMap<i64, Own>) -> Vec<(PathBuf, PathBuf, Labels)> {
    let mut names_of: HashMap<i64, Vec<&String>> = HashMap::new();
    for p in state.people.iter().filter(|p| !p.name.is_empty()) {
        p.faces.iter().for_each(|f| names_of.entry(f.photo).or_default().push(&p.name));
    }
    let shared = shared(state);
    let one = |i: &Rc<crate::state::Item>| {
        let mut people = i.people.clone();
        for name in i.ids().filter_map(|id| names_of.get(&id)).flatten() {
            if !people.contains(name) {
                people.push((*name).clone());
            }
        }
        let own = i.ids().find_map(|id| own.remove(&id)).unwrap_or_default();
        if people.is_empty() && i.things.is_empty() && i.caption.is_empty() && own == Own::default() {
            return None;
        }
        let millionths = |d: f64| (d * 1e6).round() as i32;
        let photo = PathBuf::from(&i.key.0);
        let [short, long] = names(&photo);
        let labels = Labels {
            people,
            tags: i.things.clone(),
            caption: i.caption.clone(),
            city: i.spot.as_ref().map(|s| s.name.clone()).unwrap_or_default(),
            country: i.spot.as_ref().map(|s| s.country.clone()).unwrap_or_default(),
            taken: own.taken,
            place: own.place.map(|(lat, lon)| (millionths(lat), millionths(lon))),
        };
        Some((if shared.contains(&photo.with_extension("")) { long } else { short }, photo, labels))
    };
    state.items.iter().filter_map(one).collect()
}

/// Writes one, if it is Yaad's to write.
fn write(to: &Path, l: &Labels) -> bool {
    let text = yaad_labels::write(l);
    match std::fs::read_to_string(to) {
        Ok(old) if old == text => return true,
        Ok(old) if !yaad_labels::ours(&old) => return false,
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return false,
        _ => {}
    }
    let part = to.with_extension("part");
    let done = std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, to));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done.is_ok()
}

impl Ui {
    /// Something changed: write it down in a while.
    pub fn labels_soon(self: &Rc<Self>) {
        if !self.settings.borrow().labels || self.beside.soon.replace(true) {
            return;
        }
        let me = Rc::downgrade(self);
        glib::timeout_add_local_once(WAIT, move || {
            if let Some(me) = me.upgrade() {
                glib::spawn_future_local(async move { me.write_labels().await });
            }
        });
    }

    async fn write_labels(self: Rc<Self>) {
        if !self.settings.borrow().labels {
            return self.beside.soon.set(false);
        }
        // What changes from here on is for the next time.
        self.beside.soon.set(false);
        if self.beside.busy.replace(true) {
            return self.labels_soon();
        }
        let own = self.lib.borrow().all_own().unwrap_or_default();
        let (all, there) = {
            let state = self.state.borrow();
            let there: HashSet<PathBuf> = state.items.iter().map(|i| PathBuf::from(&i.key.0)).collect();
            (all(&state, own), there)
        };
        let old = self.beside.done.borrow().clone();
        let now = gio::spawn_blocking(move || {
            let mut now = HashMap::new();
            for (to, photo, l) in all {
                let mut h = DefaultHasher::new();
                l.hash(&mut h);
                let sum = h.finish();
                if old.get(&to).is_some_and(|o| *o == (photo.clone(), sum)) || write(&to, &l) {
                    now.insert(to, (photo, sum));
                }
            }
            // Those of photos that have gone or have no labels now. A folder
            // that isn't there may come back.
            for (file, (photo, _)) in old.iter().filter(|o| !now.contains_key(o.0)) {
                let gone = !photo.exists() && photo.parent().is_some_and(Path::is_dir);
                if (gone || there.contains(photo)) && is_ours(file) {
                    let _ = std::fs::remove_file(file);
                }
            }
            now
        })
        .await;
        self.beside.busy.set(false);
        if let Ok(now) = now {
            self.beside.done.replace(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_the_files_of_others_alone() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.jpg");
        let [short, long] = names(&photo);
        assert!(short.ends_with("a.xmp") && long.ends_with("a.jpg.xmp"));
        let mut l = Labels { tags: vec!["dog".into()], ..Labels::default() };
        assert!(write(&short, &l) && is_ours(&short));
        l.tags.push("beach".into());
        assert!(write(&short, &l));
        assert!(std::fs::read_to_string(&short).unwrap().contains("beach"));
        std::fs::write(&long, "<darktable/>").unwrap();
        assert!(!write(&long, &l));
        assert_eq!(std::fs::read_to_string(&long).unwrap(), "<darktable/>");
        assert_eq!(beside(&photo, true), std::slice::from_ref(&long));
        assert_eq!(beside(&photo, false), [short, long]);
    }
}
