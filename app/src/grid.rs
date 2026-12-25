//! The wall of photos: a list whose rows are headings, photos side by side,
//! or covers. A line of photos can hold two rows of them. Only the rows on screen exist, so size doesn't matter.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::glib::BoxedAnyObject;
use gtk::prelude::*;
use gtk::{gio, glib};

use crate::state::{Item, Scrap, Who};
use crate::thumbs::{Key, Size, Slot, Thumbs};

#[derive(Clone)]
pub struct Tile {
    pub item: Rc<Item>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// How many photos of this moment there are, if more than one.
    pub stack: usize,
    /// Why a search found it.
    pub why: Rc<str>,
}

/// Looks the same. The library may have been read again since.
impl PartialEq for Tile {
    fn eq(&self, b: &Tile) -> bool {
        let same = |a: &Item, b: &Item| {
            (a.id(), &a.key, a.photo.favourite, &a.caption, a.has_raw(), a.live().is_some())
                == (b.id(), &b.key, b.photo.favourite, &b.caption, b.has_raw(), b.live().is_some())
        };
        (self.x, self.y, self.width, self.height, self.stack) == (b.x, b.y, b.width, b.height, b.stack)
            && self.why == b.why
            && (Rc::ptr_eq(&self.item, &b.item) || same(&self.item, &b.item))
    }
}

/// Where a cover leads.
#[derive(Clone, Debug, PartialEq)]
pub enum Goal {
    Month(i32, u32),
    Year(i32),
    Thing(String),
    Photo(i64),
    Folder(String),
    Album(i64),
    /// One that was locked.
    Locked(String),
    Person(Who),
    /// All photos of a memory, or play it.
    Memory(String),
    Play(String),
    Birthday(i64),
    People,
    CleanUp,
}

/// Something that wants a look, above the photos.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub key: Key,
    pub kind: String,
    pub title: String,
    pub sub: String,
    pub goal: Goal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cover {
    /// Nothing to show yet: an empty album.
    pub key: Option<Key>,
    pub title: String,
    pub sub: String,
    pub goal: Goal,
}

impl Cover {
    fn round(&self) -> bool {
        matches!(self.goal, Goal::Person(_))
    }
}

#[derive(Clone, PartialEq)]
pub enum Line {
    Heading { title: String, sub: String, month: Option<(i32, u32)> },
    /// The name of an album group, and a way to change it.
    Group { name: String, sub: String },
    Photos { tiles: Vec<Tile>, height: i32, gap: i32 },
    Covers { covers: Vec<Cover>, width: i32, height: i32 },
    Detail { key: Key, kind: String, title: String, sub: String, edit: Option<Goal>, more: Option<(String, Goal)> },
    /// The memory of today.
    Hero { key: Key, title: String, sub: String, id: String },
    Strip { cards: Vec<Card> },
    /// Photos that could go, and whether they will.
    Heap { title: String, sub: String, scraps: Vec<Scrap> },
    /// Is somebody in these two faces the same?
    Ask { faces: [Key; 2], name: String, ask: yaad_library::Ask },
    Space(i32),
}

/// What the grid tells the window.
pub enum Did {
    Photo(i64),
    Cover(Goal),
    Edit(Goal),
    Answer(yaad_library::Ask, Option<bool>),
    /// This photo goes, or stays.
    Mark(i64, bool),
    EditGroup(String),
    /// All photos of this page.
    Share,
    /// Tab was pressed: on to what comes after the photos, or back.
    Leave(gtk::DirectionType),
}

struct Shown {
    button: gtk::Button,
    check: gtk::Image,
}

struct Picture {
    slot: Slot,
    key: Key,
    size: Size,
}

enum Held {
    Photo(i64),
    /// Which of the buttons in its line.
    Button(usize),
}

struct Built {
    item: gtk::ListItem,
    line: gtk::Widget,
    pictures: Vec<Picture>,
    /// Photos that are not on their row yet: the list makes some 200 rows at
    /// a time, and only a few of them come near the screen.
    tiles: Vec<Tile>,
    near: bool,
}

pub struct Grid {
    pub view: gtk::ListView,
    pub scroll: gtk::ScrolledWindow,
    store: gio::ListStore,
    lines: RefCell<Vec<Line>>,
    side: Cell<i32>,
    thumbs: Rc<Thumbs>,
    /// The lines that exist right now, and the pictures in them.
    built: RefCell<Vec<Built>>,
    /// Pictures of the line that is being built.
    fresh: RefCell<Vec<Picture>>,
    looking: Cell<bool>,
    /// Counts the ways to a date: a new one ends the one before.
    jumps: Cell<u32>,
    hidden: Cell<bool>,
    did: Box<dyn Fn(Did)>,
    /// Which photos are ticked, while selecting.
    picked: RefCell<Option<std::collections::BTreeSet<i64>>>,
    shown: RefCell<HashMap<i64, Shown>>,
}

impl Grid {
    pub fn new(thumbs: Rc<Thumbs>, did: impl Fn(Did) + 'static) -> Rc<Grid> {
        let store = gio::ListStore::new::<BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let view = gtk::ListView::builder()
            .model(&gtk::NoSelection::new(Some(store.clone())))
            .factory(&factory)
            .css_classes(["wall"])
            .build();
        crate::dialogs::named(&view, "Photos");
        let scroll = gtk::ScrolledWindow::builder()
            // Not Never: rows made for a wide window would keep it wide.
            .hscrollbar_policy(gtk::PolicyType::External)
            .vexpand(true)
            .hexpand(true)
            .child(&view)
            .build();
        let me = Rc::new(Grid {
            view,
            scroll,
            store,
            lines: RefCell::default(),
            side: Cell::new(48),
            thumbs,
            built: RefCell::default(),
            fresh: RefCell::default(),
            looking: Cell::default(),
            jumps: Cell::default(),
            hidden: Cell::default(),
            did: Box::new(did),
            picked: RefCell::default(),
            shown: RefCell::default(),
        });
        let line = |o: &glib::Object| {
            let li = o.downcast_ref::<gtk::ListItem>().expect("a list item").clone();
            let line = li.item().and_downcast::<BoxedAnyObject>().map(|b| b.borrow::<Line>().clone());
            (li, line)
        };
        factory.connect_setup(|_, o| {
            let li = o.downcast_ref::<gtk::ListItem>().expect("a list item");
            li.set_activatable(false);
            li.set_selectable(false);
            li.set_focusable(false);
        });
        let weak = Rc::downgrade(&me);
        factory.connect_bind(move |_, o| {
            let (Some(me), (li, Some(line))) = (weak.upgrade(), line(o)) else { return };
            let built = me.build(&line);
            li.set_child(Some(&built));
            let pictures = me.fresh.take();
            let tiles = if let Line::Photos { tiles, .. } = line { tiles } else { Vec::new() };
            let any = !pictures.is_empty() || !tiles.is_empty();
            me.built.borrow_mut().push(Built { item: li, line: built, pictures, tiles, near: false });
            if any {
                me.look();
            }
        });
        let weak = Rc::downgrade(&me);
        factory.connect_unbind(move |_, o| {
            let (li, l) = line(o);
            let child = li.child();
            if let Some(me) = weak.upgrade() {
                me.built.borrow_mut().retain(|b| Some(&b.line) != child.as_ref());
            }
            if let (Some(me), Some(Line::Photos { tiles, .. })) = (weak.upgrade(), l) {
                let mut shown = me.shown.borrow_mut();
                for t in tiles {
                    // The same photo may already be on its new row.
                    let mine = shown.get(&t.item.id()).is_some_and(|s| {
                        child.as_ref().is_some_and(|c| s.button.is_ancestor(c))
                    });
                    if mine {
                        shown.remove(&t.item.id());
                    }
                }
            }
            li.set_child(gtk::Widget::NONE);
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, state| {
            use gtk::gdk::ModifierType;
            let free = !state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK);
            if weak.upgrade().is_some_and(|me| free && me.key(key)) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        me.scroll.add_controller(keys);
        // The rows can't have the focus, so Tab stops at the frame around them:
        // on to the first photo in sight.
        let weak = Rc::downgrade(&me);
        me.scroll.connect_has_focus_notify(move |s| {
            if let Some(me) = weak.upgrade().filter(|_| s.has_focus()) {
                // A new page has no rows yet.
                glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
                    if me.scroll.has_focus() {
                        me.enter();
                    }
                });
            }
        });
        let weak = Rc::downgrade(&me);
        me.scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(me) = weak.upgrade() {
                me.look();
            }
        });
        me
    }

    /// While nobody sees the window, no picture stays in memory.
    pub fn hide(self: &Rc<Self>, on: bool) {
        self.hidden.set(on);
        if on {
            for b in self.built.borrow_mut().iter_mut().filter(|b| b.near) {
                b.near = false;
                b.pictures.iter().for_each(|p| self.thumbs.hide(&p.slot));
            }
            self.thumbs.forget();
        } else {
            self.look();
        }
    }

    /// The files may be readable now: ask again for pictures that failed.
    pub fn again(&self) {
        for p in self.built.borrow().iter().filter(|b| b.near).flat_map(|b| &b.pictures) {
            if p.slot.picture.paintable().is_none() {
                self.thumbs.show(&p.slot, &p.key, p.size);
            }
        }
    }

    /// The list keeps many more lines than fit on the screen. Only those near
    /// it get their pictures, and lose them again when they are far away.
    fn look(self: &Rc<Self>) {
        if self.hidden.get() || self.looking.replace(true) {
            return;
        }
        let (me, wait) = (self.clone(), Cell::new(true));
        // New lines have a place only after the next frame.
        self.view.add_tick_callback(move |_, _| {
            if wait.replace(false) {
                return glib::ControlFlow::Continue;
            }
            me.looking.set(false);
            let mut built = me.built.borrow_mut();
            // Lines out of sight have no place of their own, only a number.
            let seen: Vec<u32> = built.iter().filter(|b| b.line.is_mapped()).map(|b| b.item.position()).collect();
            let (Some(first), Some(last)) = (seen.iter().min(), seen.iter().max()) else {
                return glib::ControlFlow::Break;
            };
            let screen = last - first + 2;
            for b in built.iter_mut() {
                let at = b.item.position();
                let away = first.saturating_sub(at).max(at.saturating_sub(*last));
                if !b.near && away <= screen {
                    b.near = true;
                    me.fill(b);
                    b.pictures.iter().for_each(|p| me.thumbs.show(&p.slot, &p.key, p.size));
                } else if b.near && away > screen * 2 {
                    b.near = false;
                    b.pictures.iter().for_each(|p| me.thumbs.hide(&p.slot));
                }
            }
            // The last wish comes first: those in sight.
            for b in built.iter().filter(|b| b.near && b.line.is_mapped()) {
                b.pictures.iter().for_each(|p| me.thumbs.hurry(&p.slot, &p.key, p.size));
            }
            glib::ControlFlow::Break
        });
    }

    fn fill(self: &Rc<Self>, b: &mut Built) {
        let Some(row) = b.line.downcast_ref::<gtk::Fixed>() else { return };
        for t in std::mem::take(&mut b.tiles) {
            row.put(&self.tile(&t), f64::from(t.x), f64::from(t.y));
        }
        b.pictures.append(&mut self.fresh.borrow_mut());
    }

    /// Show these lines, this far from the sides. Those that stay the same
    /// stay where they are.
    pub fn set(self: &Rc<Self>, lines: Vec<Line>, side: i32) {
        if self.side.replace(side) != side {
            self.renew();
        }
        let (start, cut, new) = {
            let old = self.lines.borrow();
            let same = |a: &Line, b: &Line| a == b;
            let start = old.iter().zip(&lines).take_while(|(a, b)| same(a, b)).count();
            let end = old[start..].iter().rev().zip(lines[start..].iter().rev()).take_while(|(a, b)| same(a, b)).count();
            let new: Vec<BoxedAnyObject> =
                lines[start..lines.len() - end].iter().cloned().map(BoxedAnyObject::new).collect();
            (start, old.len() - end - start, new)
        };
        self.lines.replace(lines);
        if cut > 0 || !new.is_empty() {
            let top = self.scroll.vadjustment().value() < 1.0;
            // The keyboard's row goes, and a new one takes its place. Without
            // this it would be at the next button there is, and that may be
            // the one for Trash: the frame holds it until the row is there.
            let held = self.held().filter(|h| (start..start + cut).contains(&h.0));
            if held.is_some() {
                self.scroll.grab_focus();
            }
            self.store.splice(start as u32, cut as u32, &new);
            // The list holds on to what it shows: what is new above that
            // would be out of sight.
            if top && start < 3 {
                self.top();
            }
            if let Some((line, at)) = held {
                let me = self.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(40), move || {
                    let row = me.built.borrow().iter().find(|b| b.item.position() as usize == line).map(|b| b.line.clone());
                    match at {
                        _ if !me.scroll.has_focus() => {}
                        Held::Photo(id) => _ = me.focus(id),
                        Held::Button(n) => _ = row.and_then(|r| Some(buttons(&r).get(n)?.grab_focus())),
                    }
                });
            }
        }
    }

    /// The line and the button the keyboard is at.
    fn held(&self) -> Option<(usize, Held)> {
        let focus = self.view.root()?.focus()?;
        let built = self.built.borrow();
        let b = built.iter().find(|b| focus.is_ancestor(&b.line))?;
        let photo = self.shown.borrow().iter().find(|s| *s.1.button.upcast_ref::<gtk::Widget>() == focus).map(|s| Held::Photo(*s.0));
        let button = || buttons(&b.line).iter().position(|w| *w == focus).map(Held::Button);
        Some((b.item.position() as usize, photo.or_else(button)?))
    }

    /// Make everything anew: the screen has other pixels now.
    pub fn renew(&self) {
        self.lines.borrow_mut().clear();
        self.store.remove_all();
    }

    /// Back to the first line.
    pub fn top(&self) {
        if self.store.n_items() > 0 {
            self.view.scroll_to(0, gtk::ListScrollFlags::NONE, None);
        }
        self.scroll.vadjustment().set_value(0.0);
    }

    /// To a month's heading, or the first cover of a year.
    pub fn jump(self: &Rc<Self>, year: i32, month: Option<u32>) {
        self.to(|l| match (l, month) {
            (Line::Heading { month: at, .. }, Some(m)) => *at == Some((year, m)),
            (Line::Covers { covers, .. }, None) => covers.iter().any(|c| matches!(c.goal, Goal::Month(y, _) if y == year)),
            _ => false,
        });
    }

    /// Bring a line to the top. The list only guesses how tall the lines are
    /// that it hasn't made yet, so go there, look, and put it right.
    fn to(self: &Rc<Self>, is: impl Fn(&Line) -> bool) {
        let Some(at) = self.lines.borrow().iter().position(is) else { return };
        let at = at as u32;
        self.view.scroll_to(at, gtk::ListScrollFlags::NONE, None);
        let mine = self.jumps.get() + 1;
        self.jumps.set(mine);
        let (me, left, still) = (self.clone(), Cell::new(40), Cell::new(0));
        self.view.add_tick_callback(move |view, _| {
            left.set(left.get() - 1);
            if left.get() == 0 || me.jumps.get() != mine || at >= me.store.n_items() {
                return glib::ControlFlow::Break;
            }
            let place = me.built.borrow().iter().find(|b| b.item.position() == at && b.line.is_mapped()).and_then(|b| {
                Some(b.line.compute_bounds(view)?.y())
            });
            let Some(y) = place else {
                view.scroll_to(at, gtk::ListScrollFlags::NONE, None);
                return glib::ControlFlow::Continue;
            };
            let bar = me.scroll.vadjustment();
            let to = (bar.value() + f64::from(y) - 12.0).clamp(0.0, (bar.upper() - bar.page_size()).max(0.0));
            if (to - bar.value()).abs() > 1.0 {
                still.set(0);
                bar.set_value(to);
            } else {
                still.set(still.get() + 1);
            }
            if still.get() > 3 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }

    /// The list moves between rows; people move between photos.
    fn key(self: &Rc<Self>, key: gtk::gdk::Key) -> bool {
        use gtk::gdk::Key;
        let bar = self.scroll.vadjustment();
        let page = bar.page_size() * 0.9;
        match key {
            Key::Page_Down => bar.set_value(bar.value() + page),
            Key::Page_Up => bar.set_value(bar.value() - page),
            Key::Home => self.top(),
            Key::End if self.store.n_items() > 0 => {
                self.view.scroll_to(self.store.n_items() - 1, gtk::ListScrollFlags::NONE, None);
            }
            Key::Tab | Key::ISO_Left_Tab => {
                let Some((line, _)) = self.here() else { return false };
                let way = if key == Key::ISO_Left_Tab { gtk::DirectionType::TabBackward } else { gtk::DirectionType::TabForward };
                // Tab goes on to each button, but not to each photo.
                if self.in_rows(line) || !(self.within(line, way) || self.step(line, key == Key::Tab)) {
                    (self.did)(Did::Leave(way));
                }
                return true;
            }
            Key::Left | Key::Right | Key::Up | Key::Down => {
                let Some(from) = self.here() else { return false };
                let (way, turn) = match key {
                    Key::Left => (Way::Left, gtk::DirectionType::Left),
                    Key::Right => (Way::Right, gtk::DirectionType::Right),
                    Key::Up => (Way::Up, gtk::DirectionType::Up),
                    _ => (Way::Down, gtk::DirectionType::Down),
                };
                let on = matches!(way, Way::Right | Way::Down);
                if !self.in_rows(from.0) {
                    if !self.within(from.0, turn) {
                        self.step(from.0, on);
                    }
                    return true;
                }
                if let Some((line, n)) = beside(&self.lines.borrow(), from, way) {
                    self.view.scroll_to(line as u32, gtk::ListScrollFlags::NONE, None);
                    let to = self.built.borrow_mut().iter_mut().find(|b| b.item.position() as usize == line).map(|b| {
                        self.fill(b);
                        b.line.clone()
                    });
                    if let Some(b) = to.and_then(|l| kids(&l).nth(n)) {
                        b.grab_focus();
                    }
                } else {
                    self.step(from.0, on);
                }
                return true;
            }
            _ => return false,
        }
        let me = self.clone();
        // When the lines are in their place.
        glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || me.enter());
        true
    }

    /// The line and the number of the photo or cover the keyboard is at.
    fn here(&self) -> Option<(usize, usize)> {
        let focus = self.view.root()?.focus()?;
        let built = self.built.borrow();
        let b = built.iter().find(|b| focus.is_ancestor(&b.line))?;
        Some((b.item.position() as usize, kids(&b.line).position(|k| k == focus || focus.is_ancestor(&k))?))
    }

    /// Photos and covers have places that `beside` knows. Other lines are
    /// cards and buttons.
    fn in_rows(&self, line: usize) -> bool {
        matches!(self.lines.borrow().get(line), Some(Line::Photos { .. } | Line::Covers { .. }))
    }

    /// On to the next button in this line, if there is one.
    fn within(self: &Rc<Self>, line: usize, way: gtk::DirectionType) -> bool {
        let line = self.built.borrow_mut().iter_mut().find(|b| b.item.position() as usize == line).map(|b| {
            self.fill(b);
            b.line.clone()
        });
        line.is_some_and(|l| l.child_focus(way))
    }

    /// On to the next line that takes the keyboard, or back to the one before.
    fn step(self: &Rc<Self>, from: usize, on: bool) -> bool {
        let takes = |l: &Line| !matches!(l, Line::Space(_) | Line::Heading { .. });
        let to = {
            let lines = self.lines.borrow();
            if on { (from + 1..lines.len()).find(|i| takes(&lines[*i])) } else { (0..from).rev().find(|i| takes(&lines[*i])) }
        };
        let Some(to) = to else { return false };
        self.view.scroll_to(to as u32, gtk::ListScrollFlags::NONE, None);
        let way = if on { gtk::DirectionType::TabForward } else { gtk::DirectionType::TabBackward };
        let me = self.clone();
        // A line that was out of sight has its place a little later.
        glib::timeout_add_local_once(std::time::Duration::from_millis(40), move || {
            me.within(to, way);
        });
        true
    }

    fn enter(&self) {
        let mut lines: Vec<(u32, gtk::Widget)> = self
            .built
            .borrow()
            .iter()
            .filter(|b| b.line.is_mapped() && !b.pictures.is_empty())
            .filter(|b| b.line.compute_bounds(&self.view).is_some_and(|r| r.y() >= 0.0))
            .map(|b| (b.item.position(), b.line.clone()))
            .collect();
        lines.sort_by_key(|l| l.0);
        if let Some((_, l)) = lines.first() {
            l.child_focus(gtk::DirectionType::TabForward);
        }
    }

    /// The keyboard is at this photo.
    pub fn focus(self: &Rc<Self>, id: i64) -> bool {
        if let Some(b) = self.built.borrow_mut().iter_mut().find(|b| b.tiles.iter().any(|t| t.item.id() == id)) {
            self.fill(b);
        }
        self.shown.borrow().get(&id).is_some_and(|s| s.button.grab_focus())
    }

    pub fn pick(&self, picked: Option<std::collections::BTreeSet<i64>>) {
        self.picked.replace(picked);
        for (id, s) in self.shown.borrow().iter() {
            self.mark(*id, s);
        }
    }

    fn mark(&self, id: i64, s: &Shown) {
        let picked = self.picked.borrow();
        let on = picked.as_ref().is_some_and(|p| p.contains(&id));
        s.check.set_visible(picked.is_some());
        s.check.set_icon_name(on.then_some("yaad-check-symbolic"));
        for (class, set) in [("picked", on), ("picking", picked.is_some())] {
            if set {
                s.button.add_css_class(class);
            } else {
                s.button.remove_css_class(class);
            }
        }
        let state = if on { gtk::AccessibleTristate::True } else { gtk::AccessibleTristate::False };
        if picked.is_some() {
            s.button.update_state(&[gtk::accessible::State::Pressed(state)]);
        } else {
            s.button.reset_state(gtk::AccessibleState::Pressed);
        }
    }

    /// A large card: the memory of today.
    fn hero(self: &Rc<Self>, side: i32, key: &Key, title: &str, sub: &str, id: &str) -> gtk::Widget {
        let narrow = side < 24;
        let inner = self.scroll.width().max(320) - 2 * side;
        let wide = if narrow { inner } else { inner * 52 / 100 };
        let card = gtk::Box::builder()
            .orientation(if narrow { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal })
            .margin_start(side)
            .margin_end(side)
            .margin_bottom(32)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["hero"])
            .build();
        let play = gtk::Button::builder().child(&self.picture(Some(key), wide, (wide * 2 / 3).min(420))).css_classes(["bare"]).build();
        crate::dialogs::named(&play, &format!("Play {title}"));
        card.append(&play);
        let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).css_classes(["words"]).build();
        text.append(&words("New memory", "kind"));
        text.append(&words(title, "big"));
        text.append(&words(sub, "sub"));
        let acts = gtk::Box::builder().spacing(8).margin_top(16).build();
        let content = gtk::Box::builder().spacing(8).build();
        content.append(&gtk::Image::from_icon_name("yaad-play-symbolic"));
        content.append(&gtk::Label::new(Some("Play")));
        let start = gtk::Button::builder().child(&content).css_classes(["suggested-action"]).build();
        let all = gtk::Button::with_label("Show Photos");
        for (b, goal) in [(&play, Goal::Play(id.into())), (&start, Goal::Play(id.into())), (&all, Goal::Memory(id.into()))] {
            let me = self.clone();
            b.connect_clicked(move |_| (me.did)(Did::Cover(goal.clone())));
        }
        acts.append(&start);
        acts.append(&all);
        text.append(&acts);
        card.append(&text);
        card.upcast()
    }

    /// Photos that are nearly the same, or that nobody will miss.
    fn heap(self: &Rc<Self>, side: i32, title: &str, sub: &str, scraps: &[Scrap]) -> gtk::Widget {
        let vertical = gtk::Orientation::Vertical;
        let card = gtk::Box::builder().orientation(vertical).spacing(12).margin_start(side).margin_end(side).margin_bottom(24).css_classes(["hero", "heap"]).build();
        let head = gtk::Box::builder().orientation(vertical).build();
        head.append(&words(title, "section"));
        head.append(&words(sub, "sub"));
        card.append(&head);
        // The bar for moving it sideways needs a place of its own.
        let row = gtk::Box::builder().spacing(12).margin_bottom(14).css_classes(["row"]).build();
        for Scrap { item, note, go } in scraps {
            let b = gtk::Box::builder().orientation(vertical).spacing(6).build();
            let photo = self.picture(Some(&item.key), (148.0 * item.shape.clamp(0.7, 2.4)) as i32, 148);
            let check = gtk::Image::builder().icon_name("yaad-check-symbolic").halign(gtk::Align::Start).valign(gtk::Align::Start).can_target(false).css_classes(["check"]).build();
            photo.add_overlay(&check);
            let button = gtk::ToggleButton::builder().child(&photo).active(*go).css_classes(["scrap"]).build();
            crate::dialogs::named(&button, &format!("Move to Trash: {}", item.says()));
            b.append(&button);
            let l = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(1).css_classes(["note"]).build();
            let note = *note;
            let say = glib::clone!(#[weak] l, move |go: bool| {
                l.set_text(if go || note.starts_with("Best") || note == "Not opened" { note } else { "Keep" });
                if go { l.remove_css_class("keep") } else { l.add_css_class("keep") }
            });
            say(*go);
            b.append(&l);
            let (me, id) = (self.clone(), item.id());
            button.connect_toggled(move |b| {
                say(b.is_active());
                (me.did)(Did::Mark(id, b.is_active()));
            });
            row.append(&b);
        }
        card.append(&gtk::ScrolledWindow::builder().focusable(false).vscrollbar_policy(gtk::PolicyType::Never).child(&row).build());
        card.upcast()
    }

    /// Small cards side by side, that can be moved when they don't fit.
    fn strip(self: &Rc<Self>, side: i32, cards: &[Card]) -> gtk::Widget {
        let row = gtk::Box::builder().spacing(16).homogeneous(true).margin_start(side).margin_end(side).margin_top(6).margin_bottom(18).build();
        for c in cards {
            let b = gtk::Box::builder().spacing(16).build();
            let face = self.picture(Some(&c.key), 60, 60);
            face.add_css_class("face");
            face.set_valign(gtk::Align::Center);
            b.append(&face);
            let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).build();
            for (say, class) in [(&c.kind, "kind"), (&c.title, "name"), (&c.sub, "sub")] {
                let l = gtk::Label::builder().label(say).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes([class]).build();
                text.append(&l);
            }
            b.append(&text);
            let button = gtk::Button::builder().child(&b).width_request(248).hexpand(true).css_classes(["highlight"]).build();
            crate::dialogs::named(&button, &[&*c.kind, &c.title, &c.sub].join(", "));
            let (me, goal) = (self.clone(), c.goal.clone());
            button.connect_clicked(move |_| (me.did)(Did::Cover(goal.clone())));
            row.append(&button);
        }
        gtk::ScrolledWindow::builder()
            .focusable(false)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .child(&row)
            .build()
            .upcast()
    }

    fn build(self: &Rc<Self>, line: &Line) -> gtk::Widget {
        let side = self.side.get();
        let page = |orientation, spacing| {
            gtk::Box::builder().orientation(orientation).spacing(spacing).margin_start(side).margin_end(side).build()
        };
        match line {
            Line::Space(h) => gtk::Box::builder().height_request(*h).build().upcast(),
            Line::Heading { title, sub, .. } => {
                let b = page(gtk::Orientation::Vertical, 0);
                b.set_margin_bottom(12);
                b.append(&words(title, "section"));
                if !sub.is_empty() {
                    b.append(&words(sub, "sub"));
                }
                b.upcast()
            }
            Line::Group { name, sub } => {
                let b = page(gtk::Orientation::Horizontal, 8);
                b.set_margin_bottom(12);
                let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).build();
                t.append(&words(name, "section"));
                if !sub.is_empty() {
                    t.append(&words(sub, "sub"));
                }
                b.append(&t);
                let edit = gtk::Button::builder()
                    .icon_name("yaad-edit-symbolic")
                    .tooltip_text("Edit Group")
                    .valign(gtk::Align::Start)
                    .css_classes(["flat", "image-button", "small"])
                    .build();
                let (me, name) = (self.clone(), name.clone());
                edit.connect_clicked(move |_| (me.did)(Did::EditGroup(name.clone())));
                b.append(&edit);
                b.upcast()
            }
            Line::Photos { tiles, height, gap } => {
                // As wide as it will be; `fill` puts the photos there.
                let wide = tiles.iter().map(|t| t.x + t.width).max().unwrap_or(0);
                gtk::Fixed::builder().margin_start(side).margin_end(side).margin_bottom(*gap).width_request(wide).height_request(*height).build().upcast()
            }
            Line::Covers { covers, width, height } => {
                let b = page(gtk::Orientation::Horizontal, 24);
                b.set_margin_bottom(if covers.iter().any(Cover::round) { 32 } else { 24 });
                for c in covers {
                    b.append(&self.cover(c, *width, *height));
                }
                b.upcast()
            }
            Line::Detail { key, kind, title, sub, edit, more } => {
                let b = page(gtk::Orientation::Horizontal, 32);
                b.set_margin_top(24);
                b.set_margin_bottom(32);
                let narrow = side < 24;
                let face = self.picture(Some(key), if narrow { 96 } else { 176 }, if narrow { 96 } else { 176 });
                face.set_valign(gtk::Align::Center);
                face.add_css_class(if matches!(edit, Some(Goal::Person(_))) { "person" } else { "cover" });
                b.append(&face);
                let text =
                    gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
                text.append(&words(kind, "kind"));
                text.append(&words(title, "big"));
                text.append(&words(sub, "sub"));
                let acts = gtk::Box::builder().spacing(8).margin_top(16).build();
                text.append(&acts);
                if let Some(goal) = edit.clone() {
                    let name = match goal {
                        Goal::Play(_) => "Play",
                        Goal::Person(Who::New(_)) => "Add Name",
                        Goal::Person(_) => "Edit Name",
                        _ => "Edit Album",
                    };
                    let edit = gtk::Button::builder().label(name).build();
                    if matches!(goal, Goal::Play(_)) {
                        edit.add_css_class("suggested-action");
                    }
                    let me = self.clone();
                    edit.connect_clicked(move |_| (me.did)(Did::Edit(goal.clone())));
                    acts.append(&edit);
                }
                if let Some((name, goal)) = more.clone() {
                    let content = gtk::Box::builder().spacing(8).build();
                    content.append(&gtk::Image::from_icon_name("yaad-cake-symbolic"));
                    content.append(&gtk::Label::new(Some(&name)));
                    let b = gtk::Button::builder().child(&content).build();
                    let me = self.clone();
                    b.connect_clicked(move |_| (me.did)(Did::Edit(goal.clone())));
                    acts.append(&b);
                }
                let share = gtk::Button::builder().icon_name("yaad-share-symbolic").tooltip_text("Share…").css_classes(["image-button"]).build();
                let me = self.clone();
                share.connect_clicked(move |_| (me.did)(Did::Share));
                acts.append(&share);
                b.append(&text);
                b.upcast()
            }
            Line::Hero { key, title, sub, id } => self.hero(side, key, title, sub, id),
            Line::Strip { cards } => self.strip(side, cards),
            Line::Heap { title, sub, scraps } => self.heap(side, title, sub, scraps),
            Line::Ask { faces, name, ask } => {
                let b = page(gtk::Orientation::Vertical, 0);
                b.set_margin_bottom(32);
                let faces = [&faces[0], &faces[1]].map(|k| {
                    let face = self.picture(Some(k), 64, 64);
                    face.add_css_class("person");
                    face.set_valign(gtk::Align::Center);
                    face
                });
                let (me, ask) = (self.clone(), *ask);
                b.append(&crate::people::question(faces, name, side < 24, move |said| (me.did)(Did::Answer(ask, said))));
                b.upcast()
            }
        }
    }

    /// A photo at exactly this size, whatever its own is.
    fn picture(&self, key: Option<&Key>, width: i32, height: i32) -> gtk::Overlay {
        let slot = Slot::new(gtk::ContentFit::Cover);
        if let Some(key) = key {
            let scale = crate::look::scale(&self.view);
            let pixels = |points: i32| (f64::from(points) * scale).round().max(1.0) as u32;
            let size = (pixels(width), pixels(height));
            self.fresh.borrow_mut().push(Picture { slot: slot.clone(), key: key.clone(), size });
        }
        let size = gtk::Box::builder().width_request(width).height_request(height).build();
        let o = gtk::Overlay::builder().child(&size).overflow(gtk::Overflow::Hidden).build();
        o.add_overlay(&slot.picture);
        o
    }

    fn tile(self: &Rc<Self>, t: &Tile) -> gtk::Button {
        let o = self.picture(Some(&t.item.key), t.width, t.height);
        let badge = |w: &gtk::Widget, h, v| {
            w.set_halign(h);
            w.set_valign(v);
            w.set_can_target(false);
            o.add_overlay(w);
        };
        if t.stack > 1 {
            let b = gtk::Box::builder().spacing(4).css_classes(["badge"]).build();
            b.append(&gtk::Image::from_icon_name("yaad-stack-symbolic"));
            b.append(&gtk::Label::new(Some(&t.stack.to_string())));
            badge(b.upcast_ref(), gtk::Align::End, gtk::Align::Start);
        } else if let Some(long) = t.item.photo.file.length {
            let b = gtk::Box::builder().spacing(4).css_classes(["badge"]).build();
            b.append(&gtk::Image::from_icon_name("yaad-play-symbolic"));
            b.append(&gtk::Label::new(Some(&crate::player::clock(long))));
            badge(b.upcast_ref(), gtk::Align::End, gtk::Align::Start);
        } else if t.item.live().is_some() {
            let b = gtk::Box::builder().css_classes(["badge"]).build();
            b.append(&gtk::Image::from_icon_name("yaad-live-symbolic"));
            badge(b.upcast_ref(), gtk::Align::End, gtk::Align::Start);
        } else if t.item.has_raw() {
            let l = gtk::Label::builder().label("RAW").css_classes(["badge"]).build();
            badge(l.upcast_ref(), gtk::Align::End, gtk::Align::Start);
        }
        if t.item.photo.favourite {
            let i = gtk::Image::builder().icon_name("yaad-heart-full-symbolic").css_classes(["loved"]).build();
            badge(i.upcast_ref(), gtk::Align::End, gtk::Align::End);
        }
        if !t.why.is_empty() {
            let l = gtk::Label::builder().label(&*t.why).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["badge"]).build();
            badge(l.upcast_ref(), gtk::Align::Start, gtk::Align::End);
        }
        let ring = gtk::Box::builder().css_classes(["ring"]).build();
        badge(ring.upcast_ref(), gtk::Align::Fill, gtk::Align::Fill);
        let check = gtk::Image::builder().css_classes(["tick"]).build();
        badge(check.upcast_ref(), gtk::Align::Start, gtk::Align::Start);

        let button = gtk::Button::builder().child(&o).css_classes(["tile"]).build();
        button.update_property(&[gtk::accessible::Property::Label(&t.item.says())]);
        let (me, id) = (self.clone(), t.item.id());
        button.connect_clicked(move |_| (me.did)(Did::Photo(id)));
        let s = Shown { button: button.clone(), check };
        self.mark(id, &s);
        self.shown.borrow_mut().insert(id, s);
        button
    }

    /// A round face, the name in the middle, and a way to say it.
    fn person(self: &Rc<Self>, c: &Cover, who: Who, width: i32) -> gtk::Widget {
        let side = width.min(208);
        let face = self.picture(c.key.as_ref(), side, side);
        face.add_css_class("person");
        face.set_halign(gtk::Align::Center);
        face.set_margin_bottom(if c.title.is_empty() { 4 } else { 8 });
        let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(width).spacing(2).build();
        b.append(&face);
        let text = |to: &gtk::Box, text: &str, class: &str| {
            let l = words(text, class);
            l.set_xalign(0.5);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            l.set_max_width_chars(1);
            l.set_hexpand(true);
            to.append(&l);
        };
        if !c.title.is_empty() {
            text(&b, &c.title, "name");
            text(&b, &c.sub, "sub");
        }
        let button = gtk::Button::builder().child(&b).hexpand(false).halign(gtk::Align::Start).css_classes(["tile", "album"]).build();
        let me = self.clone();
        button.connect_clicked(move |_| (me.did)(Did::Cover(Goal::Person(who))));
        if !c.title.is_empty() {
            crate::dialogs::named(&button, &format!("{}, {}", c.title, c.sub));
            return button.upcast();
        }
        crate::dialogs::named(&button, &format!("Face with no name, {}", c.sub));
        // The label asks for all the width there is: not wider than the face.
        let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(width).hexpand(false).halign(gtk::Align::Start).build();
        let add = gtk::Button::builder().label("Add Name").halign(gtk::Align::Center).css_classes(["pickone", "outline", "addname"]).build();
        crate::dialogs::named(&add, "Name this person");
        let me = self.clone();
        add.connect_clicked(move |_| (me.did)(Did::Edit(Goal::Person(who))));
        all.append(&button);
        all.append(&add);
        text(&all, &c.sub, "sub");
        all.upcast()
    }

    fn cover(self: &Rc<Self>, c: &Cover, width: i32, height: i32) -> gtk::Widget {
        if let Goal::Person(who) = c.goal {
            return self.person(c, who, width);
        }
        let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(width).build();
        let o = self.picture(c.key.as_ref(), width, height);
        o.add_css_class("cover");
        o.set_margin_bottom(8);
        b.append(&o);
        for (text, class) in [(&c.title, "name"), (&c.sub, "sub")] {
            let l = words(text, class);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
            l.set_max_width_chars(1);
            l.set_hexpand(true);
            b.append(&l);
        }
        // Labels ask for all the width there is: not wider than the cover.
        let button = gtk::Button::builder().child(&b).hexpand(false).halign(gtk::Align::Start).css_classes(["tile", "album"]).build();
        let (me, goal) = (self.clone(), c.goal.clone());
        button.connect_clicked(move |_| (me.did)(Did::Cover(goal.clone())));
        button.upcast()
    }
}

fn buttons(w: &gtk::Widget) -> Vec<gtk::Widget> {
    if w.is::<gtk::Button>() {
        return vec![w.clone()];
    }
    kids(w).flat_map(|k| buttons(&k)).collect()
}

fn kids(w: &gtk::Widget) -> impl Iterator<Item = gtk::Widget> + use<> {
    std::iter::successors(w.first_child(), gtk::prelude::WidgetExt::next_sibling)
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Left,
    Right,
    Up,
    Down,
}

/// The photo or cover next to this one: (line, number in the line).
fn beside(lines: &[Line], (line, n): (usize, usize), way: Way) -> Option<(usize, usize)> {
    // Left, top, right and bottom of all in a line.
    let places = |l: &Line| -> Vec<[i32; 4]> {
        match l {
            Line::Photos { tiles, .. } => tiles.iter().map(|t| [t.x, t.y, t.x + t.width, t.y + t.height]).collect(),
            Line::Covers { covers, width, height } => {
                (0..covers.len() as i32).map(|i| [i * (width + 24), 0, i * (width + 24) + width, *height]).collect()
            }
            _ => Vec::new(),
        }
    };
    let mine = places(lines.get(line)?);
    let at = *mine.get(n)?;
    let middle = |p: &[i32; 4]| (p[0] + p[2]) / 2;
    let near = mine
        .iter()
        .enumerate()
        .filter(|(_, p)| match way {
            Way::Left => p[2] <= at[0] && p[1] < at[3] && at[1] < p[3],
            Way::Right => p[0] >= at[2] && p[1] < at[3] && at[1] < p[3],
            Way::Up => p[3] <= at[1] && p[0] < at[2] && at[0] < p[2],
            Way::Down => p[1] >= at[3] && p[0] < at[2] && at[0] < p[2],
        })
        .min_by_key(|(_, p)| match way {
            Way::Left => (at[0] - p[2], (p[1] - at[1]).abs()),
            Way::Right => (p[0] - at[2], (p[1] - at[1]).abs()),
            Way::Up => (at[1] - p[3], (middle(p) - middle(&at)).abs()),
            Way::Down => (p[1] - at[3], (middle(p) - middle(&at)).abs()),
        });
    if let Some((n, _)) = near {
        return Some((line, n));
    }
    let forward = matches!(way, Way::Right | Way::Down);
    let mut others: Box<dyn Iterator<Item = usize>> =
        if forward { Box::new(line + 1..lines.len()) } else { Box::new((0..line).rev()) };
    let (to, there) = others.find_map(|i| Some((i, places(&lines[i]))).filter(|p| !p.1.is_empty()))?;
    let n = match way {
        Way::Right => 0,
        Way::Left => there.len() - 1,
        // The nearest edge first, then the one above or below.
        _ => {
            let edge = |p: &[i32; 4]| if forward { p[1] } else { -p[3] };
            let first = there.iter().map(edge).min()?;
            let row = there.iter().enumerate().filter(|(_, p)| edge(p) == first);
            row.min_by_key(|(_, p)| (middle(p) - middle(&at)).abs())?.0
        }
    };
    Some((to, n))
}

/// A line of text on the left, in one of the styles of style.css.
pub fn words(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes([class])
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_to_the_photo_beside() {
        let covers = |n: usize| Line::Covers {
            covers: vec![Cover { key: None, title: String::new(), sub: String::new(), goal: Goal::Year(1) }; n],
            width: 100,
            height: 80,
        };
        let lines = [Line::Space(1), covers(3), Line::Space(1), covers(2)];
        assert_eq!(beside(&lines, (1, 0), Way::Right), Some((1, 1)));
        assert_eq!(beside(&lines, (1, 2), Way::Right), Some((3, 0)));
        assert_eq!(beside(&lines, (3, 0), Way::Left), Some((1, 2)));
        assert_eq!(beside(&lines, (1, 2), Way::Down), Some((3, 1)));
        assert_eq!(beside(&lines, (3, 1), Way::Up), Some((1, 1)));
        assert_eq!(beside(&lines, (1, 0), Way::Up), None);
        assert_eq!(beside(&lines, (3, 1), Way::Down), None);
    }
}
