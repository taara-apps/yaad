//! Changes a copy of the photo or video in the viewer. The original is only
//! read. On the screen a small copy is changed; the large one when it's saved.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use yaad_edit::{Balance, Edit, Mark, Shape};
use yaad_objects::Object;
use yaad_thumb::Pixels;

use crate::dialogs::named;
use crate::erase;
use crate::grid::words;
use crate::state::Item;
use crate::ui::{Ui, clear};

/// The long side of the copy on the screen, in pixels.
const SEEN: u32 = 1800;
const COLOURS: [(&str, [u8; 3]); 4] =
    [("Red", [0xe5, 0x48, 0x4d]), ("Yellow", [0xff, 0xc5, 0x3d]), ("White", [255; 3]), ("Black", [0x11; 3])];
/// The part of a video that has to be left.
const LEAST: f64 = 0.08;
/// What a button does.
type Change = fn(&mut Edit);
const NOTHING: Option<fn(&Rc<Ui>)> = None;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Smart,
    Adjust,
    Crop,
    Mark,
    Trim,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Tab::Smart => "Smart",
            Tab::Adjust => "Adjust",
            Tab::Crop => "Crop",
            Tab::Mark => "Mark",
            Tab::Trim => "Trim",
        }
    }
}

/// What can be taken out, once somebody asks.
enum Things {
    No,
    Looking,
    Here(Vec<Object>),
}

struct Film {
    long: f64,
    /// Parts of its length, 0 to 1.
    from: f64,
    to: f64,
    frames: Vec<gdk::MemoryTexture>,
    /// The second that is shown, and one that is on its way.
    at: f64,
    busy: bool,
}

/// What Undo goes back to.
#[derive(Clone)]
struct Step {
    edit: Edit,
    source: Arc<Pixels>,
    gone: Vec<Object>,
    part: (f64, f64),
}

pub struct Job {
    item: Rc<Item>,
    /// From what the sensor saw.
    develop: bool,
    /// The small copy, without what was taken out.
    source: Option<Arc<Pixels>>,
    balance: Balance,
    edit: Edit,
    things: Things,
    /// Look for things: the button is on.
    find: bool,
    gone: Vec<Object>,
    film: Option<Film>,
    /// Why there is no better crop.
    framed: bool,
}

pub struct Editor {
    /// Beside the photo.
    pub side: gtk::ScrolledWindow,
    /// In the bar.
    pub acts: gtk::Box,
    /// On the photo.
    pub over: gtk::Overlay,
    panel: gtk::Box,
    sheet: gtk::DrawingArea,
    reset: gtk::Button,
    cancel: gtk::Button,
    save: gtk::Button,
    picture: gtk::Picture,
    busy: gtk::Spinner,
    job: RefCell<Option<Job>>,
    past: RefCell<Vec<Step>>,
    /// What changed last, and when: one drag is one step.
    last: Cell<(&'static str, Option<Instant>)>,
    tab: Cell<Tab>,
    shape: Cell<Shape>,
    colour: Cell<usize>,
    drawing: Cell<bool>,
    painting: Cell<bool>,
    again: Cell<bool>,
    /// Counts the photos, so that late answers are for the right one.
    turn: Cell<u64>,
    saving: RefCell<Option<Arc<AtomicBool>>>,
    ui: RefCell<Weak<Ui>>,
    over_now: RefCell<Option<Box<dyn Fn()>>>,
}

fn icon(name: &str) -> gtk::Image {
    gtk::Image::from_icon_name(name)
}

/// A name, its value, and a line to change it.
fn slider(name: &str, (low, high): (f64, f64), now: f64, say: impl Fn(f64) -> String + 'static, f: impl Fn(f64) + 'static) -> gtk::Grid {
    let g = gtk::Grid::builder().row_spacing(4).column_spacing(8).build();
    let value = words(&say(now), "sub");
    value.add_css_class("number");
    value.set_halign(gtk::Align::End);
    let title = words(name, "body");
    title.set_hexpand(true);
    let s = gtk::Scale::with_range(gtk::Orientation::Horizontal, low, high, 1.0);
    s.set_draw_value(false);
    s.set_value(now);
    s.set_hexpand(true);
    s.set_widget_name(name);
    named(&s, name);
    let text = value.clone();
    s.connect_value_changed(move |s| {
        text.set_text(&say(s.value()));
        f(s.value());
    });
    g.attach(&title, 0, 0, 1, 1);
    g.attach(&value, 1, 0, 1, 1);
    g.attach(&s, 0, 1, 2, 1);
    g
}

impl Editor {
    pub fn new(picture: &gtk::Picture, busy: &gtk::Spinner) -> Rc<Editor> {
        let vertical = gtk::Orientation::Vertical;
        let button = |label: &str, class: &str| {
            gtk::Button::builder().label(label).valign(gtk::Align::Center).css_classes([class]).build()
        };
        let (reset, cancel, save) = (button("Reset", "flat"), button("Cancel", "flat"), button("Save Copy", "suggested-action"));
        let acts = gtk::Box::builder().spacing(4).visible(false).build();
        [&reset, &cancel, &save].into_iter().for_each(|b| acts.append(b));
        let sheet = gtk::DrawingArea::builder().hexpand(true).vexpand(true).build();
        let over = gtk::Overlay::builder().child(&sheet).visible(false).build();
        let panel = gtk::Box::builder().orientation(vertical).spacing(20).build();
        let side = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .width_request(320)
            .css_classes(["panel", "editor"])
            // Not as wide as what is in it would like.
            .hexpand(false)
            .child(&panel)
            .visible(false)
            .build();
        named(&side, "Edit");
        let me = Rc::new(Editor {
            side, acts, over, panel, sheet, reset, cancel, save,
            picture: picture.clone(),
            busy: busy.clone(),
            job: RefCell::default(),
            past: RefCell::default(),
            last: Cell::new(("", None)),
            tab: Cell::new(Tab::Smart),
            shape: Cell::new(Shape::Arrow),
            colour: Cell::new(0),
            drawing: Cell::default(),
            painting: Cell::default(),
            again: Cell::default(),
            turn: Cell::default(),
            saving: RefCell::default(),
            ui: RefCell::default(),
            over_now: RefCell::default(),
        });
        let on = |b: &gtk::Button, f: fn(&Rc<Editor>)| {
            b.connect_clicked(glib::clone!(#[weak] me, move |_| f(&me)));
        };
        on(&me.reset, |e| e.start_over());
        on(&me.cancel, |e| e.leave());
        on(&me.save, |e| e.save());
        me.sheet.set_draw_func(glib::clone!(#[weak] me, move |_, c, w, h| me.draw_lines(c, f64::from(w), f64::from(h))));
        me.gestures();
        me.over.connect_get_child_position(glib::clone!(#[weak] me, #[upgrade_or] None, move |o, child| {
            let n: usize = child.widget_name().strip_prefix("thing ")?.parse().ok()?;
            me.place(n, f64::from(o.width()), f64::from(o.height()))
        }));
        me
    }

    pub fn attach(&self, ui: &Rc<Ui>) {
        self.ui.replace(Rc::downgrade(ui));
    }

    /// Called when it's over.
    pub fn when_over(&self, f: impl Fn() + 'static) {
        self.over_now.replace(Some(Box::new(f)));
    }

    fn ui(&self) -> Option<Rc<Ui>> {
        self.ui.borrow().upgrade()
    }

    pub fn is_on(&self) -> bool {
        self.job.borrow().is_some()
    }

    pub fn set_phone(&self, phone: bool) {
        self.cancel.set_visible(!phone);
        self.side.set_width_request(if phone { -1 } else { 320 });
        self.side.set_height_request(if phone { 300 } else { -1 });
    }

    pub fn open(self: &Rc<Self>, item: Rc<Item>, develop: bool) {
        let film = item.photo.file.length.map(|long| Film { long: long.max(0.1), from: 0.0, to: 1.0, frames: Vec::new(), at: 0.0, busy: false });
        self.tab.set(if film.is_some() { Tab::Trim } else { Tab::Smart });
        self.begin(Job {
            item, develop, source: None, balance: Balance::default(), edit: Edit::default(), things: Things::No, find: false,
            gone: Vec::new(), film, framed: false,
        });
        self.read();
    }

    fn begin(self: &Rc<Self>, job: Job) {
        self.turn.set(self.turn.get() + 1);
        self.past.borrow_mut().clear();
        self.last.set(("", None));
        self.job.replace(Some(job));
        for w in [self.side.upcast_ref::<gtk::Widget>(), self.acts.upcast_ref(), self.over.upcast_ref()] {
            w.set_visible(true);
        }
        self.fill();
    }

    /// Close it. What was changed can come back for a while.
    pub fn leave(self: &Rc<Self>) {
        if let Some(stop) = self.saving.take() {
            // Only the saving ends. The changes are still there.
            stop.store(true, Ordering::Relaxed);
            return;
        }
        let changed = self.changed();
        let tab = self.tab.get();
        let Some(job) = self.end() else { return };
        if let Some(ui) = self.ui().filter(|_| changed) {
            let kept = RefCell::new(Some(job));
            let me = self.clone();
            ui.say("Changes discarded", Some(move |ui: &Rc<Ui>| {
                let Some(job) = kept.take() else { return };
                if ui.viewer.edit_again(&job.item) {
                    me.tab.set(tab);
                    me.begin(job);
                    me.paint();
                }
            }));
        }
    }

    /// Without a word, for the viewer.
    pub fn end(&self) -> Option<Job> {
        let job = self.job.take()?;
        if let Some(stop) = self.saving.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.turn.set(self.turn.get() + 1);
        self.past.borrow_mut().clear();
        self.wait(false);
        for w in [self.side.upcast_ref::<gtk::Widget>(), self.acts.upcast_ref(), self.over.upcast_ref()] {
            w.set_visible(false);
        }
        if let Some(f) = &*self.over_now.borrow() {
            f();
        }
        Some(job)
    }

    fn changed(&self) -> bool {
        let job = self.job.borrow();
        job.as_ref().is_some_and(|j| !j.edit.is_nothing() || !j.gone.is_empty() || j.film.as_ref().is_some_and(|f| f.from > 0.0 || f.to < 1.0))
    }

    fn wait(&self, on: bool) {
        self.busy.set_visible(on);
        self.busy.set_spinning(on);
    }

    /// Do some work beside the window, and go on if the photo is the same.
    fn work<T: Send + 'static>(self: &Rc<Self>, f: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&Rc<Self>, T) + 'static) {
        let (me, turn) = (self.clone(), self.turn.get());
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(f).await;
            if let Ok(done) = done
                && me.turn.get() == turn
            {
                then(&me, done);
            }
        });
    }

    /// Get the small copy.
    fn read(self: &Rc<Self>) {
        let Some((path, develop, film)) = self.job.borrow().as_ref().map(|j| (PathBuf::from(&*j.item.key.0), j.develop, j.film.as_ref().map(|f| f.long))) else {
            return;
        };
        self.wait(true);
        self.allow();
        let from = path.clone();
        let read = move || {
            let img = match (film, develop) {
                (Some(_), _) => crate::photo::still(&from, SEEN, 0.0),
                (_, true) => crate::photo::develop(&from, SEEN),
                _ => crate::photo::make(&from, SEEN),
            }?;
            Ok::<_, String>((Balance::of(&yaad_thumb::fit(img.clone(), 512)), img))
        };
        self.work(read, move |me, read| {
            me.wait(false);
            match read {
                Ok((balance, img)) => {
                    if let Some(j) = &mut *me.job.borrow_mut() {
                        j.balance = balance;
                        j.source = Some(Arc::new(img));
                    }
                    me.allow();
                    me.paint();
                    if let Some(long) = film {
                        me.frames(path, long, 0);
                    }
                }
                Err(e) => {
                    me.end();
                    if let Some(ui) = me.ui() {
                        ui.say(&format!("This can’t be edited. {e}"), NOTHING);
                    }
                }
            }
        });
    }

    /// The pictures of a video for Trim, one after another.
    fn frames(self: &Rc<Self>, path: PathBuf, long: f64, n: usize) {
        const ALL: usize = 5;
        if n == ALL {
            return;
        }
        let from = path.clone();
        self.work(move || crate::photo::still(&from, 200, long * (n as f64 + 0.5) / ALL as f64), move |me, got| {
            if let Ok(img) = got {
                if let Some(f) = me.job.borrow_mut().as_mut().and_then(|j| j.film.as_mut()) {
                    f.frames.push(crate::thumbs::to_texture(img));
                }
                me.refill(Tab::Trim);
            }
            me.frames(path, long, n + 1);
        });
    }

    /// Show the video at this second, or soon.
    fn seek(self: &Rc<Self>, at: f64) {
        let path = {
            let mut job = self.job.borrow_mut();
            let Some(j) = job.as_mut() else { return };
            let Some(f) = &mut j.film else { return };
            f.at = at;
            if std::mem::replace(&mut f.busy, true) {
                return;
            }
            PathBuf::from(&*j.item.key.0)
        };
        self.work(move || crate::photo::still(&path, SEEN, at), move |me, got| {
            let next = {
                let mut job = me.job.borrow_mut();
                let Some(j) = job.as_mut() else { return };
                if let Ok(img) = got {
                    j.source = Some(Arc::new(img));
                }
                let Some(f) = &mut j.film else { return };
                f.busy = false;
                f.at
            };
            me.paint();
            if next != at {
                me.seek(next);
            }
        });
    }

    // ------------------------------------------------------- what changes

    /// Change the edit. `what` is the same for all of one drag.
    fn change(self: &Rc<Self>, what: &'static str, f: impl FnOnce(&mut Edit, (u32, u32))) {
        self.remember(what);
        if let Some(j) = &mut *self.job.borrow_mut() {
            let size = j.source.as_ref().map_or((1, 1), |s| s.dimensions());
            f(&mut j.edit, size);
        }
        self.allow();
        self.paint();
    }

    /// Keep how it is now, for Undo.
    fn remember(&self, what: &'static str) {
        let (before, when) = self.last.replace((what, Some(Instant::now())));
        if !what.is_empty() && before == what && when.is_some_and(|w| w.elapsed().as_millis() < 900) {
            return;
        }
        let step = self.job.borrow().as_ref().and_then(Job::step);
        let mut past = self.past.borrow_mut();
        past.extend(step);
        // Each may hold a picture of its own.
        if past.len() > 40 {
            past.remove(0);
        }
    }

    pub fn undo(self: &Rc<Self>) {
        if self.saving.borrow().is_some() {
            return;
        }
        let Some(step) = self.past.borrow_mut().pop() else { return };
        self.last.set(("", None));
        self.put(step);
    }

    fn put(self: &Rc<Self>, step: Step) {
        let mut trimmed = None;
        if let Some(j) = &mut *self.job.borrow_mut() {
            j.edit = step.edit;
            if let Some(f) = &mut j.film {
                if (f.from, f.to) != step.part {
                    trimmed = Some(step.part.0 * f.long);
                }
                (f.from, f.to) = step.part;
            } else {
                j.source = Some(step.source);
                // What was taken out can be found again.
                if let Things::Here(all) = &mut j.things {
                    all.extend(j.gone.iter().filter(|g| !step.gone.contains(g)).cloned());
                    all.retain(|o| !step.gone.contains(o));
                }
                j.gone = step.gone;
            }
        }
        self.fill();
        self.paint();
        trimmed.into_iter().for_each(|at| self.seek(at));
    }

    fn start_over(self: &Rc<Self>) {
        if !self.changed() {
            return;
        }
        self.remember("");
        let first = self.past.borrow().first().cloned();
        if let Some(first) = first {
            // The first step is the photo before anything was taken out.
            self.put(Step { edit: Edit::default(), source: first.source, gone: Vec::new(), part: (0.0, 1.0) });
        }
    }

    /// Paint it with the changes, again and again while they come.
    fn paint(self: &Rc<Self>) {
        if self.painting.get() {
            return self.again.set(true);
        }
        let ready = self.job.borrow().as_ref().and_then(|j| Some((j.source.clone()?, j.edit.clone(), j.balance)));
        let Some((source, edit, balance)) = ready else { return };
        self.painting.set(true);
        let (me, turn) = (self.clone(), self.turn.get());
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || edit.apply(&source, balance)).await;
            me.painting.set(false);
            if let Ok(img) = done
                && me.turn.get() == turn
            {
                me.picture.set_paintable(Some(&crate::thumbs::to_texture(img)));
                me.sheet.queue_draw();
                me.over.queue_allocate();
            }
            if me.again.take() {
                me.paint();
            }
        });
    }

    /// Which buttons do something.
    fn allow(&self) {
        let ready = self.job.borrow().as_ref().is_some_and(|j| j.source.is_some());
        let changed = self.changed() && self.saving.borrow().is_none();
        self.save.set_sensitive(ready && changed);
        self.reset.set_sensitive(changed);
    }

    // ---------------------------------------------------------- the panel

    fn refill(self: &Rc<Self>, tab: Tab) {
        if self.tab.get() == tab {
            self.fill();
        }
    }

    fn fill(self: &Rc<Self>) {
        // The keys stay where they are.
        let had = self.panel.root().and_then(|r| r.focus()).filter(|f| f.is_ancestor(&self.panel)).map(|f| f.widget_name());
        clear(&self.panel);
        let film = self.job.borrow().as_ref().is_some_and(|j| j.film.is_some());
        let tabs = gtk::Box::builder().css_classes(["segments"]).homogeneous(true).accessible_role(gtk::AccessibleRole::Group).build();
        named(&tabs, "Edit tools");
        let all: &[Tab] = if film { &[Tab::Trim, Tab::Adjust, Tab::Crop] } else { &[Tab::Smart, Tab::Adjust, Tab::Crop, Tab::Mark] };
        let mut first: Option<gtk::ToggleButton> = None;
        for t in all {
            let b = gtk::ToggleButton::builder().label(t.name()).active(self.tab.get() == *t).hexpand(true).name(t.name()).css_classes(["text-button"]).build();
            b.set_group(first.as_ref());
            first.get_or_insert(b.clone());
            b.connect_toggled(glib::clone!(#[weak(rename_to = me)] self, move |b| {
                if b.is_active() {
                    me.tab.set(*t);
                    me.fill();
                }
            }));
            tabs.append(&b);
        }
        self.panel.append(&tabs);
        match self.tab.get() {
            Tab::Smart => self.fill_smart(),
            Tab::Adjust => self.fill_adjust(),
            Tab::Crop => self.fill_crop(),
            Tab::Mark => self.fill_mark(),
            Tab::Trim => self.fill_trim(),
        }
        self.panel.append(&words(if film { "The original video is never changed." } else { "The original photo is never changed." }, "sub"));
        self.sheet.set_cursor_from_name(match self.tab.get() {
            Tab::Mark => Some("crosshair"),
            Tab::Crop => Some("grab"),
            _ => None,
        });
        self.marks_on_things();
        self.sheet.queue_draw();
        self.allow();
        if let Some(name) = had {
            find(self.panel.upcast_ref(), &name).inspect(|w| {
                w.grab_focus();
            });
        }
    }

    fn fill_smart(self: &Rc<Self>) {
        let job = self.job.borrow();
        let Some(j) = &*job else { return };
        let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
        let tool = |name: &str, about: &str, image: &str, on: Option<bool>, f: fn(&Rc<Editor>)| {
            let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).build();
            t.append(&words(name, "name"));
            t.append(&words(about, "sub"));
            let b = gtk::Box::builder().spacing(12).build();
            let i = icon(image);
            i.set_pixel_size(20);
            b.append(&i);
            b.append(&t);
            let b = match on {
                Some(on) => gtk::ToggleButton::builder().child(&b).active(on).build().upcast::<gtk::Button>(),
                None => gtk::Button::builder().child(&b).build(),
            };
            b.set_css_classes(&["tool"]);
            b.set_widget_name(name);
            b.connect_clicked(glib::clone!(#[weak(rename_to = me)] self, move |_| f(&me)));
            list.append(&b);
        };
        let auto = if j.edit.auto { "On. Light and colour are balanced." } else { "Balance light and colour" };
        tool("Enhance", auto, "yaad-smart-symbolic", Some(j.edit.auto), |e| {
            e.change("", |edit, _| edit.auto = !edit.auto);
            e.fill();
        });
        let gone = match &j.gone[..] {
            [] => None,
            [one] => Some(format!("{} removed", one.name)),
            all => Some(format!("{} objects removed", all.len())),
        };
        let about = match &j.things {
            Things::Looking => "Looking at the photo…".to_owned(),
            Things::Here(all) if j.find && !all.is_empty() => gone.map_or("Select an object in the photo".into(), |g| g + ". Select another."),
            Things::Here(all) if all.is_empty() && gone.is_none() => "Nothing to remove found".into(),
            _ => gone.unwrap_or("Find people and things to remove".into()),
        };
        tool("Remove Objects", &about, "yaad-eraser-symbolic", Some(j.find), |e| e.look_for_things(true));
        if j.find && !self.can_see()
            && let Some(ui) = self.ui()
        {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).margin_top(8).margin_bottom(12).build();
            if !yaad_models::has_runtime() {
                b.append(&words("This needs ONNX Runtime, which isn’t on this computer.", "sub"));
            } else if ui.fetch.busy(erase::JOB) {
                b.append(&words("Yaad downloads what it needs to see objects. This happens once.", "sub"));
                b.append(&crate::get::progress(&ui));
            } else {
                b.append(&words("Yaad needs a download to see what is in a photo. After that it all happens on this computer.", "sub"));
                crate::get::offer(&ui, &erase::SET).iter().for_each(|w| b.append(w));
            }
            list.append(&b);
            // The download began, or ended.
            ui.fetching.replace(Some(Box::new(glib::clone!(#[weak(rename_to = me)] self, move || {
                if !me.is_on() {
                    return;
                }
                if me.can_see() { me.look_for_things(false) } else { me.refill(Tab::Smart) }
            }))));
        }
        let framed = if j.framed { "This photo is framed well" } else { "Move the subject off the centre" };
        tool("Best Crop", framed, "yaad-crop-symbolic", Some(j.edit.ratio.is_some_and(|r| r == 1.25 || r == 0.8) && j.edit.shift != (0.0, 0.0)), |e| e.best_crop());
        tool("Copy Subject", "Cut the subject from the background", "yaad-copy-symbolic", None, |e| e.copy_subject());
        self.panel.append(&list);
    }

    fn fill_adjust(self: &Rc<Self>) {
        let Some(e) = self.job.borrow().as_ref().map(|j| j.edit.clone()) else { return };
        type Part = fn(&mut Edit) -> &mut f64;
        let all: [(&'static str, f64, Part); 4] = [
            ("Light", e.light, |e| &mut e.light),
            ("Contrast", e.contrast, |e| &mut e.contrast),
            ("Colour", e.colour, |e| &mut e.colour),
            ("Warmth", e.warmth, |e| &mut e.warmth),
        ];
        for (name, now, part) in all {
            let set = glib::clone!(#[weak(rename_to = me)] self, move |v: f64| me.change(name, |e, _| *part(e) = v.round()));
            self.panel.append(&slider(name, (-50.0, 50.0), now, |v| format!("{:.0}", v.round() + 0.0), set));
        }
    }

    fn fill_crop(self: &Rc<Self>) {
        let Some(e) = self.job.borrow().as_ref().map(|j| j.edit.clone()) else { return };
        let two = || gtk::Grid::builder().row_spacing(8).column_spacing(8).column_homogeneous(true).build();
        let grid = two();
        let mut first: Option<gtk::ToggleButton> = None;
        for (n, (name, ratio)) in [("Original", None), ("Square", Some(1.0)), ("4 : 5", Some(0.8)), ("16 : 9", Some(16.0 / 9.0))].into_iter().enumerate() {
            let b = gtk::ToggleButton::builder().label(name).name(name).hexpand(true).active(e.ratio == ratio).css_classes(["pickone", "text-button"]).build();
            b.set_group(first.as_ref());
            first.get_or_insert(b.clone());
            b.connect_toggled(glib::clone!(#[weak(rename_to = me)] self, move |b| {
                if b.is_active() {
                    me.change("", |e, size| {
                        e.ratio = ratio;
                        if ratio.is_none() {
                            (e.closer, e.shift) = (0.0, (0.0, 0.0));
                        }
                        e.settle(size);
                    });
                }
            }));
            grid.attach(&b, n as i32 % 2, n as i32 / 2, 1, 1);
        }
        self.panel.append(&grid);
        let grid = two();
        let turns: [(&str, &str, Change); 4] = [
            ("Turn Left", "yaad-left-turn-symbolic", |e| turn(e, 3)),
            ("Turn Right", "yaad-right-turn-symbolic", |e| turn(e, 1)),
            ("Mirror", "yaad-flip-symbolic", |e| e.mirror = !e.mirror),
            ("Flip", "yaad-flip-symbolic", |e| e.flip = !e.flip),
        ];
        for (n, (name, image, f)) in turns.into_iter().enumerate() {
            let b = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).build();
            let i = icon(image);
            if name == "Flip" {
                i.add_css_class("upended");
            }
            b.append(&i);
            b.append(&gtk::Label::new(Some(name)));
            let b = gtk::Button::builder().child(&b).name(name).hexpand(true).css_classes(["text-button"]).build();
            b.connect_clicked(glib::clone!(#[weak(rename_to = me)] self, move |_| {
                me.change("", |e, size| {
                    f(e);
                    e.settle(size);
                });
            }));
            grid.attach(&b, n as i32 % 2, n as i32 / 2, 1, 1);
        }
        self.panel.append(&grid);
        let set = glib::clone!(#[weak(rename_to = me)] self, move |v: f64| me.change("Straighten", |e, size| {
            e.straighten = v.round();
            e.settle(size);
        }));
        self.panel.append(&slider("Straighten", (-15.0, 15.0), e.straighten, |v| format!("{:.0}°", v.round() + 0.0), set));
        self.panel.append(&words("Drag the picture to move it. Scroll to come closer.", "sub"));
    }

    fn fill_mark(self: &Rc<Self>) {
        let grid = gtk::Box::builder().spacing(8).homogeneous(true).build();
        let mut first: Option<gtk::ToggleButton> = None;
        for (name, image, shape) in [
            ("Arrow", "yaad-arrow-symbolic", Shape::Arrow),
            ("Box", "yaad-box-symbolic", Shape::Box),
            ("Cover", "yaad-cover-symbolic", Shape::Cover),
        ] {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).valign(gtk::Align::Center).build();
            let i = icon(image);
            i.set_pixel_size(20);
            b.append(&i);
            b.append(&gtk::Label::new(Some(name)));
            let b = gtk::ToggleButton::builder().child(&b).name(name).active(self.shape.get() == shape).css_classes(["mark"]).build();
            b.set_group(first.as_ref());
            first.get_or_insert(b.clone());
            b.connect_toggled(glib::clone!(#[weak(rename_to = me)] self, move |b| {
                if b.is_active() {
                    me.shape.set(shape);
                    me.fill();
                }
            }));
            grid.append(&b);
        }
        self.panel.append(&grid);
        let cover = self.shape.get() == Shape::Cover;
        if !cover {
            // Room for the ring around the one that is chosen.
            let row = gtk::Box::builder().spacing(12).margin_start(4).margin_top(4).accessible_role(gtk::AccessibleRole::Group).build();
            named(&row, "Colour");
            let mut first: Option<gtk::ToggleButton> = None;
            for (n, (name, _)) in COLOURS.iter().enumerate() {
                let b = gtk::ToggleButton::builder().name(*name).tooltip_text(*name).active(self.colour.get() == n).css_classes(["ink", &name.to_lowercase()]).build();
                named(&b, name);
                b.set_group(first.as_ref());
                first.get_or_insert(b.clone());
                b.connect_toggled(glib::clone!(#[weak(rename_to = me)] self, move |b| {
                    if b.is_active() {
                        me.colour.set(n);
                    }
                }));
                row.append(&b);
            }
            self.panel.append(&row);
        }
        let hint = "Drag over a private part. The copy has a solid block there, so nobody can see below it.";
        self.panel.append(&words(if cover { hint } else { "Drag on the photo to draw." }, "dim"));
        let row = gtk::Box::builder().spacing(8).build();
        let none = self.job.borrow().as_ref().is_none_or(|j| j.edit.marks.is_empty());
        let acts: [(&str, Change); 2] = [("Undo Last", |e| _ = e.marks.pop()), ("Clear", |e| e.marks.clear())];
        for (name, f) in acts {
            let b = gtk::Button::builder().label(name).name(name).sensitive(!none).build();
            b.connect_clicked(glib::clone!(#[weak(rename_to = me)] self, move |_| {
                me.change("", |e, _| f(e));
                me.fill();
            }));
            row.append(&b);
        }
        self.panel.append(&row);
    }

    fn fill_trim(self: &Rc<Self>) {
        let job = self.job.borrow();
        let Some(f) = job.as_ref().and_then(|j| j.film.as_ref()) else { return };
        let strip = gtk::Box::builder().homogeneous(true).build();
        for t in &f.frames {
            strip.append(&gtk::Picture::builder().paintable(t).content_fit(gtk::ContentFit::Cover).build());
        }
        let line = gtk::DrawingArea::new();
        // An overlay takes the size of its child, and not of what lies on it.
        let size = gtk::Box::builder().height_request(56).build();
        let frames = strip;
        let strip = gtk::Overlay::builder().child(&size).overflow(gtk::Overflow::Hidden).css_classes(["frames"]).build();
        strip.add_overlay(&frames);
        strip.add_overlay(&line);
        line.set_draw_func(glib::clone!(#[weak(rename_to = me)] self, move |line, c, w, h| {
            let part = me.job.borrow().as_ref().and_then(|j| j.film.as_ref().map(|f| (f.from, f.to)));
            let Some((from, to)) = part else { return };
            let (w, h) = (f64::from(w), f64::from(h));
            c.set_source_rgba(0.0, 0.0, 0.0, 0.6);
            c.rectangle(0.0, 0.0, w * from, h);
            c.rectangle(w * to, 0.0, w * (1.0 - to), h);
            let _ = c.fill();
            let ink = line.color();
            c.set_source_rgb(ink.red().into(), ink.green().into(), ink.blue().into());
            rounded(c, (w * from + 1.5, 1.5, w * (to - from) - 3.0, h - 3.0), 10.0);
            c.set_line_width(3.0);
            let _ = c.stroke();
        }));
        self.panel.append(&strip);
        let new = words("", "body");
        let long = f.long;
        let tell = move |new: &gtk::Label, part: f64| new.set_markup(&format!("New length: <b>{}</b>", crate::player::clock(long * part)));
        tell(&new, f.to - f.from);
        for (name, now, end) in [("Start", f.from, false), ("End", f.to, true)] {
            let g = slider(name, (0.0, 1000.0), now * 1000.0, move |v| crate::player::clock(v / 1000.0 * long), {
                glib::clone!(#[weak(rename_to = me)] self, #[weak] line, #[weak] new, move |v: f64| {
                    me.remember(name);
                    let mut part = (0.0, 1.0);
                    if let Some(f) = me.job.borrow_mut().as_mut().and_then(|j| j.film.as_mut()) {
                        if end { f.to = (v / 1000.0).max(f.from + LEAST) } else { f.from = (v / 1000.0).min(f.to - LEAST) }
                        part = (f.from, f.to);
                    }
                    tell(&new, part.1 - part.0);
                    line.queue_draw();
                    me.allow();
                    me.seek(if end { part.1 } else { part.0 } * long);
                })
            });
            // It stops at the other one.
            if let Some(s) = find(g.upcast_ref(), name).and_downcast::<gtk::Scale>() {
                s.connect_change_value(glib::clone!(#[weak(rename_to = me)] self, #[upgrade_or] glib::Propagation::Proceed, move |s, _, v| {
                    let part = me.job.borrow().as_ref().and_then(|j| j.film.as_ref().map(|f| (f.from, f.to)));
                    let Some((from, to)) = part else { return glib::Propagation::Proceed };
                    let (low, high) = if end { ((from + LEAST) * 1000.0, 1000.0) } else { (0.0, (to - LEAST) * 1000.0) };
                    s.set_value(v.clamp(low, high));
                    glib::Propagation::Stop
                }));
            }
            self.panel.append(&g);
        }
        self.panel.append(&new);
    }

    // ---------------------------------------------------------- the smart

    /// Find what can be taken out. `flip`: it's the button, which also turns
    /// it off.
    fn look_for_things(self: &Rc<Self>, flip: bool) {
        let source = {
            let mut job = self.job.borrow_mut();
            let Some(j) = job.as_mut() else { return };
            if flip {
                j.find = !j.find;
            }
            let look = j.find && matches!(j.things, Things::No) && self.can_see();
            let source = j.source.clone().filter(|_| look);
            if source.is_some() {
                j.things = Things::Looking;
            }
            source
        };
        self.fill();
        let Some(source) = source else { return };
        self.wait(true);
        self.see(source, |me, _| me.refill(Tab::Smart));
    }

    /// Have a look at the photo, and go on with what is in it.
    fn see(self: &Rc<Self>, source: Arc<Pixels>, then: impl FnOnce(&Rc<Self>, &[Object]) + 'static) {
        let threads = self.ui().map_or(1, |ui| ui.settings.borrow().threads());
        self.work(move || erase::find(&source, threads), move |me, found| {
            me.wait(false);
            let all = match found {
                Ok(all) => all,
                Err(e) => {
                    if let Some(ui) = me.ui() {
                        ui.say(&format!("Yaad can’t look at this photo. {e}"), NOTHING);
                    }
                    Vec::new()
                }
            };
            if let Some(j) = &mut *me.job.borrow_mut() {
                j.things = Things::Here(all.iter().filter(|o| !j.gone.contains(o)).cloned().collect());
            }
            then(me, &all);
        });
    }

    /// A button on each thing that can be taken out.
    fn marks_on_things(self: &Rc<Self>) {
        let mut child = self.sheet.next_sibling();
        while let Some(c) = child {
            child = c.next_sibling();
            self.over.remove_overlay(&c);
        }
        let job = self.job.borrow();
        let Some(j) = job.as_ref().filter(|j| j.find && self.tab.get() == Tab::Smart) else { return };
        let Things::Here(all) = &j.things else { return };
        // Small ones lie on top of large ones, or nobody could reach them.
        let mut order: Vec<usize> = (0..all.len()).filter(|n| can_go(&all[*n])).take(12).collect();
        order.sort_by(|a, b| all[*b].share().total_cmp(&all[*a].share()));
        let quiet = order.len() > 3;
        for n in order {
            let say = format!("Remove {}", all[n].name.to_lowercase());
            let text = gtk::Label::builder().label(&say).halign(gtk::Align::Center).valign(gtk::Align::Start).css_classes(["say"]).build();
            // Above it, if there is room.
            if all[n].place[1] > 0.1 {
                text.add_css_class("above");
            }
            let b = gtk::Button::builder().child(&text).name(format!("thing {n}")).css_classes(["thing"]).build();
            if quiet {
                b.add_css_class("quiet");
            }
            named(&b, &say);
            b.connect_clicked(glib::clone!(#[weak(rename_to = me)] self, move |_| me.remove(n)));
            self.over.add_overlay(&b);
        }
    }

    /// Where the button of a thing is.
    fn place(&self, n: usize, w: f64, h: f64) -> Option<gdk::Rectangle> {
        let job = self.job.borrow();
        let j = job.as_ref()?;
        let Things::Here(all) = &j.things else { return None };
        let size = j.source.as_ref()?.dimensions();
        let [x, y, wide, tall] = all.get(n)?.place;
        let (left, top, width, height) = whole(j.edit.size(size), w, h);
        // Its corners, wherever they are after a turn.
        let corners = [(x, y), (x + wide, y), (x, y + tall), (x + wide, y + tall)].map(|c| j.edit.there(c, size));
        let ends = |v: [f64; 4]| (v.iter().copied().fold(1.0, f64::min).max(0.0), v.iter().copied().fold(0.0, f64::max).min(1.0));
        let ((l, r), (t, b)) = (ends(corners.map(|c| c.0)), ends(corners.map(|c| c.1)));
        let (wide, tall) = (((r - l) * width).max(24.0), ((b - t) * height).max(24.0));
        Some(gdk::Rectangle::new((left + l * width) as i32, (top + t * height) as i32, wide as i32, tall as i32))
    }

    fn remove(self: &Rc<Self>, n: usize) {
        if self.busy.is_visible() {
            return;
        }
        let what = self.job.borrow().as_ref().and_then(|j| match &j.things {
            Things::Here(all) => Some((all.get(n)?.clone(), j.source.clone()?)),
            _ => None,
        });
        let Some((thing, source)) = what else { return };
        self.remember("");
        self.wait(true);
        let before = source.clone();
        let (one, threads) = (thing.clone(), self.ui().map_or(1, |ui| ui.settings.borrow().threads()));
        let fill = move || {
            let mut img = (*source).clone();
            erase::take_out(&mut img, std::slice::from_ref(&one), threads).map(|()| img)
        };
        self.work(fill, move |me, done| {
            me.wait(false);
            let Some(ui) = me.ui() else { return };
            match done {
                Ok(img) => {
                    if let Some(j) = &mut *me.job.borrow_mut() {
                        j.source = Some(Arc::new(img));
                        if let Things::Here(all) = &mut j.things {
                            all.retain(|o| *o != thing);
                        }
                        j.gone.push(thing.clone());
                    }
                    me.fill();
                    me.paint();
                    let (back, name) = (Rc::downgrade(me), thing.name);
                    ui.say(&format!("{name} removed"), Some(move |_: &Rc<Ui>| back.upgrade().iter().for_each(|e| e.bring_back(&thing, &before))));
                }
                Err(e) => {
                    me.past.borrow_mut().pop();
                    ui.say(&format!("This can’t be removed. {e}"), NOTHING);
                }
            }
        });
    }

    /// What was taken out last, whatever was changed after it.
    fn bring_back(self: &Rc<Self>, thing: &Object, before: &Arc<Pixels>) {
        let Some(mut step) = self.job.borrow().as_ref().and_then(Job::step) else { return };
        if step.gone.last() == Some(thing) {
            self.remember("");
            step.gone.pop();
            step.source = before.clone();
            self.put(step);
        }
    }

    /// Is there what finds things, and is it on?
    fn can_see(&self) -> bool {
        let on = self.ui().is_some_and(|ui| crate::get::chosen(&ui.settings.borrow(), erase::JOB).is_some());
        on && erase::SET.here() && yaad_models::has_runtime()
    }

    fn best_crop(self: &Rc<Self>) {
        let on = self.job.borrow().as_ref().is_some_and(|j| j.edit.ratio.is_some_and(|r| r == 1.25 || r == 0.8) && j.edit.shift != (0.0, 0.0));
        if on {
            self.change("", |e, _| (e.ratio, e.closer, e.shift) = (None, 0.0, (0.0, 0.0)));
            return self.fill();
        }
        let Some((source, item, edit)) = self.job.borrow().as_ref().and_then(|j| Some((j.source.clone()?, j.item.clone(), j.edit.clone()))) else { return };
        let faces = self.ui().map(|ui| ui.state.borrow().faces(&item)).unwrap_or_default();
        let faces: Vec<[f64; 4]> = faces.iter().map(|f| f.place).filter(|p| p[2] > 0.0).collect();
        let look = move || {
            // Turned as it will be, but whole.
            let size = source.dimensions();
            let turned = Edit { quarters: edit.quarters, mirror: edit.mirror, flip: edit.flip, ..Edit::default() };
            let small = yaad_thumb::fit(turned.apply(&source, Balance::default()), 800);
            let keep: Vec<[f64; 4]> = faces.iter().map(|[x, y, w, h]| {
                let (a, b) = (turned.there((*x, *y), size), turned.there((x + w, y + h), size));
                [a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs()]
            }).collect();
            let ratio = if small.width() >= small.height() { 1.25 } else { 0.8 };
            yaad_edit::best_crop(&small, ratio, &keep).map(|(closer, shift)| (ratio, closer, shift))
        };
        self.work(look, |me, best| {
            match best {
                Some((ratio, closer, (x, y))) => me.change("", |e, size| {
                    (e.ratio, e.closer, e.shift) = (Some(ratio), closer, (x, y));
                    e.settle(size);
                }),
                None => {
                    if let Some(j) = &mut *me.job.borrow_mut() {
                        j.framed = true;
                    }
                }
            }
            me.refill(Tab::Smart);
        });
    }

    fn copy_subject(self: &Rc<Self>) {
        if !self.can_see() {
            // The same download, and the words about it.
            let off = self.job.borrow().as_ref().is_some_and(|j| !j.find);
            return if off { self.look_for_things(true) } else { self.fill() };
        }
        let Some(ready) = self.job.borrow().as_ref().and_then(|j| Some((j.source.clone()?, j.edit.clone(), j.balance, match &j.things {
            Things::Here(all) => Some(all.clone()),
            _ => None,
        }))) else { return };
        if self.busy.is_visible() {
            return;
        }
        self.wait(true);
        let (source, edit, balance, known) = ready;
        let threads = self.ui().map_or(1, |ui| ui.settings.borrow().threads());
        let cut = move || {
            let all = known.map_or_else(|| erase::find(&source, threads), Ok)?;
            let Some(one) = erase::subject(&all) else { return Ok(None) };
            // Its colours and covers, but not the crop.
            let looks = Edit { quarters: 0, mirror: false, flip: false, straighten: 0.0, ratio: None, closer: 0.0, shift: (0.0, 0.0), ..edit };
            let img = looks.apply(&source, balance);
            let (w, h) = img.dimensions();
            let alpha = one.cut(&img, w as usize, h as usize);
            let on = |i: &usize| alpha[*i] > 20;
            let all = || (0..alpha.len()).filter(on);
            let w = w as usize;
            let Some(((l, r), (t, b))) = all().map(|i| i % w).min().zip(all().map(|i| i % w).max()).zip(all().map(|i| i / w).min().zip(all().map(|i| i / w).max())) else {
                return Ok(None);
            };
            let mut out = Vec::with_capacity((r - l + 1) * (b - t + 1) * 4);
            for y in t..=b {
                for x in l..=r {
                    out.extend(img.get_pixel(x as u32, y as u32).0);
                    out.push(alpha[y * w + x]);
                }
            }
            Ok::<_, String>(Some((r - l + 1, b - t + 1, out)))
        };
        self.work(cut, |me, done| {
            me.wait(false);
            let Some(ui) = me.ui() else { return };
            match done {
                Ok(Some((w, h, rgba))) => {
                    let bytes = glib::Bytes::from_owned(rgba);
                    let t = gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, w * 4);
                    ui.window.clipboard().set_texture(&t);
                    ui.say("Subject copied", NOTHING);
                }
                Ok(None) => ui.say("No subject found in this photo", NOTHING),
                Err(e) => ui.say(&format!("The subject can’t be copied. {e}"), NOTHING),
            }
        });
    }

    // ------------------------------------------------------- on the photo

    /// Where the photo is drawn, and its size.
    fn frame(&self) -> Option<(f64, f64, f64, f64)> {
        let job = self.job.borrow();
        let j = job.as_ref()?;
        Some(whole(j.edit.size(j.source.as_ref()?.dimensions()), f64::from(self.sheet.width()), f64::from(self.sheet.height())))
    }

    fn draw_lines(&self, c: &gtk::cairo::Context, _: f64, _: f64) {
        let Some((x, y, w, h)) = self.frame().filter(|_| self.tab.get() == Tab::Crop) else { return };
        c.set_source_rgba(1.0, 1.0, 1.0, 0.5);
        c.set_line_width(1.0);
        for n in [1.0, 2.0] {
            c.move_to(x + w * n / 3.0, y);
            c.line_to(x + w * n / 3.0, y + h);
            c.move_to(x, y + h * n / 3.0);
            c.line_to(x + w, y + h * n / 3.0);
        }
        let _ = c.stroke();
        c.set_source_rgb(1.0, 1.0, 1.0);
        c.set_line_width(2.0);
        c.rectangle(x + 1.0, y + 1.0, w - 2.0, h - 2.0);
        let _ = c.stroke();
    }

    fn gestures(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        let from = Rc::new(Cell::new((0.0, 0.0)));
        let start = from.clone();
        drag.connect_drag_begin(glib::clone!(#[weak(rename_to = me)] self, move |_, x, y| {
            start.set((0.0, 0.0));
            if me.tab.get() == Tab::Mark && me.saving.borrow().is_none() {
                me.draw_from(x, y);
            }
        }));
        let last = from.clone();
        drag.connect_drag_update(glib::clone!(#[weak(rename_to = me)] self, move |g, x, y| {
            let Some((_, _, w, h)) = me.frame() else { return };
            let before = last.replace((x, y));
            if me.tab.get() == Tab::Crop && me.saving.borrow().is_none() {
                me.change("Drag", |e, size| e.drag(((x - before.0) / w, (y - before.1) / h), size));
            } else if me.drawing.get()
                && let Some(at) = g.start_point()
            {
                me.draw_to(at.0 + x, at.1 + y);
            }
        }));
        drag.connect_drag_end(glib::clone!(#[weak(rename_to = me)] self, move |_, x, y| {
            if me.drawing.take() {
                // A click is no mark.
                if x.hypot(y) < 6.0 {
                    me.past.borrow_mut().pop();
                    if let Some(j) = &mut *me.job.borrow_mut() {
                        j.edit.marks.pop();
                    }
                    me.paint();
                }
                me.last.set(("", None));
                me.fill();
            }
        }));
        self.sheet.add_controller(drag);
        let closer = glib::clone!(#[weak(rename_to = me)] self, move |by: f64| {
            if me.tab.get() == Tab::Crop && me.saving.borrow().is_none() {
                me.change("Closer", |e, size| {
                    e.closer = ((1.0 + e.closer) * by - 1.0).clamp(0.0, 5.0);
                    e.settle(size);
                });
            }
        });
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let to = closer.clone();
        wheel.connect_scroll(move |_, _, y| {
            to(1.1f64.powf(-y));
            glib::Propagation::Stop
        });
        self.sheet.add_controller(wheel);
        let pinch = gtk::GestureZoom::new();
        let before = Rc::new(Cell::new(1.0));
        let was = before.clone();
        pinch.connect_begin(move |_, _| was.set(1.0));
        pinch.connect_scale_changed(move |_, s| closer(s / before.replace(s)));
        self.sheet.add_controller(pinch);
    }

    /// From a point of the window to one of the photo.
    fn on_photo(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let (l, t, w, h) = self.frame()?;
        let job = self.job.borrow();
        let j = job.as_ref()?;
        let at = (((x - l) / w).clamp(0.0, 1.0), ((y - t) / h).clamp(0.0, 1.0));
        Some(j.edit.back(at, j.source.as_ref()?.dimensions()))
    }

    fn draw_from(self: &Rc<Self>, x: f64, y: f64) {
        let Some(at) = self.on_photo(x, y) else { return };
        let mark = Mark { shape: self.shape.get(), from: at, to: at, colour: COLOURS[self.colour.get()].1 };
        self.drawing.set(true);
        self.last.set(("", None));
        self.change("Mark", |e, _| e.marks.push(mark));
    }

    fn draw_to(self: &Rc<Self>, x: f64, y: f64) {
        let Some(at) = self.on_photo(x, y) else { return };
        if let Some(m) = self.job.borrow_mut().as_mut().and_then(|j| j.edit.marks.last_mut()) {
            m.to = at;
        }
        self.paint();
    }

    // ------------------------------------------------------------ to disk

    pub fn save(self: &Rc<Self>) {
        if !self.save.is_sensitive() {
            return;
        }
        let ready = self.job.borrow().as_ref().map(|j| {
            let part = j.film.as_ref().map(|f| (f.from * f.long, f.to * f.long));
            (j.item.clone(), j.develop, j.edit.clone(), j.balance, j.gone.clone(), part)
        });
        let Some((item, develop, edit, balance, gone, part)) = ready else { return };
        let path = PathBuf::from(&*item.key.0);
        let (taken, place) = (item.photo.file.taken.clone(), item.photo.file.place);
        let threads = self.ui().map_or(1, |ui| ui.settings.borrow().threads());
        let stop = Arc::new(AtomicBool::new(false));
        self.saving.replace(Some(stop.clone()));
        self.allow();
        self.panel.set_sensitive(false);
        self.save.set_label("Saving…");
        self.wait(part.is_none());
        let (tell, told) = async_channel::unbounded();
        let ended = stop.clone();
        let work = move || {
            if let Some(part) = part {
                let to = free(&path, &["mp4", "webm"]);
                let when = unix(&taken);
                return crate::photo::cut(&path, &to, part, when, &edit, &stop, |n| _ = tell.try_send(n));
            }
            let mut img = if develop { crate::photo::develop(&path, u32::MAX) } else { crate::photo::make(&path, u32::MAX) }?;
            erase::take_out(&mut img, &gone, threads)?;
            let new = edit.apply(&img, balance);
            drop(img);
            let jpeg = yaad_copy::dress(yaad_thumb::jpeg(&new)?, &path, &taken, place);
            if stop.load(Ordering::Relaxed) {
                return Err("it was stopped".into());
            }
            put(&free(&path, &["jpg"]).with_added_extension("jpg"), &jpeg)
        };
        let me = self.clone();
        glib::spawn_future_local(async move {
            let work = gio::spawn_blocking(work);
            while let Ok(n) = told.recv().await {
                me.save.set_label(&format!("Saving {:.0}%", n * 100.0));
            }
            let done = work.await.unwrap_or_else(|_| Err("Something went wrong.".into()));
            me.save.set_label("Save Copy");
            me.panel.set_sensitive(true);
            let stopped = ended.load(Ordering::Relaxed);
            let mine = me.saving.take().is_some() || stopped;
            if !me.is_on() || !mine {
                return;
            }
            me.wait(false);
            me.allow();
            let Some(ui) = me.ui().filter(|_| !stopped) else { return };
            match done {
                Ok(()) => {
                    me.end();
                    ui.say("Copy saved beside the original", NOTHING);
                }
                Err(e) => ui.say(&format!("The copy can’t be saved. {e}"), NOTHING),
            }
        });
    }
}

impl Job {
    fn step(&self) -> Option<Step> {
        let part = self.film.as_ref().map_or((0.0, 1.0), |f| (f.from, f.to));
        Some(Step { edit: self.edit.clone(), source: self.source.clone()?, gone: self.gone.clone(), part })
    }
}

/// A quarter to the right, `by` times. What is in the crop stays there.
fn turn(e: &mut Edit, by: u8) {
    // Seen in a mirror, right is left.
    let by = if e.mirror != e.flip { 4 - by } else { by };
    for _ in 0..by {
        e.shift = (-e.shift.1, e.shift.0);
        e.quarters = (e.quarters + 1) % 4;
    }
}

/// So large that nothing would be left to fill it with.
fn can_go(o: &Object) -> bool {
    o.share() < 0.4
}

/// Where a photo of this size is when all of it is in a window: left, top,
/// width and height.
fn whole((w, h): (u32, u32), wide: f64, tall: f64) -> (f64, f64, f64, f64) {
    let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
    let by = (wide / w).min(tall / h);
    ((wide - w * by) / 2.0, (tall - h * by) / 2.0, w * by, h * by)
}

fn rounded(c: &gtk::cairo::Context, (x, y, w, h): (f64, f64, f64, f64), r: f64) {
    use std::f64::consts::FRAC_PI_2 as Q;
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    c.new_sub_path();
    c.arc(x + w - r, y + r, r, -Q, 0.0);
    c.arc(x + w - r, y + h - r, r, 0.0, Q);
    c.arc(x + r, y + h - r, r, Q, 2.0 * Q);
    c.arc(x + r, y + r, r, 2.0 * Q, 3.0 * Q);
    c.close_path();
}

fn find(from: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if from.widget_name() == name {
        return Some(from.clone());
    }
    let mut child = from.first_child();
    while let Some(c) = child {
        if let Some(w) = find(&c, name) {
            return Some(w);
        }
        child = c.next_sibling();
    }
    None
}

/// A name for the copy, without its ending, that no file has: "IMG_1 (edited)".
fn free(path: &Path, endings: &[&str]) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    // A copy of a copy doesn't need the word twice.
    let stem = stem.rsplit_once(" (edited").filter(|(_, n)| n.ends_with(')')).map_or(&*stem, |s| s.0);
    let name = |n: u32| path.with_file_name(if n < 2 { format!("{stem} (edited)") } else { format!("{stem} (edited {n})") });
    (1..).map(name).find(|to| endings.iter().all(|e| !to.with_added_extension(e).exists())).unwrap_or_else(|| name(1))
}

/// Write a file that isn't there yet, whole or not at all.
fn put(to: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::File::create_new(to).map_err(|e| e.to_string())?;
    f.write_all(bytes).and_then(|()| f.sync_all()).map_err(|e| {
        let _ = std::fs::remove_file(to);
        e.to_string()
    })
}

/// `2026-07-18 09:30:00`, by the clock of this place.
fn unix(taken: &str) -> Option<i64> {
    let zone = glib::TimeZone::local();
    glib::DateTime::from_iso8601(&taken.replace(' ', "T"), Some(&zone)).ok().map(|t| t.to_unix())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_never_takes_the_place_of_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.b.heic");
        let to = |p: &Path| free(p, &["jpg"]).file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(to(&photo), "a.b (edited)");
        std::fs::write(dir.path().join("a.b (edited).jpg"), b"x").unwrap();
        assert_eq!(to(&photo), "a.b (edited 2)");
        assert_eq!(to(&dir.path().join("a.b (edited).jpg")), "a.b (edited 2)");
        assert!(put(&dir.path().join("a.b (edited).jpg"), b"y").is_err());
    }

    #[test]
    fn turns_with_the_crop() {
        // What is seen stays, however often it turns.
        for (mirror, flip) in [(false, false), (true, false), (true, true)] {
            let mut e = Edit { ratio: Some(1.0), shift: (0.1, 0.0), closer: 0.5, mirror, flip, ..Edit::default() };
            let size = (600, 400);
            e.settle(size);
            let middle = e.back((0.5, 0.5), size);
            let left = e.back((0.0, 0.5), size);
            turn(&mut e, 1);
            let now = e.back((0.5, 0.5), size);
            assert!((middle.0 - now.0).abs() < 0.01 && (middle.1 - now.1).abs() < 0.01, "{middle:?} {now:?}");
            // What was on the left is at the top.
            let top = e.back((0.5, 0.0), size);
            assert!((left.0 - top.0).abs() < 0.01 && (left.1 - top.1).abs() < 0.01, "{left:?} {top:?}");
        }
    }
}
