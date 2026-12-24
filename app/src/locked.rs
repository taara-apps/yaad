//! The locked album: photos that are encrypted, and shown only while somebody
//! who knows the password looks at them. What is shown is kept in memory, never
//! on the disk.

use std::collections::{HashMap, VecDeque};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use adw::prelude::*;
use gtk::{gio, glib};
use serde::{Deserialize, Serialize};
use yaad_library::{New, Own, Photo};
use yaad_vault::{Error, Open, Vault};

use crate::dialogs::named;
use crate::grid::words;
use crate::settings::Settings;
use crate::state::{Item, counted};
use crate::ui::{Ui, clear};

const NOTHING: Option<fn(&Rc<Ui>)> = None;
/// The long side of the pictures in the wall of photos.
const SMALL: u32 = 1024;
/// So many files are kept whole, for the way back.
const WHOLE: usize = 3;
/// And so many small pictures: more than are read at a time.
const SMALLS: usize = 48;
const SHORTEST: usize = 4;

/// What a locked photo says about itself.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct About {
    /// Its name, and the path it had.
    file: String,
    path: String,
    size: u64,
    modified: i64,
    taken: String,
    width: u32,
    height: u32,
    place: Option<(f64, f64)>,
    camera: String,
    exposure: String,
    length: Option<f64>,
    added: i64,
    spot: String,
    favourite: bool,
    albums: Vec<String>,
    /// Who is on it, and what it shows: source, kind and value.
    people: Vec<String>,
    labels: Vec<(String, String, String)>,
    /// The album that was locked with it.
    album: Option<String>,
    /// What a person said about the day and the place.
    own_taken: Option<String>,
    own_place: Option<(f64, f64)>,
    /// The photo that this file belongs to: a RAW goes with its JPEG.
    of: Option<String>,
}

/// What is open now. Threads that make pictures look here too.
struct Shelf {
    open: Arc<Open>,
    small: VecDeque<PathBuf>,
    whole: VecDeque<PathBuf>,
}

static SHELF: Mutex<Option<Shelf>> = Mutex::new(None);

fn shelf() -> MutexGuard<'static, Option<Shelf>> {
    SHELF.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A folder in memory, for this person only.
fn room() -> &'static Path {
    static ROOM: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(d) => Path::new(&d).join("yaad-locked"),
        None => PathBuf::from("/dev/shm/yaad-locked"),
    });
    &ROOM
}

pub fn inside(path: &Path) -> bool {
    path.starts_with(room())
}

/// `ROOM/NAME/file.jpg` → `NAME`
fn name_of(path: &Path) -> Option<&str> {
    path.strip_prefix(room()).ok()?.components().next()?.as_os_str().to_str()
}

fn folder(name: &str) -> Result<PathBuf, String> {
    use std::os::unix::fs::MetadataExt;
    let make = |dir: &Path| std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| e.to_string());
    make(room())?;
    // Somebody else may have put one there, to read what goes in.
    let mine = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    let there = std::fs::symlink_metadata(room()).map_err(|e| e.to_string())?;
    if !there.is_dir() || Some(there.uid()) != mine || there.mode() & 0o077 != 0 {
        return Err("Others can read the place for open photos".into());
    }
    let dir = room().join(name);
    make(&dir)?;
    Ok(dir)
}

/// The small picture of a locked photo, as a file.
pub fn small(path: &Path) -> Result<PathBuf, String> {
    let shut = || "It is locked".to_owned();
    let name = name_of(path).ok_or_else(shut)?;
    let to = folder(name)?.join(".small.jpg");
    if to.exists() {
        return Ok(to);
    }
    let open = shelf().as_ref().map(|s| s.open.clone()).ok_or_else(shut)?;
    let bytes = open.picture(name).map_err(|e| e.to_string())?;
    let mut shelf = shelf();
    // Nothing is written once it is shut.
    let s = shelf.as_mut().ok_or_else(shut)?;
    if !to.exists() {
        std::fs::write(&to, bytes).map_err(|e| e.to_string())?;
        s.small.push_back(to.clone());
        if s.small.len() > SMALLS {
            s.small.pop_front().iter().for_each(|old| _ = std::fs::remove_file(old));
        }
    }
    Ok(to)
}

/// Makes sure that the file itself is there. Others are none of its business.
pub fn whole(path: &Path) -> Result<(), String> {
    if !inside(path) || path.exists() {
        return Ok(());
    }
    // One at a time. The shelf stays free: the window looks at it, too.
    static ONE: Mutex<()> = Mutex::new(());
    let _alone = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let shut = || "It is locked".to_owned();
    if path.exists() {
        return Ok(());
    }
    let name = name_of(path).ok_or_else(shut)?;
    let open = {
        let mut shelf = shelf();
        let s = shelf.as_mut().ok_or_else(shut)?;
        // First, so that there is room for this one.
        while s.whole.len() >= WHOLE {
            s.whole.pop_front().iter().for_each(|old| _ = std::fs::remove_file(old));
        }
        s.open.clone()
    };
    folder(name)?;
    let part = path.with_file_name(".part");
    let _ = std::fs::remove_file(&part);
    open.copy(name, &part).map_err(|e| e.to_string())?;
    std::fs::rename(&part, path).map_err(|e| e.to_string())?;
    match shelf().as_mut() {
        Some(s) => s.whole.push_back(path.to_owned()),
        // Somebody has left while it was made.
        None => {
            let _ = std::fs::remove_dir_all(room());
            return Err(shut());
        }
    }
    Ok(())
}

/// A small picture is enough for this size.
pub fn picture(path: &Path, size: u32) -> Option<Result<yaad_thumb::Pixels, String>> {
    if !inside(path) {
        return None;
    }
    if size <= SMALL {
        return Some(small(path).and_then(|p| yaad_thumb::make(&p, size)));
    }
    whole(path).err().map(Err)
}

/// Nobody sees them now. Also what a crash left behind.
pub fn shut() {
    *shelf() = None;
    let _ = std::fs::remove_dir_all(room());
}

pub fn is_open() -> bool {
    shelf().is_some()
}

fn home(s: &Settings) -> PathBuf {
    s.locked.clone().unwrap_or_else(|| s.folder.join("Yaad Locked"))
}

pub fn vault(ui: &Ui) -> Option<Vault> {
    Vault::at(&home(&ui.settings.borrow()))
}

// ---------------------------------------------------------------- looking

/// The page while it's shut: the way in, or to a new one.
pub fn page(ui: &Rc<Ui>) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(72).margin_start(24).margin_end(24).margin_bottom(48).build();
    let icon = gtk::Image::builder().icon_name("yaad-lock-symbolic").pixel_size(32).halign(gtk::Align::Center).css_classes(["lock"]).build();
    b.append(&icon);
    let there = vault(ui);
    let middle = |text: &str, class: &str| {
        let l = words(text, class);
        l.set_xalign(0.5);
        l.set_justify(gtk::Justification::Center);
        l
    };
    let title = middle(if there.is_some() { "These Photos Are Locked" } else { "A Place for Private Photos" }, "section");
    title.set_margin_top(16);
    b.append(&title);
    let text = match there {
        Some(_) => "They do not show in Photos, Search or Memories. The album locks again when you leave.",
        None => "Yaad encrypts the photos that you put here, and takes them out of your photo folder. They do not show in Photos, Search or Memories.",
    };
    let l = middle(text, "dim");
    l.set_margin_top(4);
    l.set_margin_bottom(20);
    b.append(&l);
    let me = ui.clone();
    let then = move |open: Open| me.show_locked(open);
    b.append(&match there {
        Some(v) => ask(v, "PIN", "Unlock", then),
        None => set_up(ui, then),
    });
    adw::Clamp::builder().maximum_size(400).child(&b).build().upcast()
}

fn field(hint: &str) -> gtk::PasswordEntry {
    let e = gtk::PasswordEntry::builder().placeholder_text(hint).show_peek_icon(true).css_classes(["pin"]).build();
    named(&e, hint);
    e
}

/// Asks for the password. `then` gets what it opens.
fn ask(vault: Vault, hint: &str, button: &str, then: impl Fn(Open) + 'static) -> gtk::Widget {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).halign(gtk::Align::Center).width_request(240).build();
    let pin = field(hint);
    let go = gtk::Button::builder().label(button).halign(gtk::Align::Center).css_classes(["suggested-action"]).build();
    let wrong = words("", "danger-text");
    wrong.set_xalign(0.5);
    wrong.set_visible(false);
    b.append(&pin);
    b.append(&wrong);
    b.append(&go);
    let then = Rc::new(then);
    let press = glib::clone!(#[weak] pin, #[weak] go, #[weak] wrong, move || {
        let text = pin.text().to_string();
        let say = |why: &str| {
            wrong.set_text(why);
            wrong.set_visible(!why.is_empty());
        };
        if text.chars().count() < SHORTEST {
            return say("Type your PIN. It has 4 digits or more.");
        }
        say("");
        go.set_sensitive(false);
        pin.set_sensitive(false);
        let vault = vault.clone();
        let then = then.clone();
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || vault.open(&text)).await;
            go.set_sensitive(true);
            pin.set_sensitive(true);
            let why = match done {
                Ok(Ok(open)) => {
                    // Somebody may have left the page in the meantime.
                    if pin.is_mapped() {
                        then(open);
                    }
                    return;
                }
                Ok(Err(Error::Wrong)) => "That is not the PIN.".to_owned(),
                Ok(Err(e)) => format!("It can’t be opened. {e}."),
                Err(_) => "Something went wrong.".into(),
            };
            wrong.set_text(&why);
            wrong.set_visible(true);
            pin.set_text("");
            pin.grab_focus();
        });
    });
    let press = Rc::new(press);
    let p = press.clone();
    go.connect_clicked(move |_| p());
    pin.connect_activate(move |_| press());
    pin.connect_map(|p| _ = p.grab_focus());
    b.upcast()
}

/// Two fields for a new password, what people have to know, and the button to
/// go on, which works once the password can be used.
fn new_password(go: &gtk::Button) -> (gtk::Box, impl Fn() -> String + Clone + use<>) {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
    let (one, two) = (field("PIN or password"), field("Type it again"));
    let wrong = words("", "danger-text");
    wrong.set_visible(false);
    b.append(&one);
    b.append(&two);
    b.append(&wrong);
    b.append(&words("Write it down. Nobody can reset it, and without it the photos are lost.", "strong"));
    b.append(&words("4 digits are enough against somebody who uses this computer. If somebody can copy the files, only a long password helps.", "sub"));
    let look = glib::clone!(#[weak] one, #[weak] two, #[weak] wrong, #[weak] go, move || {
        let (a, b) = (one.text(), two.text());
        let short = a.chars().count() < SHORTEST;
        let differs = !b.is_empty() && !a.starts_with(b.as_str()) || a != b && b.chars().count() >= a.chars().count();
        wrong.set_text("They are not the same.");
        wrong.set_visible(differs && !b.is_empty());
        go.set_sensitive(!short && a == b);
    });
    one.connect_map(|e| _ = e.grab_focus());
    let look = Rc::new(look);
    look();
    let l = look.clone();
    one.connect_changed(move |_| l());
    two.connect_changed(move |_| look());
    one.connect_activate(glib::clone!(#[weak] two, move |_| _ = two.grab_focus()));
    // A button that is off doesn't answer.
    two.connect_activate(glib::clone!(#[weak] go, move |_| go.emit_clicked()));
    b.append(go);
    let text = glib::clone!(#[weak] one, #[upgrade_or_default] move || one.text().to_string());
    (b, text)
}

/// Makes a new locked album.
fn set_up(ui: &Rc<Ui>, then: impl Fn(Open) + 'static) -> gtk::Widget {
    let go = gtk::Button::builder().label("Create Locked Album").halign(gtk::Align::Center).css_classes(["suggested-action"]).build();
    let (b, text) = new_password(&go);
    let (me, then) = (ui.clone(), Rc::new(then));
    go.connect_clicked(move |go| {
        if !go.is_sensitive() {
            return;
        }
        go.set_sensitive(false);
        let (dir, text) = (home(&me.settings.borrow()), text());
        let (me, then, at) = (me.clone(), then.clone(), dir.clone());
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(move || Vault::create(&dir, &text)).await {
                Ok(Ok(open)) => {
                    // It is found again when the photo folder is another one.
                    me.settings.borrow_mut().locked = Some(at);
                    me.settings.borrow().save();
                    then(open);
                }
                Ok(Err(e)) => me.say(&format!("The locked album can’t be made. {e}"), NOTHING),
                Err(_) => me.say("The locked album can’t be made", NOTHING),
            }
        });
    });
    b.upcast()
}

fn dialog(ui: &Rc<Ui>, title: &str, child: &gtk::Widget) -> adw::Dialog {
    child.set_margin_top(4);
    child.set_margin_start(24);
    child.set_margin_end(24);
    child.set_margin_bottom(24);
    let bar = adw::ToolbarView::new();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.set_content(Some(child));
    let d = adw::Dialog::builder().title(title).content_width(440).child(&bar).build();
    d.present(Some(&ui.window));
    d
}

/// In Preferences.
pub fn change_password(ui: &Rc<Ui>) {
    let Some(v) = vault(ui) else { return };
    let holder = adw::Bin::new();
    let d = dialog(ui, "Change PIN", holder.upcast_ref());
    let (me, h) = (ui.clone(), holder.downgrade());
    holder.set_child(Some(&ask(v, "Your PIN now", "Continue", move |open| {
        let Some(holder) = h.upgrade() else { return };
        let go = gtk::Button::builder().label("Change PIN").halign(gtk::Align::Center).css_classes(["suggested-action"]).build();
        let (b, text) = new_password(&go);
        let (open, me, d) = (std::cell::Cell::new(Some(open)), me.clone(), d.clone());
        go.connect_clicked(move |go| {
            let Some(open) = go.is_sensitive().then(|| open.take()).flatten() else { return };
            let (text, me, d) = (text(), me.clone(), d.clone());
            glib::spawn_future_local(async move {
                let done = gio::spawn_blocking(move || open.set_password(&text).map_err(|e| e.to_string())).await;
                d.close();
                me.say(&match done {
                    Ok(Ok(())) => "PIN changed".to_owned(),
                    Ok(Err(e)) => format!("The PIN is still the old one. {e}"),
                    Err(_) => "The PIN is still the old one".into(),
                }, NOTHING);
            });
        });
        holder.set_child(Some(&b));
    })));
}

/// A photo, and the album it was locked with.
type Locked = (Rc<Item>, Option<String>);
/// All of them, and how many files are damaged.
type Read = (Vec<Locked>, usize);

/// The items of what is open. Their numbers are below 0, which no photo in
/// the library has.
fn items(open: &Open) -> Result<Read, String> {
    let (all, mut bad) = open.all().map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    for i in all {
        match serde_json::from_str::<About>(&i.about) {
            Ok(a) => found.push((i.name, a)),
            Err(_) => bad += 1,
        }
    }
    let item = |n: usize| {
        let (name, a) = &found[n];
        let file = Path::new(&a.file).file_name().unwrap_or("photo".as_ref());
        let photo = Photo {
            id: -(n as i64) - 1,
            file: New {
                path: room().join(name).join(file).to_string_lossy().into_owned(),
                size: a.size,
                modified: a.modified,
                taken: a.taken.clone(),
                width: a.width,
                height: a.height,
                place: a.place,
                camera: a.camera.clone(),
                exposure: a.exposure.clone(),
                length: a.length,
            },
            added: a.added,
            favourite: a.favourite,
            spot: a.spot.clone(),
            ..Photo::default()
        };
        Item::new(photo, &Default::default(), room(), true)
    };
    let mut items = Vec::new();
    for (n, (name, a)) in found.iter().enumerate() {
        // When its first file is lost, this one is a photo of its own.
        if a.of.as_ref().is_some_and(|of| found.iter().any(|f| f.0 == *of)) {
            continue;
        }
        let mut one = item(n);
        let others = found.iter().enumerate().filter(|(_, f)| f.1.of.as_ref() == Some(name));
        one.others = others.map(|(n, _)| Rc::new(item(n))).collect();
        items.push((Rc::new(one), a.album.clone()));
    }
    items.sort_by(|a, b| b.0.photo.file.taken.cmp(&a.0.photo.file.taken));
    Ok((items, bad))
}

impl Ui {
    /// Show what is inside.
    fn show_locked(self: &Rc<Self>, open: Open) {
        let (all, bad) = match items(&open) {
            Ok(i) => i,
            Err(e) => return self.say(&format!("The locked album can’t be read. {e}"), NOTHING),
        };
        *shelf() = Some(Shelf { open: Arc::new(open), small: VecDeque::new(), whole: VecDeque::new() });
        self.state.borrow_mut().locked = all;
        if bad > 0 {
            self.say(&format!("{bad} files in the locked album are damaged"), NOTHING);
        }
        self.later();
    }

    /// Read it again, after a change.
    fn read_locked(self: &Rc<Self>) {
        let read = shelf().as_ref().map(|s| items(&s.open));
        if let Some(Ok((all, _))) = read {
            self.state.borrow_mut().locked = all;
        }
    }

    pub fn lock(self: &Rc<Self>) {
        if is_open() {
            shut();
            self.state.borrow_mut().locked.clear();
            // Its pictures are in the memory of the wall of photos, too.
            self.thumbs.forget();
            self.viewer.forget();
        }
    }
}

// ---------------------------------------------------------------- in and out

/// What goes in: each file of a shot, the one that shows first.
struct Going {
    files: Vec<(PathBuf, About)>,
    /// Pictures of it that Yaad has made.
    traces: Vec<(PathBuf, i64)>,
    ids: Vec<i64>,
    /// Files with labels that only have to go.
    labels: Vec<PathBuf>,
}

/// Puts photos into the locked album. `album`: all of this one, and then it
/// is gone from the others.
pub fn put(ui: &Rc<Ui>, ids: Vec<i64>, album: Option<(i64, String)>) {
    let Some(vault) = vault(ui) else {
        let holder = adw::Bin::new();
        let d = dialog(ui, "New Locked Album", holder.upcast_ref());
        let me = ui.clone();
        holder.set_child(Some(&set_up(ui, move |_| {
            d.close();
            put(&me, ids.clone(), album.clone());
        })));
        return;
    };
    let mut all: Vec<Going> = Vec::new();
    {
        let (state, lib) = (ui.state.borrow(), ui.lib.borrow());
        let shared = crate::labels::shared(&state);
        for id in &ids {
            let Some(item) = state.get(*id).filter(|i| i.id() > 0 && !all.iter().any(|g| g.ids.contains(&i.id()))) else { continue };
            let own: HashMap<i64, Own> = lib.own(&item.ids().collect::<Vec<_>>()).unwrap_or_default().into_iter().collect();
            let known = state.faces(item);
            let people: Vec<String> = known.iter().filter_map(|f| Some(state.person(crate::state::Who::Named(f.person?))?.name.clone())).collect();
            let files = std::iter::once(item).chain(&item.others).map(|i| {
                let (p, f) = (&i.photo, &i.photo.file);
                let own = own.get(&i.id()).cloned().unwrap_or_default();
                let about = About {
                    file: Path::new(&f.path).file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    path: f.path.clone(),
                    size: f.size,
                    modified: f.modified,
                    taken: f.taken.clone(),
                    width: f.width,
                    height: f.height,
                    place: f.place,
                    camera: f.camera.clone(),
                    exposure: f.exposure.clone(),
                    length: f.length,
                    added: p.added,
                    spot: p.spot.clone(),
                    favourite: p.favourite,
                    albums: state.albums.iter().filter(|a| a.query.is_none() && a.photos.contains(&i.id())).map(|a| a.name.clone()).collect(),
                    people: if i.id() == item.id() { people.clone() } else { Vec::new() },
                    labels: p.labels.iter().map(|l| (l.source.clone(), l.kind.clone(), l.value.clone())).collect(),
                    album: album.as_ref().map(|a| a.1.clone()),
                    own_taken: own.taken,
                    own_place: own.place,
                    of: None,
                };
                (PathBuf::from(&f.path), about)
            });
            let faces = known.iter().map(|f| (PathBuf::from(crate::eyes::face_of(&item.key.0, &f.place)), item.key.1));
            let pictures = std::iter::once(item).chain(&item.others).map(|i| (PathBuf::from(&i.key.0), i.key.1));
            let mut files: Vec<_> = files.collect();
            // Other apps have files beside the photo that say what is on it.
            let mut beside = Vec::new();
            for (path, _) in &files {
                beside.extend(crate::labels::beside(path, shared.contains(&path.with_extension(""))));
            }
            beside.sort();
            beside.dedup();
            let (labels, others): (Vec<_>, _) = beside.into_iter().partition(|p| crate::labels::is_ours(p));
            files.extend(others.into_iter().map(|p| {
                let meta = std::fs::metadata(&p).ok();
                let modified = meta.as_ref().and_then(|m| m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok());
                let about = About {
                    file: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    path: p.to_string_lossy().into_owned(),
                    size: meta.map_or(0, |m| m.len()),
                    modified: modified.map_or(0, |m| m.as_secs() as i64),
                    ..About::default()
                };
                (p, about)
            }));
            all.push(Going { labels, files, traces: pictures.chain(faces).collect(), ids: item.ids().collect() });
        }
    }
    if all.is_empty() {
        return;
    }
    let what = counted(all.iter().filter_map(|g| ui.state.borrow().get(g.ids[0]).cloned()).collect::<Vec<_>>().iter());
    let many = all.len();
    let cache = glib::user_cache_dir().join("yaad/thumbs");
    let (tell, told) = async_channel::unbounded();
    let work = gio::spawn_blocking(move || {
        let (mut gone, mut wrong) = (Vec::new(), None);
        for (n, g) in all.iter().enumerate() {
            let _ = tell.try_send(n + 1);
            match lock_one(&vault, g) {
                Ok(()) => {
                    crate::thumbs::forget_files(&cache, &g.traces);
                    gone.extend(&g.ids);
                }
                Err(e) => wrong = Some(e),
            }
        }
        (gone, wrong)
    });
    ui.select(false);
    ui.viewer.close();
    let toast = (many > 2).then(|| {
        let t = adw::Toast::builder().title("Locking…").timeout(0).priority(adw::ToastPriority::High).build();
        ui.toasts.add_toast(t.clone());
        t
    });
    let me = ui.clone();
    glib::spawn_future_local(async move {
        while let Ok(n) = told.recv().await {
            toast.iter().for_each(|t| t.set_title(&format!("Locking {n} of {many}")));
        }
        toast.iter().for_each(adw::Toast::dismiss);
        let Ok((gone, wrong)) = work.await else { return me.say("The photos can’t be locked. Something went wrong.", NOTHING) };
        // An album stays while a photo of it does.
        let done = {
            let mut lib = me.lib.borrow_mut();
            lib.erase(&gone).and_then(|()| match &album {
                Some((id, _)) if wrong.is_none() => lib.remove_album(*id),
                _ => Ok(()),
            })
        };
        me.reload();
        let left = |e: String| format!("Some photos are not locked. {e}");
        let text = match (wrong, done, &album) {
            (Some(e), ..) => left(e),
            (_, Err(e), _) => left(e.to_string()),
            (None, Ok(()), Some((_, name))) => format!("{name} is locked"),
            _ => format!("{what} moved to Locked Album"),
        };
        me.say(&text, NOTHING);
    });
}

/// The files go only when all of them are safe inside.
fn lock_one(vault: &Vault, g: &Going) -> Result<(), String> {
    let mut names: Vec<String> = Vec::new();
    let mut work = || {
        for (n, (path, about)) in g.files.iter().enumerate() {
            let small = if n == 0 { yaad_thumb::jpeg(&crate::photo::make(path, SMALL)?)? } else { Vec::new() };
            let about = About { of: names.first().cloned(), ..about.clone() };
            let line = serde_json::to_string(&about).map_err(|e| e.to_string())?;
            names.push(vault.put(path, &line, &small).map_err(|e| e.to_string())?);
        }
        Ok::<_, String>(())
    };
    let done = work();
    if let Err(e) = done {
        names.iter().for_each(|n| _ = vault.remove(n));
        return Err(e);
    }
    for (n, (path, _)) in g.files.iter().enumerate() {
        if let Err(e) = std::fs::remove_file(path) {
            // It is still there for everybody, so it isn't locked.
            names[n..].iter().for_each(|n| _ = vault.remove(n));
            return Err(e.to_string());
        }
    }
    g.labels.iter().for_each(|l| _ = std::fs::remove_file(l));
    Ok(())
}

/// Back to the photo folder.
pub fn move_out(ui: &Rc<Ui>, ids: Vec<i64>) {
    let files = files_of(ui, &ids);
    let what = ui.state.borrow().count(&ids);
    let main = ui.settings.borrow().folder.clone();
    let all: OnceLock<HashMap<String, About>> = OnceLock::new();
    leave(ui, files, move |open, name| {
        let read = || {
            let all = open.all().unwrap_or_default().0.into_iter();
            all.filter_map(|i| Some((i.name, serde_json::from_str(&i.about).ok()?))).collect()
        };
        let a = all.get_or_init(read).get(name).cloned().ok_or("It is not there")?;
        let to = place_for(&a, &main);
        std::fs::create_dir_all(to.parent().ok_or("There is no folder")?).map_err(|e| e.to_string())?;
        open.copy(name, &to).map_err(|e| e.to_string())?;
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(a.modified.max(0) as u64);
        let _ = std::fs::File::options().append(true).open(&to).and_then(|f| f.set_modified(time));
        open.vault.remove(name).map_err(|e| e.to_string())?;
        Ok(Some((to, a)))
    }, format!("{what} moved out"));
}

/// Gone for good.
pub fn delete(ui: &Rc<Ui>, ids: Vec<i64>) {
    let what = ui.state.borrow().count(&ids);
    let ask = adw::AlertDialog::builder()
        .heading(format!("Delete {what}?"))
        .body("Locked photos do not go to the Trash. Nobody can bring them back.")
        .close_response("cancel")
        .build();
    ask.add_response("cancel", "Cancel");
    ask.add_response("delete", "Delete");
    ask.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    let me = ui.clone();
    ask.connect_response(Some("delete"), move |_, _| {
        let files = files_of(&me, &ids);
        leave(&me, files, |open, name| open.vault.remove(name).map(|()| None).map_err(|e| e.to_string()), format!("{what} deleted"));
    });
    ask.present(Some(&ui.window));
}

/// The names of all files of these photos.
fn files_of(ui: &Ui, ids: &[i64]) -> Vec<String> {
    let state = ui.state.borrow();
    let items = ids.iter().filter_map(|id| state.get(*id)).filter(|i| i.id() < 0);
    items.flat_map(|i| std::iter::once(i).chain(&i.others)).filter_map(|i| Some(name_of(i.key.0.as_ref())?.to_owned())).collect()
}

type Out = Option<(PathBuf, About)>;

fn leave(ui: &Rc<Ui>, files: Vec<String>, each: impl Fn(&Open, &str) -> Result<Out, String> + Send + 'static, done: String) {
    if files.is_empty() {
        return;
    }
    let Some(open) = shelf().as_ref().map(|s| s.open.clone()) else { return };
    ui.select(false);
    ui.viewer.close();
    let work = gio::spawn_blocking(move || {
        let (mut out, mut wrong) = (Vec::new(), None);
        for name in files {
            match each(&open, &name) {
                Ok(o) => out.extend(o),
                Err(e) => wrong = Some(e),
            }
        }
        let photos = out.into_iter().filter(|o| o.0.extension().is_none_or(|e| e != "xmp"));
        let read = |(to, a): (PathBuf, About)| {
            let new = crate::photo::read(&to).map(|f| crate::work::new(f, to.to_string_lossy().into_owned()));
            new.map(|n| (n, a)).inspect_err(|e| eprintln!("yaad: {}: {e}", to.display())).ok()
        };
        (photos.filter_map(read).collect::<Vec<_>>(), wrong)
    });
    let me = ui.clone();
    glib::spawn_future_local(async move {
        let Ok((back, wrong)) = work.await else { return me.say("Something went wrong", NOTHING) };
        if !back.is_empty() {
            let known = remember(&mut me.lib.borrow_mut(), &back);
            if let Err(e) = known {
                eprintln!("yaad: {e}");
            }
            me.reload();
        }
        me.read_locked();
        me.later();
        match wrong {
            Some(e) => me.say(&format!("That didn’t work for all photos. {e}"), NOTHING),
            None => me.say(&done, NOTHING),
        }
    });
}

/// What the library knew of them before.
fn remember(lib: &mut yaad_library::Library, back: &[(New, About)]) -> Result<(), yaad_library::Error> {
    lib.put(&back.iter().map(|b| b.0.clone()).collect::<Vec<_>>())?;
    let ids: HashMap<String, i64> = lib.photos()?.into_iter().map(|p| (p.file.path, p.id)).collect();
    for (new, a) in back {
        let Some(id) = ids.get(&new.path).copied() else { continue };
        if a.favourite {
            lib.set_favourite(&[id], true)?;
        }
        if a.own_taken.is_some() || a.own_place.is_some() {
            lib.set_own(&[(id, Own { taken: a.own_taken.clone(), place: a.own_place })])?;
        }
        for name in &a.people {
            lib.tag(id, name)?;
        }
        for source in a.labels.iter().map(|l| &l.0).collect::<std::collections::BTreeSet<_>>() {
            let said: Vec<_> = a.labels.iter().filter(|l| l.0 == *source).map(|l| (l.1.as_str(), l.2.as_str())).collect();
            lib.learn(id, source, &said)?;
        }
        for name in &a.albums {
            let old = lib.albums()?.into_iter().find(|b| b.name == *name);
            match old {
                Some(b) if b.query.is_some() => {}
                Some(b) => lib.album_put(b.id, &[id], true)?,
                None => {
                    let new = lib.add_album(name, None)?;
                    lib.album_put(new, &[id], true)?;
                }
            }
        }
    }
    Ok(())
}

/// Where it was, if that folder is still there, under a name that is free.
fn place_for(a: &About, main: &Path) -> PathBuf {
    let old = Path::new(&a.path);
    let dir = old.parent().filter(|d| d.is_dir()).map(Path::to_owned);
    let dir = dir.unwrap_or_else(|| match a.taken.get(..7) {
        Some(month) => main.join(&month[..4]).join(month),
        None => main.to_owned(),
    });
    let name = Path::new(&a.file);
    let stem = name.file_stem().unwrap_or("photo".as_ref()).to_string_lossy();
    let end = name.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let free = |n: u32| dir.join(if n < 2 { format!("{stem}{end}") } else { format!("{stem} ({n}){end}") });
    (1..).map(free).find(|p| !p.exists()).unwrap_or_else(|| free(1))
}

/// The form in a page of its own, for [`Page::Locked`].
pub fn fill(ui: &Rc<Ui>, note: &gtk::Box) {
    // While somebody types, the page stays as it is.
    if note.first_child().is_some_and(|c| c.widget_name() == "locked") {
        return;
    }
    clear(note);
    let p = page(ui);
    p.set_widget_name("locked");
    note.append(&p);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_goes_in_and_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("Photos");
        std::fs::create_dir_all(main.join("a")).unwrap();
        let img = yaad_thumb::Pixels::from_fn(300, 200, |x, y| [x as u8, y as u8, 7].into());
        let path = main.join("a/b.jpg");
        yaad_thumb::save(&img, &path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let raw = main.join("a/b.dng");
        std::fs::write(&raw, "raw").unwrap();
        let about = |p: &Path| About { file: p.file_name().unwrap().to_string_lossy().into(), path: p.to_string_lossy().into(), taken: "2026-07-18 09:30:00".into(), width: 300, height: 200, ..About::default() };
        let open = Vault::create(&dir.path().join("V"), "1234").unwrap();
        let g = Going { files: vec![(path.clone(), about(&path)), (raw.clone(), about(&raw))], traces: vec![], ids: vec![1, 2], labels: vec![] };
        lock_one(&open.vault, &g).unwrap();
        assert!(!path.exists() && !raw.exists());
        let (all, bad) = items(&open).unwrap();
        assert_eq!((all.len(), bad), (1, 0));
        assert_eq!((all[0].0.id() < 0, all[0].0.others.len()), (true, 1));
        assert_eq!(all[0].0.key.0.rsplit('/').next().unwrap(), "b.jpg");

        let name = name_of(all[0].0.key.0.as_ref()).unwrap().to_owned();
        let to = place_for(&about(&path), &main);
        assert_eq!(to, path);
        open.copy(&name, &to).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(place_for(&about(&path), &main).file_name().unwrap(), "b (2).jpg");
        std::fs::remove_dir_all(main.join("a")).unwrap();
        assert_eq!(place_for(&about(&path), &main), main.join("2026/2026-07/b.jpg"));

        // A photo that isn't one stays where it is.
        let bad = main.join("x.jpg");
        std::fs::write(&bad, "nothing").unwrap();
        let g = Going { files: vec![(bad.clone(), about(&bad))], traces: vec![], ids: vec![3], labels: vec![] };
        assert!(lock_one(&open.vault, &g).is_err() && bad.exists());
        assert_eq!(open.all().unwrap().0.len(), 2);
    }
}
