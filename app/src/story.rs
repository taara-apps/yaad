//! Plays a memory: one photo after the other, as large as the window.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;

use crate::dialogs::named;
use crate::grid::words;
use crate::state::Item;
use crate::thumbs::{Fine, Slot, Thumbs, large};
use crate::ui::{Ui, clear};

/// How long each photo stays.
const EACH: Duration = Duration::from_millis(2800);

pub struct Story {
    pub root: gtk::Overlay,
    pages: gtk::Stack,
    bars: gtk::Box,
    pause: gtk::Button,
    title: gtk::Label,
    sub: gtk::Label,
    photos: RefCell<Vec<Rc<Item>>>,
    at: Cell<usize>,
    clock: RefCell<Option<glib::SourceId>>,
    thumbs: Rc<Thumbs>,
    ui: RefCell<Weak<Ui>>,
}

impl Story {
    pub fn new(thumbs: Rc<Thumbs>) -> Rc<Story> {
        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(450).hexpand(true).vexpand(true).build();
        let root = gtk::Overlay::builder().child(&pages).visible(false).focusable(true).css_classes(["story"]).build();
        let vertical = gtk::Orientation::Vertical;
        let bars = gtk::Box::builder().homogeneous(true).spacing(4).build();
        let button = |icon: &str, tip: &str| {
            let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).css_classes(["over", "image-button", "circular"]).build();
            named(&b, tip);
            b
        };
        let close = button("yaad-close-symbolic", "Close Memory (Esc)");
        let pause = button("yaad-pause-symbolic", "Pause (Space)");
        pause.set_hexpand(true);
        pause.set_halign(gtk::Align::End);
        let line = gtk::Box::builder().build();
        line.append(&close);
        line.append(&pause);
        let top = gtk::Box::builder().orientation(vertical).spacing(12).valign(gtk::Align::Start).css_classes(["above"]).build();
        top.append(&bars);
        top.append(&line);
        let (title, sub) = (words("", "big"), words("", "body"));
        let below = gtk::Box::builder().orientation(vertical).valign(gtk::Align::End).can_target(false).css_classes(["below"]).build();
        below.append(&title);
        below.append(&sub);
        root.add_overlay(&below);
        root.add_overlay(&top);

        let me = Rc::new(Story {
            root, pages, bars, pause, title, sub, thumbs,
            photos: RefCell::default(), at: Cell::default(), clock: RefCell::default(), ui: RefCell::default(),
        });
        let on = |b: &gtk::Button, f: fn(&Rc<Story>)| {
            let weak = Rc::downgrade(&me);
            b.connect_clicked(move |_| {
                if let Some(s) = weak.upgrade() {
                    f(&s);
                }
            });
        };
        on(&close, |s| s.close());
        on(&me.pause, Story::flip);
        // The left third goes back, the rest goes on.
        let tap = gtk::GestureClick::new();
        let weak = Rc::downgrade(&me);
        tap.connect_released(move |_, _, x, _| {
            if let Some(s) = weak.upgrade() {
                let back = x < f64::from(s.pages.width()) / 3.0;
                s.step(if back { -1 } else { 1 });
            }
        });
        me.pages.add_controller(tap);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, held| {
            use gtk::gdk::{Key, ModifierType};
            let Some(s) = weak.upgrade().filter(|_| !held.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK)) else {
                return glib::Propagation::Proceed;
            };
            match key {
                Key::Escape => s.close(),
                Key::space => s.flip(),
                Key::Left => s.step(-1),
                Key::Right => s.step(1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        me.root.add_controller(keys);
        me
    }

    pub fn play(self: &Rc<Self>, ui: &Rc<Ui>, title: &str, sub: &str, photos: Vec<Rc<Item>>) {
        if photos.is_empty() {
            return;
        }
        self.ui.replace(Rc::downgrade(ui));
        self.title.set_text(title);
        self.sub.set_text(sub);
        clear(&self.bars);
        for _ in &photos {
            self.bars.append(&gtk::Box::builder().css_classes(["bar"]).build());
        }
        self.photos.replace(photos);
        self.root.set_visible(true);
        self.root.grab_focus();
        self.run();
        self.show(0);
    }

    pub fn close(&self) {
        self.halt();
        self.root.set_visible(false);
        self.photos.borrow_mut().clear();
        while let Some(c) = self.pages.first_child() {
            self.pages.remove(&c);
        }
    }

    fn running(&self) -> bool {
        self.clock.borrow().is_some()
    }

    fn halt(&self) {
        if let Some(c) = self.clock.take() {
            c.remove();
        }
        self.face();
    }

    fn face(&self) {
        let (icon, tip) = if self.running() { ("yaad-pause-symbolic", "Pause (Space)") } else { ("yaad-play-symbolic", "Play (Space)") };
        self.pause.set_icon_name(icon);
        self.pause.set_tooltip_text(Some(tip));
        named(&self.pause, tip);
    }

    /// Count from now on for the photo that is shown.
    fn run(self: &Rc<Self>) {
        self.halt();
        let weak = Rc::downgrade(self);
        self.clock.replace(Some(glib::timeout_add_local(EACH, move || {
            let Some(s) = weak.upgrade() else { return glib::ControlFlow::Break };
            let next = s.at.get() + 1;
            if next < s.photos.borrow().len() {
                s.show(next);
                return glib::ControlFlow::Continue;
            }
            s.clock.take();
            s.face();
            glib::ControlFlow::Break
        })));
        self.face();
    }

    fn flip(self: &Rc<Self>) {
        if self.running() {
            return self.halt();
        }
        if self.at.get() + 1 == self.photos.borrow().len() {
            self.show(0);
        }
        self.run();
    }

    fn step(self: &Rc<Self>, by: isize) {
        let to = (self.at.get() as isize + by).clamp(0, self.photos.borrow().len() as isize - 1);
        if self.running() {
            self.run();
        }
        self.show(to as usize);
    }

    fn show(self: &Rc<Self>, n: usize) {
        self.at.set(n);
        let mut bar = self.bars.first_child();
        for i in 0.. {
            let Some(b) = bar else { break };
            if i <= n { b.add_css_class("on") } else { b.remove_css_class("on") }
            bar = b.next_sibling();
        }
        let page = self.page(n, true);
        self.pages.set_visible_child(&page);
        // The next one gets ready, and those that were seen go.
        if n + 1 < self.photos.borrow().len() {
            self.page(n + 1, false);
        }
        let mut child = self.pages.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            let i: usize = self.pages.page(&c).name().and_then(|n| n.parse().ok()).unwrap_or(0);
            if i + 1 < n || i > n + 1 {
                self.pages.remove(&c);
            }
        }
    }

    /// The picture of one photo: the small copy first, then a large one.
    fn page(&self, n: usize, now: bool) -> gtk::Widget {
        let name = n.to_string();
        if let Some(w) = self.pages.child_by_name(&name) {
            return w;
        }
        let item = self.photos.borrow()[n].clone();
        // A photo of another shape than the window is shown whole.
        let window = f64::from(self.root.width().max(1)) / f64::from(self.root.height().max(1));
        let left = (item.shape / window).min(window / item.shape);
        let whole = self.root.width() > 0 && left < 0.7;
        let slot = Slot::new(if whole { gtk::ContentFit::Contain } else { gtk::ContentFit::Cover });
        slot.picture.set_alternative_text(Some(&item.says()));
        self.thumbs.show(&slot, &item.key, (0, 0));
        self.pages.add_named(&slot.picture, Some(&name));
        let shown = self.ui.borrow().upgrade().map_or((1280, 860), |ui| (ui.window.width(), ui.window.height()));
        let side = f64::from(shown.0.max(shown.1)) * crate::look::scale(&self.root);
        // Filling the window may need more than its longest side.
        let side = if whole { side } else { side / left };
        let file = &item.photo.file;
        let side = (side as u32).min(file.width.max(file.height)).clamp(1, 4096);
        let want = Fine { key: item.key.clone(), side, develop: false };
        let (picture, thumbs) = (slot.picture.downgrade(), self.thumbs.clone());
        glib::spawn_future_local(async move {
            let mut made = large(want.clone(), !now).await;
            if made.is_none() {
                made = large(want, true).await;
            }
            if let (Some(Some(t)), Some(p)) = (made, picture.upgrade()) {
                // Or the small copy could come after it.
                thumbs.done(&slot);
                p.set_paintable(Some(&t));
            }
        });
        self.pages.child_by_name(&name).expect("it was just added")
    }
}
