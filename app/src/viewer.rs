//! One photo, as large as the window, with what is known about it.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;

use crate::grid::words;
use crate::state::{Item, Page};
use crate::thumbs::{Slot, Thumbs, large};
use crate::ui::{Space, Ui, clear};
use crate::wrap::Wrap;

/// Enough for a photo as large as the window.
const SCREEN: u32 = 2560;
/// Enough to read small print, and not more than graphics cards can take.
const FINEST: u32 = 8192;

pub struct Viewer {
    pub root: gtk::Box,
    side: gtk::Box,
    title: gtk::Label,
    sub: gtk::Label,
    slot: Slot,
    sight: gtk::ScrolledWindow,
    percent: gtk::Label,
    zoom: Cell<f64>,
    /// A button for each file of the shot, and which of them is shown.
    kinds: gtk::Box,
    kind: Cell<usize>,
    /// It turns while a RAW is developed.
    busy: gtk::Spinner,
    film: gtk::Box,
    film_scroll: gtk::ScrolledWindow,
    panel: gtk::Box,
    panel_scroll: gtk::ScrolledWindow,
    heart: gtk::Button,
    info: gtk::Button,
    delete: gtk::Button,
    restore: gtk::Button,
    /// It shows photos that are in Trash.
    bin: Cell<bool>,
    /// The long side of what is shown, in pixels.
    fine: Cell<u32>,
    ui: RefCell<Weak<Ui>>,
    thumbs: Rc<Thumbs>,
    list: RefCell<Vec<i64>>,
    now: Cell<Option<i64>>,
    phone: Cell<bool>,
}

impl Viewer {
    pub fn new(thumbs: Rc<Thumbs>) -> Rc<Viewer> {
        let vertical = gtk::Orientation::Vertical;
        let icon = |name: &str, tip: &str| {
            gtk::Button::builder().icon_name(name).tooltip_text(tip).css_classes(["flat", "image-button"]).valign(gtk::Align::Center).build()
        };
        let line = |class: &str| {
            gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes([class]).build()
        };
        let close = icon("yaad-close-symbolic", "Close (Esc)");
        close.add_css_class("over");
        let (title, sub) = (line("name"), line("sub"));
        let names = gtk::Box::builder().orientation(vertical).hexpand(true).valign(gtk::Align::Center).margin_start(8).build();
        names.append(&title);
        names.append(&sub);
        let heart = icon("yaad-heart-symbolic", "Favourite (F)");
        let delete = icon("yaad-trash-symbolic", "Delete");
        let info = icon("yaad-info-symbolic", "Details (I)");
        info.add_css_class("on");
        let bar = gtk::Box::builder().spacing(4).margin_top(8).margin_bottom(8).margin_start(8).margin_end(8).build();
        bar.append(&close);
        bar.append(&names);
        let restore = gtk::Button::builder().label("Restore").valign(gtk::Align::Center).css_classes(["flat", "restore"]).build();
        for b in [&restore, &heart, &delete, &info] {
            bar.append(b);
        }

        let slot = Slot::new(gtk::ContentFit::Contain);
        slot.picture.set_vexpand(true);
        slot.picture.set_hexpand(true);
        // As large as its window, or larger when zoomed in.
        let sight = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::External)
            .child(&slot.picture)
            .build();
        let photo = gtk::Overlay::builder().child(&sight).margin_start(8).margin_end(8).build();
        let (back, next) = (icon("yaad-back-symbolic", "Previous"), icon("yaad-next-symbolic", "Next"));
        for (b, at) in [(&back, gtk::Align::Start), (&next, gtk::Align::End)] {
            b.add_css_class("over");
            b.set_halign(at);
            b.set_margin_start(8);
            b.set_margin_end(8);
            photo.add_overlay(b);
        }
        let (out, closer) = (icon("yaad-minus-symbolic", "Zoom Out (Ctrl+−)"), icon("yaad-add-symbolic", "Zoom In (Ctrl++)"));
        let percent = gtk::Label::new(Some("Fit"));
        let zooms = gtk::Box::builder()
            .css_classes(["zoom"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .margin_end(16)
            .margin_bottom(12)
            .build();
        zooms.append(&out);
        zooms.append(&percent);
        zooms.append(&closer);
        photo.add_overlay(&zooms);
        let kinds = gtk::Box::builder()
            .css_classes(["zoom", "kinds"])
            .spacing(2)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::End)
            .margin_start(16)
            .margin_bottom(12)
            .accessible_role(gtk::AccessibleRole::Group)
            .visible(false)
            .build();
        crate::dialogs::named(&kinds, "Photo version");
        photo.add_overlay(&kinds);
        let busy = gtk::Spinner::builder().halign(gtk::Align::Center).valign(gtk::Align::Center).css_classes(["busy"]).can_target(false).visible(false).build();
        photo.add_overlay(&busy);
        let film = gtk::Box::builder().spacing(4).halign(gtk::Align::Center).css_classes(["film"]).build();
        let film_scroll = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .height_request(68)
            .child(&film)
            .build();
        let main = gtk::Box::builder().orientation(vertical).hexpand(true).build();
        main.append(&gtk::WindowHandle::builder().child(&bar).build());
        main.append(&photo);
        main.append(&film_scroll);

        let panel = gtk::Box::builder().orientation(vertical).spacing(20).build();
        let panel_scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .width_request(320)
            .css_classes(["panel"])
            .child(&panel)
            .build();
        let side = gtk::Box::builder().vexpand(true).build();
        side.append(&main);
        side.append(&panel_scroll);
        let root = gtk::Box::builder().visible(false).focusable(true).css_classes(["viewer"]).build();
        crate::dialogs::named(&root, "Photo");
        root.append(&side);

        let me = Rc::new(Viewer {
            root, side, title, sub, slot, sight, percent,
            zoom: Cell::new(1.0), kinds, kind: Cell::default(), busy, film, film_scroll, panel, panel_scroll, heart, info, delete, restore,
            bin: Cell::default(),
            fine: Cell::default(),
            ui: RefCell::default(),
            thumbs,
            list: RefCell::default(),
            now: Cell::default(),
            phone: Cell::default(),
        });
        let on = |b: &gtk::Button, f: fn(&Rc<Viewer>)| {
            let me = Rc::downgrade(&me);
            b.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    f(&me);
                }
            });
        };
        on(&close, |v| v.leave());
        on(&out, |v| v.zoom_by(-0.5));
        on(&closer, |v| v.zoom_by(0.5));
        on(&back, |v| v.step(-1));
        on(&next, |v| v.step(1));
        on(&me.heart, |v| v.favourite());
        on(&me.delete, |v| v.delete());
        on(&me.restore, |v| v.restore());
        on(&me.info, |v| v.details());
        let twice = gtk::GestureClick::new();
        let weak = Rc::downgrade(&me);
        twice.connect_pressed(move |_, n, _, _| {
            if let Some(v) = weak.upgrade().filter(|_| n == 2) {
                v.zoom_to(if v.zoom.get() > 1.0 { 1.0 } else { 2.5 });
            }
        });
        me.sight.add_controller(twice);
        // Drag a photo that is larger than the window.
        let drag = gtk::GestureDrag::new();
        let from = Rc::new(Cell::new((0.0, 0.0)));
        let (weak, start) = (Rc::downgrade(&me), from.clone());
        drag.connect_drag_begin(move |_, _, _| {
            if let Some(v) = weak.upgrade() {
                start.set((v.sight.hadjustment().value(), v.sight.vadjustment().value()));
            }
        });
        let weak = Rc::downgrade(&me);
        drag.connect_drag_update(move |_, x, y| {
            if let Some(v) = weak.upgrade() {
                v.sight.hadjustment().set_value(from.get().0 - x);
                v.sight.vadjustment().set_value(from.get().1 - y);
            }
        });
        me.sight.add_controller(drag);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, state| {
            use gtk::gdk::{Key, ModifierType};
            let Some(v) = weak.upgrade() else { return glib::Propagation::Proceed };
            if state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            match key {
                Key::Escape => v.leave(),
                Key::Left => v.step(-1),
                Key::Right => v.step(1),
                Key::f | Key::F => v.favourite(),
                Key::i | Key::I => v.details(),
                Key::Delete => v.delete(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        me.root.add_controller(keys);
        me
    }

    pub fn attach(&self, ui: &Rc<Ui>) {
        self.ui.replace(Rc::downgrade(ui));
    }

    fn ui(&self) -> Option<Rc<Ui>> {
        self.ui.borrow().upgrade()
    }

    pub fn set_phone(&self, phone: bool) {
        self.phone.set(phone);
        // On a phone the details lie under the photo.
        self.side.set_orientation(if phone { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal });
        self.panel_scroll.set_width_request(if phone { -1 } else { 320 });
        self.panel_scroll.set_height_request(if phone { 300 } else { -1 });
    }

    pub fn set_space(&self, space: Space) {
        self.film_scroll.set_visible(space != Space::Low);
        if !self.phone.get() {
            self.panel_scroll.set_width_request(if space == Space::Large { 380 } else { 320 });
        }
    }

    pub fn zoom_by(&self, by: f64) {
        if self.root.is_visible() {
            self.zoom_to(self.zoom.get() + by);
        }
    }

    /// 1 is the whole photo. The middle stays in the middle.
    fn zoom_to(&self, to: f64) {
        let (w, h) = (f64::from(self.sight.width()), f64::from(self.sight.height()));
        // 100% is one pixel of the photo on one pixel of the screen.
        let (wide, tall) = self.now.get().and_then(|id| {
            let ui = self.ui()?;
            let item = self.version(ui.state.borrow().get(id)?);
            let f = &item.photo.file;
            Some((f64::from(f.width.max(1)), f64::from(f.height.max(1))))
        }).unwrap_or((1.0, 1.0));
        let whole = (w / wide).min(h / tall).max(0.0001) * f64::from(self.sight.scale_factor());
        let to = to.clamp(1.0, (1.0 / whole).max(5.0));
        let by = to / self.zoom.replace(to);
        self.percent.set_text(&if to > 1.0 { format!("{}%", (to * whole * 100.0).round()) } else { "Fit".into() });
        if to > 1.0 {
            self.load(FINEST);
        }
        if to > 1.0 {
            self.slot.picture.set_size_request((w * to) as i32, (h * to) as i32);
        } else {
            self.slot.picture.set_size_request(-1, -1);
        }
        for (a, page) in [(self.sight.hadjustment(), w), (self.sight.vadjustment(), h)] {
            let middle = (a.value() + page / 2.0) * by;
            a.set_upper((page * to).max(page));
            a.set_value(middle - page / 2.0);
        }
    }

    pub fn open(self: &Rc<Self>, id: i64, list: Vec<i64>) {
        self.list.replace(list);
        let bin = self.ui().is_some_and(|ui| ui.state.borrow().get(id).is_some_and(|i| i.photo.trashed.is_some()));
        self.bin.set(bin);
        self.restore.set_visible(bin);
        self.heart.set_visible(!bin);
        self.delete.set_visible(!bin);
        self.root.set_visible(true);
        self.show(id);
        self.root.grab_focus();
    }

    /// Close, and go on in the grid where the photo is.
    fn leave(&self) {
        let last = self.now.get();
        self.close();
        if let (Some(ui), Some(id)) = (self.ui(), last) {
            ui.grid.focus(id);
        }
    }

    /// After a dialog. False when there is nothing to have keys for.
    pub fn take_keys(&self) -> bool {
        self.root.is_visible() && self.root.grab_focus()
    }

    pub fn close(&self) {
        self.now.set(None);
        self.wait(false);
        self.root.set_visible(false);
        self.slot.picture.set_paintable(gtk::gdk::Paintable::NONE);
    }

    fn step(self: &Rc<Self>, by: isize) {
        let list = self.list.borrow().clone();
        let Some(at) = list.iter().position(|i| Some(*i) == self.now.get()) else { return };
        let to = (at as isize + by).rem_euclid(list.len() as isize);
        self.show(list[to as usize]);
    }

    fn favourite(self: &Rc<Self>) {
        if let (Some(ui), Some(id), false) = (self.ui(), self.now.get(), self.bin.get()) {
            ui.favourite(id);
        }
    }

    fn delete(self: &Rc<Self>) {
        if let (Some(ui), Some(id), false) = (self.ui(), self.now.get(), self.bin.get()) {
            // `refresh` moves on to the next photo.
            ui.trash(vec![id]);
        }
    }

    fn restore(self: &Rc<Self>) {
        if let (Some(ui), Some(id)) = (self.ui(), self.now.get()) {
            ui.restore(vec![id]);
        }
    }

    fn details(self: &Rc<Self>) {
        let on = !self.panel_scroll.is_visible();
        self.panel_scroll.set_visible(on);
        if on {
            self.info.add_css_class("on");
        } else {
            self.info.remove_css_class("on");
        }
    }

    /// The library changed: the photo may have, too, or be gone.
    pub fn refresh(self: &Rc<Self>) {
        let (Some(ui), Some(id)) = (self.ui(), self.now.get()) else { return };
        let here = |id: i64| ui.state.borrow().get(id).is_some_and(|i| i.photo.trashed.is_some() == self.bin.get());
        let old = self.list.borrow().clone();
        let at = old.iter().position(|i| *i == id).unwrap_or(0);
        let next = old[at..].iter().chain(old[..at].iter().rev()).copied().find(|i| here(*i));
        self.list.replace(old.into_iter().filter(|i| here(*i)).collect());
        match next {
            Some(n) if n == id => {
                let item = ui.state.borrow().get(id).cloned();
                if let Some(i) = item {
                    self.tell(&ui, &i);
                }
            }
            Some(n) => self.show(n),
            None => self.close(),
        }
    }

    fn show(self: &Rc<Self>, id: i64) {
        let Some(ui) = self.ui() else { return };
        let Some(item) = ui.state.borrow().get(id).cloned() else { return };
        self.now.set(Some(id));
        self.kind.set(0);
        self.fine.set(0);
        self.zoom_to(1.0);
        // The small copy is there at once; the large one takes a moment.
        self.thumbs.show(&self.slot, &item.key, (0, 0));
        self.slot.picture.set_alternative_text(Some(&item.says()));
        self.load(SCREEN);
        self.tell(&ui, &item);
        self.tabs(&item);
        self.strip(&ui, id);
    }

    /// The file of this shot that is shown.
    fn version(&self, item: &Rc<Item>) -> Rc<Item> {
        self.kind.get().checked_sub(1).and_then(|i| item.others.get(i)).unwrap_or(item).clone()
    }

    /// JPEG or RAW: a button for each file.
    fn tabs(self: &Rc<Self>, item: &Rc<Item>) {
        clear(&self.kinds);
        self.kinds.set_visible(!item.others.is_empty());
        if item.others.is_empty() {
            return;
        }
        let all: Vec<_> = std::iter::once(item).chain(&item.others).collect();
        let mut first: Option<gtk::ToggleButton> = None;
        for (i, file) in all.iter().enumerate() {
            let mut name = file.kind();
            // Two RAW files, from the camera and from a converter.
            if all.iter().filter(|f| f.kind() == name).count() > 1 {
                name = std::path::Path::new(&file.key.0).extension().unwrap_or_default().to_string_lossy().to_uppercase();
            }
            let b = gtk::ToggleButton::builder().label(&name).tooltip_text(format!("Show the {name}")).focus_on_click(false).css_classes(["flat"]).build();
            b.set_group(first.as_ref());
            b.set_active(i == self.kind.get());
            let me = Rc::downgrade(self);
            b.connect_toggled(move |b| {
                if let Some(me) = me.upgrade().filter(|_| b.is_active()) {
                    me.turn_to(i);
                }
            });
            self.kinds.append(&b);
            first.get_or_insert(b);
        }
    }

    /// Show another file of the same shot, in the same place.
    fn turn_to(&self, kind: usize) {
        if self.kind.replace(kind) != kind {
            self.fine.set(0);
            self.load(if self.zoom.get() > 1.0 { FINEST } else { SCREEN });
        }
    }

    /// The photo itself, with this many pixels on its long side.
    fn load(&self, side: u32) {
        let (Some(ui), Some(id)) = (self.ui(), self.now.get()) else { return };
        let Some(item) = ui.state.borrow().get(id).map(|i| self.version(i)) else { return };
        let (key, long, kind) = (item.key.clone(), item.photo.file.width.max(item.photo.file.height), self.kind.get());
        // Next to a JPEG, the RAW is what the sensor saw.
        let develop = kind > 0 && item.is_raw();
        // All of it is there already, or on its way.
        if self.fine.get() >= side.min(long) && self.fine.get() > 0 {
            return;
        }
        self.fine.set(side.min(long));
        self.wait(develop);
        let start = std::time::Instant::now();
        glib::spawn_future_local(async move {
            let texture = large(key.0, side, develop).await;
            let v = &ui.viewer;
            let same = v.now.get() == Some(id) && v.kind.get() == kind;
            if same && v.fine.get() == side.min(long) {
                v.wait(false);
                if texture.is_none() && develop {
                    ui.say("This RAW file can’t be developed", None::<fn(&Rc<Ui>)>);
                    if let Some(b) = v.kinds.first_child().and_downcast::<gtk::ToggleButton>() {
                        b.set_active(true);
                    }
                }
            }
            // A finer one may have been asked for since.
            if let Some(t) = texture.filter(|_| same && v.fine.get() == side.min(long)) {
                v.thumbs.done(&v.slot);
                v.slot.picture.set_paintable(Some(&t));
                if side == SCREEN {
                    crate::times::say("open", start);
                }
            }
        });
    }

    fn wait(&self, on: bool) {
        self.busy.set_visible(on);
        self.busy.set_spinning(on);
    }

    fn strip(self: &Rc<Self>, ui: &Rc<Ui>, id: i64) {
        clear(&self.film);
        let list = self.list.borrow();
        let at = list.iter().position(|i| *i == id).unwrap_or(0);
        let across = if self.phone.get() { 7 } else { 15 };
        let start = at.saturating_sub(across / 2).min(list.len().saturating_sub(across));
        for &i in list[start..].iter().take(across) {
            let Some(item) = ui.state.borrow().get(i).cloned() else { continue };
            let slot = Slot::new(gtk::ContentFit::Cover);
            self.thumbs.show(&slot, &item.key, (0, 0));
            let size = gtk::Box::builder().width_request(if i == id { 64 } else { 40 }).height_request(48).build();
            let o = gtk::Overlay::builder().child(&size).overflow(gtk::Overflow::Hidden).build();
            o.add_overlay(&slot.picture);
            let b = gtk::Button::builder().child(&o).valign(gtk::Align::Center).build();
            b.update_property(&[gtk::accessible::Property::Label(&item.says())]);
            if i == id {
                b.add_css_class("now");
            }
            let me = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.show(i);
                    me.root.grab_focus();
                }
            });
            self.film.append(&b);
        }
    }

    /// The words around the photo.
    fn tell(self: &Rc<Self>, ui: &Rc<Ui>, item: &Rc<Item>) {
        let name = std::path::Path::new(&item.key.0).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let place = item.places.first().cloned();
        self.title.set_text(place.as_deref().unwrap_or(&name));
        self.sub.set_text(&format!("{}, {}", item.date(), item.time()));
        let loved = item.photo.favourite;
        self.heart.set_icon_name(if loved { "yaad-heart-full-symbolic" } else { "yaad-heart-symbolic" });
        self.heart.set_tooltip_text(Some(if loved { "Remove From Favourites (F)" } else { "Favourite (F)" }));

        clear(&self.panel);
        let section = |title: &str| {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
            if !title.is_empty() {
                b.append(&words(title, "name"));
            }
            self.panel.append(&b);
            b
        };
        if !item.caption.is_empty() {
            let b = section("");
            b.set_spacing(4);
            b.append(&words(&item.caption, "heading"));
            let source = ui.settings.borrow().jobs.get("captions").cloned().unwrap_or_default();
            let source = crate::dialogs::models(&ui.settings.borrow()).into_iter().find(|m| m.id == source).map(|m| m.name);
            b.append(&words(&format!("Caption written by {} on this computer", source.unwrap_or_default()), "sub"));
        }
        if !item.text.is_empty() {
            let b = section("Text in This Photo");
            b.add_css_class("read");
            let text = words(&item.text, "body");
            text.set_selectable(true);
            text.set_focusable(false);
            b.append(&text);
            let copy = gtk::Button::builder().label("Copy Text").halign(gtk::Align::Start).css_classes(["flat"]).build();
            let (ui, t) = (ui.clone(), item.text.clone());
            copy.connect_clicked(move |_| ui.copy(&t));
            b.append(&copy);
        }
        if !item.things.is_empty() {
            let b = section("In This Photo");
            let flow = Wrap::new(0);
            for t in &item.things {
                let tag = gtk::Button::builder().label(t).css_classes(["tag", "flat"]).build();
                let (ui, t) = (ui.clone(), t.clone());
                tag.connect_clicked(move |_| ui.go(Page::Thing(t.clone())));
                flow.add(&tag);
            }
            b.append(&flow);
        }
        // Albums it is in, and a way into more.
        let b = section(if self.bin.get() { "" } else { "Albums" });
        b.set_visible(!self.bin.get());
        let flow = Wrap::new(0);
        {
            let state = ui.state.borrow();
            for a in state.albums.iter().filter(|a| state.in_album(a).iter().any(|i| i.id() == item.id())) {
                let tag = gtk::Button::builder().label(&a.name).css_classes(["tag", "flat"]).build();
                let (ui, id) = (ui.clone(), a.id);
                tag.connect_clicked(move |_| ui.go(Page::Album(id)));
                flow.add(&tag);
            }
        }
        let add = gtk::Button::builder().label("Add to Album").css_classes(["tag", "flat", "outline"]).build();
        let (to, id) = (ui.clone(), item.id());
        add.connect_clicked(move |_| crate::dialogs::add_to_album(&to, vec![id]));
        flow.add(&add);
        b.append(&flow);

        let fact = |to: &gtk::Box, icon: &str, main: &str, sub: &str| {
            let b = gtk::Box::builder().spacing(12).margin_bottom(4).build();
            b.append(&gtk::Image::builder().icon_name(icon).valign(gtk::Align::Start).margin_top(2).build());
            let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
            t.append(&words(main, "body"));
            if !sub.is_empty() {
                t.append(&words(sub, "sub"));
            }
            b.append(&t);
            to.append(&b);
        };
        let when = section("Date and Place");
        fact(&when, "yaad-time-symbolic", &format!("{} at {}", item.date(), item.time()), "");
        if let Some((lat, lon)) = item.photo.file.place {
            let spot = format!(
                "{:.4}° {}, {:.4}° {}",
                lat.abs(), if lat < 0.0 { "S" } else { "N" }, lon.abs(), if lon < 0.0 { "W" } else { "E" }
            );
            match &place {
                Some(p) => fact(&when, "yaad-place-symbolic", p, &spot),
                None => fact(&when, "yaad-place-symbolic", &spot, ""),
            }
        }
        let f = &item.photo.file;
        let file = section("File");
        if !f.camera.is_empty() || !f.exposure.is_empty() {
            fact(&file, "yaad-camera-symbolic", if f.camera.is_empty() { "Camera" } else { &f.camera }, &f.exposure);
        }
        let mut about = format!("{} × {}, {}", f.width, f.height, glib::format_size(f.size));
        for o in &item.others {
            let name = std::path::Path::new(&o.key.0).file_name().unwrap_or_default().to_string_lossy();
            about += &format!(", with {name}, {}", glib::format_size(o.photo.file.size));
        }
        fact(&file, "yaad-photos-symbolic", &name, &about);
        let dir = std::path::Path::new(&item.key.0).parent().unwrap_or(std::path::Path::new("/"));
        fact(&file, "yaad-album-symbolic", &crate::dialogs::short(dir), "");
    }
}
