//! One photo, as large as the window, with what is known about it.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;

use crate::editor::Editor;
use crate::grid::words;
use crate::player::Player;
use crate::state::{Item, Page};
use crate::thumbs::{Fine, Slot, Thumbs, large};
use crate::ui::{Space, Ui, clear};
use crate::wrap::Wrap;

/// Enough to read small print, and not more than graphics cards can take.
const FINEST: u32 = 8192;

/// "27.1751° N, 78.0421° E"
pub fn degrees((lat, lon): (f64, f64)) -> String {
    let (ns, ew) = (if lat < 0.0 { "S" } else { "N" }, if lon < 0.0 { "W" } else { "E" });
    format!("{:.4}° {ns}, {:.4}° {ew}", lat.abs(), lon.abs())
}

pub struct Viewer {
    pub root: gtk::Box,
    side: gtk::Box,
    title: gtk::Label,
    sub: gtk::Label,
    slot: Slot,
    sight: gtk::ScrolledWindow,
    percent: gtk::Label,
    zooms: gtk::Box,
    player: Rc<Player>,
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
    pencil: gtk::Button,
    share: gtk::Button,
    editor: Rc<Editor>,
    /// To the shots that look nearly the same.
    takes: gtk::Button,
    /// Photos that look like the one with this number.
    like: RefCell<(i64, Vec<i64>)>,
    /// The ways to other photos.
    ways: [gtk::Button; 2],
    /// The long side of what is shown, in pixels.
    fine: Cell<u32>,
    /// The last few photos, and one that may be next, ready to show.
    ready: RefCell<Vec<(Fine, gtk::gdk::MemoryTexture)>>,
    coming: RefCell<Vec<Fine>>,
    /// Which way the person goes through the photos, if they do.
    way: Cell<isize>,
    since: Cell<std::time::Instant>,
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
        let pencil = icon("yaad-edit-symbolic", "Edit (E)");
        let share = icon("yaad-share-symbolic", "Share…");
        let delete = icon("yaad-trash-symbolic", "Delete");
        let info = icon("yaad-info-symbolic", "Details (I)");
        info.add_css_class("on");
        let bar = gtk::Box::builder().spacing(4).margin_top(8).margin_bottom(8).margin_start(8).margin_end(8).build();
        bar.append(&close);
        bar.append(&names);
        let restore = gtk::Button::builder().label("Restore").valign(gtk::Align::Center).css_classes(["flat", "restore"]).build();
        for b in [&restore, &heart, &pencil, &share, &delete, &info] {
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
        let takes = gtk::Button::builder().halign(gtk::Align::Center).valign(gtk::Align::End).margin_bottom(12).css_classes(["takes"]).visible(false).build();
        photo.add_overlay(&takes);
        let player = Player::new(&slot.picture);
        photo.add_overlay(&player.bar);
        let busy = gtk::Spinner::builder().halign(gtk::Align::Center).valign(gtk::Align::Center).css_classes(["busy"]).can_target(false).visible(false).build();
        let editor = Editor::new(&slot.picture, &busy);
        photo.add_overlay(&editor.over);
        photo.add_overlay(&busy);
        bar.append(&editor.acts);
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
        side.append(&editor.side);
        let root = gtk::Box::builder().visible(false).focusable(true).css_classes(["viewer"]).build();
        crate::dialogs::named(&root, "Photo");
        root.append(&side);

        let me = Rc::new(Viewer {
            root, side, title, sub, slot, sight, percent, zooms, player,
            zoom: Cell::new(1.0), kinds, kind: Cell::default(), busy, film, film_scroll, panel, panel_scroll, heart, info, delete, restore,
            bin: Cell::default(),
            pencil,
            share,
            editor,
            takes,
            like: RefCell::default(),
            ways: [back, next],
            ready: RefCell::default(),
            coming: RefCell::default(),
            way: Cell::new(0),
            since: Cell::new(std::time::Instant::now()),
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
        on(&me.ways[0], |v| v.step(-1));
        on(&me.ways[1], |v| v.step(1));
        on(&me.pencil, |v| v.edit());
        on(&me.share, |v| {
            let one = v.ui().zip(v.now.get());
            if let Some((ui, id)) = one {
                crate::share::ask(&ui, &[id]);
            }
        });
        on(&me.takes, |v| {
            if let Some(ui) = v.ui() {
                v.close();
                ui.go(Page::CleanUp);
            }
        });
        let weak = Rc::downgrade(&me);
        me.editor.when_over(move || {
            if let Some(v) = weak.upgrade() {
                v.edited();
            }
        });
        on(&me.heart, |v| v.favourite());
        on(&me.delete, |v| v.delete());
        on(&me.restore, |v| v.restore());
        on(&me.info, |v| v.details());
        let weak = Rc::downgrade(&me);
        me.player.when_over(move |why| {
            let Some(v) = weak.upgrade() else { return };
            v.still();
            if let Some((ui, why)) = v.ui().zip(why) {
                ui.say(&format!("This video can’t be played. {why}"), None::<fn(&Rc<Ui>)>);
            }
        });
        let twice = gtk::GestureClick::new();
        let weak = Rc::downgrade(&me);
        // Where it's let go: a drag is no click.
        twice.connect_released(move |_, n, _, _| {
            if let Some(v) = weak.upgrade().filter(|v| n == 1 && v.player.has_film()) {
                v.player.flip();
            }
        });
        let weak = Rc::downgrade(&me);
        twice.connect_pressed(move |_, n, x, y| {
            if let Some(v) = weak.upgrade().filter(|v| n == 2 && !v.player.has_film()) {
                // To the photo's own pixels, if it has clearly more than fit.
                let own = 1.0 / v.whole();
                v.zoom_at(if v.zoom.get() > 1.0 { 1.0 } else if own > 1.5 { own } else { 2.5 }, Some((x, y)));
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
        let pinch = gtk::GestureZoom::new();
        let begin = Rc::new(Cell::new(1.0));
        let (weak, at) = (Rc::downgrade(&me), begin.clone());
        pinch.connect_begin(move |_, _| at.set(weak.upgrade().map_or(1.0, |v| v.zoom.get())));
        let weak = Rc::downgrade(&me);
        pinch.connect_scale_changed(move |g, by| {
            if let Some(v) = weak.upgrade() {
                v.zoom_at(begin.get() * by, g.bounding_box_center());
            }
        });
        me.sight.add_controller(pinch);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, state| {
            use gtk::gdk::{Key, ModifierType};
            let Some(v) = weak.upgrade() else { return glib::Propagation::Proceed };
            if v.editor.is_on() {
                let ctrl = state.contains(ModifierType::CONTROL_MASK);
                match key {
                    Key::Escape => v.editor.leave(),
                    Key::z if ctrl => v.editor.undo(),
                    Key::s if ctrl => v.editor.save(),
                    _ => return glib::Propagation::Proceed,
                }
                return glib::Propagation::Stop;
            }
            if state.intersects(ModifierType::CONTROL_MASK | ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let film = v.player.has_film();
            match key {
                // The line has its own use for them.
                Key::Left | Key::Right if v.player.on_line() => return glib::Propagation::Proceed,
                Key::space if film && (v.root.is_focus() || v.player.on_line()) => v.player.flip(),
                Key::m | Key::M if film => v.player.hush(),
                Key::Escape => v.leave(),
                Key::Left => v.step(-1),
                Key::Right => v.step(1),
                Key::f | Key::F => v.favourite(),
                Key::i | Key::I => v.details(),
                Key::e | Key::E => v.edit(),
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
        self.editor.attach(ui);
    }

    fn ui(&self) -> Option<Rc<Ui>> {
        self.ui.borrow().upgrade()
    }

    pub fn set_phone(&self, phone: bool) {
        self.phone.set(phone);
        self.editor.set_phone(phone);
        self.zooms.set_opacity(if phone { 0.0 } else { 1.0 });
        self.zooms.set_can_target(!phone);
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
        self.zoom_at(to, None);
    }

    /// How many pixels of the screen a pixel of the photo gets when all of it
    /// is in the window.
    fn whole(&self) -> f64 {
        let (w, h) = (f64::from(self.sight.width()), f64::from(self.sight.height()));
        let (wide, tall) = self.now.get().and_then(|id| {
            let ui = self.ui()?;
            let item = self.version(ui.state.borrow().get(id)?);
            let f = &item.photo.file;
            Some((f64::from(f.width.max(1)), f64::from(f.height.max(1))))
        }).unwrap_or((1.0, 1.0));
        (w / wide).min(h / tall).max(0.0001) * crate::look::scale(&self.sight)
    }

    /// Zoom, and keep this point of the window where it is.
    fn zoom_at(&self, to: f64, point: Option<(f64, f64)>) {
        let to = if self.player.has_film() || self.editor.is_on() { 1.0 } else { to };
        let (w, h) = (f64::from(self.sight.width()), f64::from(self.sight.height()));
        let point = point.unwrap_or((w / 2.0, h / 2.0));
        // 100% is one pixel of the photo on one pixel of the screen.
        let whole = self.whole();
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
        for (a, page, at) in [(self.sight.hadjustment(), w, point.0), (self.sight.vadjustment(), h, point.1)] {
            let on = (a.value() + at) * by;
            a.set_upper((page * to).max(page));
            a.set_value(on - at);
        }
    }

    pub fn open(self: &Rc<Self>, id: i64, list: Vec<i64>) {
        self.list.replace(list);
        // The numbers of locked photos are below 0. Like those in the Trash,
        // they can only go back.
        let bin = id < 0 || self.ui().is_some_and(|ui| ui.state.borrow().get(id).is_some_and(|i| i.photo.trashed.is_some()));
        self.bin.set(bin);
        self.restore.set_label(if id < 0 { "Move Out" } else { "Restore" });
        self.restore.set_visible(bin);
        self.heart.set_visible(!bin);
        self.delete.set_visible(!bin);
        self.pencil.set_visible(!bin);
        self.share.set_visible(!bin);
        self.root.set_visible(true);
        self.show(id);
        self.root.grab_focus();
    }

    fn edit(self: &Rc<Self>) {
        let (Some(ui), Some(id), false) = (self.ui(), self.now.get(), self.bin.get() || self.editor.is_on()) else { return };
        let Some(item) = ui.state.borrow().get(id).map(|i| self.version(i)) else { return };
        let develop = self.kind.get() > 0 && item.is_raw();
        self.editing(true);
        self.editor.open(item, develop);
    }

    /// Ctrl+S.
    pub fn save(&self) {
        if self.editor.is_on() {
            self.editor.save();
        }
    }

    /// Somebody wants discarded changes back. Is the photo still here?
    pub fn edit_again(&self, item: &Rc<Item>) -> bool {
        let same = !self.editor.is_on() && self.now.get().and_then(|id| Some(self.version(self.ui()?.state.borrow().get(id)?))).is_some_and(|i| i.key == item.key);
        if same {
            self.editing(true);
        }
        same
    }

    /// Everything else makes room for the editor, and comes back.
    fn editing(&self, on: bool) {
        if on {
            self.zoom_to(1.0);
            self.player.close();
            self.kinds.set_visible(false);
            self.takes.set_visible(false);
        }
        self.panel_scroll.set_visible(!on && self.info.has_css_class("on"));
        for b in [&self.heart, &self.pencil, &self.share, &self.delete] {
            b.set_visible(!on && !self.bin.get());
        }
        self.info.set_visible(!on);
        self.zooms.set_visible(!on);
        self.ways.iter().for_each(|b| b.set_visible(!on));
        // Its room stays, so that the photo doesn't jump.
        self.film.set_visible(!on);
    }

    /// The editor closed: show the photo as it is.
    fn edited(self: &Rc<Self>) {
        self.editing(false);
        let item = self.now.get().and_then(|id| self.ui()?.state.borrow().get(id).cloned());
        let Some(item) = item else { return };
        if let Some(long) = item.photo.file.length {
            self.player.open(&item.key.0, long);
        }
        self.zooms.set_visible(!item.is_video());
        self.tabs(&item);
        self.tell_takes(&item);
        self.still();
        self.root.grab_focus();
    }

    /// Close, and go on in the grid where the photo is.
    fn leave(self: &Rc<Self>) {
        if self.editor.is_on() {
            return self.editor.leave();
        }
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
        self.editor.end();
        self.way.set(0);
        self.ready.borrow_mut().clear();
        self.wait(false);
        self.player.close();
        self.root.set_visible(false);
        self.slot.picture.set_paintable(gtk::gdk::Paintable::NONE);
    }

    fn step(self: &Rc<Self>, by: isize) {
        self.way.set(by);
        if let Some(id) = self.beside(by) {
            self.show(id);
        }
    }

    /// The photo that is this many steps from the one that is shown.
    fn beside(&self, by: isize) -> Option<i64> {
        let list = self.list.borrow();
        let at = list.iter().position(|i| Some(*i) == self.now.get())?;
        list.get((at as isize + by).rem_euclid(list.len() as isize) as usize).copied()
    }

    /// Enough pixels for a photo that fills the screen the window is on.
    fn screen(&self) -> u32 {
        let on = self.root.native().and_then(|n| n.surface()).and_then(|s| {
            let at = self.root.display().monitor_at_surface(&s)?.geometry();
            Some((f64::from(at.width().max(at.height())) * s.scale()).ceil() as u32)
        });
        on.map_or(2560, |long| long.clamp(1280, FINEST))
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
        match (self.ui(), self.now.get()) {
            (Some(ui), Some(id)) if id < 0 => crate::locked::move_out(&ui, vec![id]),
            (Some(ui), Some(id)) => ui.restore(vec![id]),
            _ => {}
        }
    }

    fn details(self: &Rc<Self>) {
        let on = !self.panel_scroll.is_visible();
        self.panel_scroll.set_visible(on);
        if on {
            self.info.add_css_class("on");
            self.now.get().iter().for_each(|id| self.look_around(*id));
        } else {
            self.info.remove_css_class("on");
        }
    }

    /// The library changed: the photo may have, too, or be gone.
    pub fn refresh(self: &Rc<Self>) {
        let (Some(ui), Some(id)) = (self.ui(), self.now.get()) else { return };
        let here = |id: i64| ui.state.borrow().get(id).is_some_and(|i| id < 0 || i.photo.trashed.is_some() == self.bin.get());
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
        if self.now.replace(Some(id)) != Some(id) {
            self.editor.end();
        }
        if item.is_screenshot() {
            let now = glib::DateTime::now_utc().map_or(0, |t| t.to_unix());
            // Only Clean Up wants to know: it's no harm when this isn't saved.
            let _ = ui.lib.borrow().set_opened(id, now);
        }
        self.kind.set(0);
        self.fine.set(0);
        match item.photo.file.length {
            Some(long) if id < 0 => {
                self.player.close();
                self.unlocked(&ui, item.key.0.clone(), move |v, file| v.player.open(file, long));
            }
            Some(long) => self.player.open(&item.key.0, long),
            None => self.player.close(),
        }
        self.zooms.set_visible(!item.is_video());
        self.zoom_to(1.0);
        // The small copy is there at once; the large one takes a moment.
        self.thumbs.show(&self.slot, &item.key, (0, 0));
        self.slot.picture.set_alternative_text(Some(&item.says()));
        self.load(self.screen());
        self.tell(&ui, &item);
        self.tabs(&item);
        self.strip(&ui, id);
        self.look_around(id);
    }

    /// A locked film has to be made readable first. For others, `then` runs at
    /// once.
    fn unlocked(self: &Rc<Self>, ui: &Rc<Ui>, file: String, then: impl Fn(&Rc<Self>, &str) + 'static) {
        if !crate::locked::inside(file.as_ref()) {
            return then(self, &file);
        }
        let (me, ui, id, path) = (self.clone(), ui.clone(), self.now.get(), file.clone());
        glib::spawn_future_local(async move {
            let done = gtk::gio::spawn_blocking(move || crate::locked::whole(path.as_ref())).await;
            if me.now.get() != id {
                return;
            }
            match done {
                Ok(Ok(())) => then(&me, &file),
                Ok(Err(e)) => ui.say(&format!("The video can’t be opened. {e}"), None::<fn(&Rc<Ui>)>),
                Err(_) => ui.say("The video can’t be opened", None::<fn(&Rc<Ui>)>),
            }
        });
    }

    /// Nothing of what was shown stays in memory.
    pub fn forget(&self) {
        self.ready.borrow_mut().clear();
        self.slot.picture.set_paintable(gtk::gdk::Paintable::NONE);
        clear(&self.film);
    }

    /// Ask what looks like this photo, if somebody stays with it.
    fn look_around(self: &Rc<Self>, id: i64) {
        let me = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            let Some(me) = me.upgrade() else { return };
            if me.now.get() == Some(id) && me.panel_scroll.is_visible() && me.like.borrow().0 != id && !me.bin.get()
                && let Some(ui) = me.ui()
            {
                ui.sense.like(id);
            }
        });
    }

    /// The answer.
    pub fn alike(self: &Rc<Self>, id: i64, photos: Vec<i64>) {
        if self.now.get() != Some(id) {
            return;
        }
        self.like.replace((id, photos));
        let Some(ui) = self.ui() else { return };
        let item = ui.state.borrow().get(id).cloned();
        if let Some(item) = item {
            self.tell(&ui, &item);
        }
    }

    /// "Best of 3, compare"
    fn tell_takes(&self, item: &Rc<Item>) {
        let takes = self.ui().and_then(|ui| ui.state.borrow().takes(item.id())).filter(|_| !item.is_video() && !self.editor.is_on());
        self.takes.set_visible(takes.is_some());
        let Some((at, all)) = takes else { return };
        let b = gtk::Box::builder().spacing(8).build();
        b.append(&gtk::Image::from_icon_name("yaad-stack-symbolic"));
        b.append(&gtk::Label::new(Some(&if at == 0 { format!("Best of {all}, compare") } else { format!("One of {all}, compare") })));
        self.takes.set_child(Some(&b));
    }

    /// The file of this shot that is shown.
    fn version(&self, item: &Rc<Item>) -> Rc<Item> {
        self.kind.get().checked_sub(1).and_then(|i| item.others.get(i)).unwrap_or(item).clone()
    }

    /// The video is over: the photo again.
    fn still(&self) {
        let item = self.now.get().and_then(|id| self.ui()?.state.borrow().get(id).cloned());
        if let Some(item) = item {
            self.thumbs.show(&self.slot, &item.key, (0, 0));
            self.fine.set(0);
            self.load(self.screen());
        }
    }

    /// JPEG or RAW: a button for each file. And one that plays a Live Photo.
    fn tabs(self: &Rc<Self>, item: &Rc<Item>) {
        clear(&self.kinds);
        self.kinds.set_visible(!item.others.is_empty());
        if item.others.is_empty() {
            return;
        }
        if let Some(film) = item.live() {
            let b = gtk::Box::builder().spacing(6).build();
            b.append(&gtk::Image::from_icon_name("yaad-live-symbolic"));
            b.append(&gtk::Label::new(Some("Live")));
            let b = gtk::Button::builder().child(&b).tooltip_text("Play the Live Photo").focus_on_click(false).css_classes(["flat"]).build();
            let (me, file) = (Rc::downgrade(self), film.key.0.clone());
            b.connect_clicked(move |_| {
                let Some((me, ui)) = me.upgrade().and_then(|me| Some((me.clone(), me.ui()?))) else { return };
                me.zoom_to(1.0);
                me.unlocked(&ui, file.clone(), |v, file| v.player.once(file));
            });
            self.kinds.append(&b);
        }
        let all: Vec<_> = std::iter::once(item).chain(&item.others).enumerate().filter(|(_, f)| !f.is_video() && !f.key.0.ends_with(".xmp")).collect();
        if all.len() < 2 {
            return;
        }
        let mut first: Option<gtk::ToggleButton> = None;
        for &(i, file) in &all {
            let mut name = file.kind();
            // Two RAW files, from the camera and from a converter.
            if all.iter().filter(|(_, f)| f.kind() == name).count() > 1 {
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
            self.player.close();
            self.fine.set(0);
            self.load(if self.zoom.get() > 1.0 { FINEST } else { self.screen() });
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
        self.since.set(std::time::Instant::now());
        let want = Fine { key, side: side.min(long), develop };
        let ready = self.ready.borrow().iter().find(|r| r.0 == want).map(|r| r.1.clone());
        if ready.is_some() {
            return self.present(&want, ready);
        }
        self.wait(develop);
        self.fetch(want, false);
    }

    /// Have a photo made, unless that is happening already. `early`: nobody
    /// has asked for it yet.
    fn fetch(&self, want: Fine, early: bool) {
        let Some(ui) = self.ui().filter(|_| !self.coming.borrow().contains(&want)) else { return };
        self.coming.borrow_mut().push(want.clone());
        glib::spawn_future_local(async move {
            let made = large(want.clone(), early).await;
            let v = &ui.viewer;
            v.coming.borrow_mut().retain(|w| *w != want);
            let Some(texture) = made else {
                // Its turn never came. Is it wanted after all?
                if v.wants(&want) {
                    v.fetch(want, false);
                }
                return;
            };
            // Not one with all its pixels: that takes too much memory.
            if let Some(t) = texture.clone().filter(|_| v.now.get().is_some() && want.side <= v.screen()) {
                let mut ready = v.ready.borrow_mut();
                ready.truncate(2);
                ready.insert(0, (want.clone(), t));
            }
            v.present(&want, texture);
        });
    }

    /// Is this what has to be on the screen now? A finer one, or another
    /// photo, may have been asked for since.
    fn wants(&self, f: &Fine) -> bool {
        let Some((ui, id)) = self.ui().zip(self.now.get()) else { return false };
        let state = ui.state.borrow();
        let item = state.get(id).map(|i| self.version(i));
        let develop = self.kind.get() > 0 && item.as_ref().is_some_and(|i| i.is_raw());
        item.is_some_and(|i| i.key == f.key) && develop == f.develop && self.fine.get() == f.side
    }

    fn present(&self, f: &Fine, texture: Option<gtk::gdk::MemoryTexture>) {
        if self.editor.is_on() || !self.wants(f) {
            return;
        }
        self.wait(false);
        if let Some(t) = texture {
            self.thumbs.done(&self.slot);
            // It plays already.
            if !self.player.is_on() {
                self.slot.picture.set_paintable(Some(&t));
            }
            if self.zoom.get() <= 1.0 {
                crate::times::say("open", self.since.get());
                self.ahead();
            }
        } else if let Some(ui) = self.ui().filter(|_| f.develop) {
            ui.say("This RAW file can’t be developed", None::<fn(&Rc<Ui>)>);
            if let Some(b) = self.kinds.first_child().and_downcast::<gtk::ToggleButton>() {
                b.set_active(true);
            }
        }
    }

    /// Somebody who goes from photo to photo wants the next one soon.
    fn ahead(&self) {
        if self.way.get() == 0 || crate::gentle::resting() {
            return;
        }
        let (Some(ui), Some(id)) = (self.ui(), self.beside(self.way.get())) else { return };
        let Some(item) = ui.state.borrow().get(id).cloned() else { return };
        let f = &item.photo.file;
        if item.is_video() {
            return;
        }
        let want = Fine { key: item.key.clone(), side: self.screen().min(f.width.max(f.height)), develop: false };
        if !self.ready.borrow().iter().any(|r| r.0 == want) {
            self.fetch(want, true);
        }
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
        // A phone has no room for the time. The details have it.
        let time = if self.phone.get() { String::new() } else { format!(", {}", crate::look::clock(item.time())) };
        self.sub.set_text(&(item.date() + &time));
        let loved = item.photo.favourite;
        self.heart.set_icon_name(if loved { "yaad-heart-full-symbolic" } else { "yaad-heart-symbolic" });
        self.heart.set_tooltip_text(Some(if loved { "Remove From Favourites (F)" } else { "Favourite (F)" }));

        self.tell_takes(item);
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
            let b = section(if item.is_video() { "Text in This Video" } else { "Text in This Photo" });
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
            let b = section(if item.is_video() { "In This Video" } else { "In This Photo" });
            let flow = Wrap::new(0);
            for t in &item.things {
                let tag = gtk::Button::builder().label(t).css_classes(["tag", "flat"]).build();
                let (ui, t) = (ui.clone(), t.clone());
                tag.connect_clicked(move |_| ui.go(Page::Thing(t.clone())));
                flow.add(&tag);
            }
            b.append(&flow);
        }
        if !self.bin.get() {
            let b = section("People");
            let flow = crate::people::chips(ui, &ui.state.borrow().faces(item));
            let add = gtk::Button::builder().label("Add Person").css_classes(["tag", "flat", "outline"]).build();
            let (to, id) = (ui.clone(), item.id());
            add.connect_clicked(move |_| crate::people::in_photo(&to, id));
            flow.add(&add);
            b.append(&flow);
        }
        let like = self.like.borrow().clone();
        let like: Vec<_> = {
            let state = ui.state.borrow();
            let near = like.1.iter().filter(|_| like.0 == item.id()).filter_map(|i| state.get(*i).cloned());
            // Shots of the same moment are behind their own button.
            near.filter(|i| i.photo.trashed.is_none() && state.takes(i.id()).is_none_or(|t| t.0 == 0)).take(4).collect()
        };
        if !like.is_empty() {
            let b = section("More Like This");
            let row = gtk::Box::builder().spacing(4).homogeneous(true).css_classes(["like"]).build();
            for i in &like {
                let slot = Slot::new(gtk::ContentFit::Cover);
                self.thumbs.show(&slot, &i.key, (0, 0));
                let square = gtk::AspectFrame::builder().ratio(1.0).obey_child(false).build();
                let o = gtk::Overlay::builder().child(&square).overflow(gtk::Overflow::Hidden).build();
                square.set_size_request(-1, 66);
                o.add_overlay(&slot.picture);
                let to = gtk::Button::builder().child(&o).build();
                crate::dialogs::named(&to, &i.says());
                let (me, id) = (Rc::downgrade(self), i.id());
                to.connect_clicked(move |_| {
                    if let Some(me) = me.upgrade() {
                        // On a page without it, go on in all photos.
                        if !me.list.borrow().contains(&id) {
                            let all = me.ui().map(|ui| ui.state.borrow().live().map(|i| i.id()).collect());
                            me.list.replace(all.unwrap_or_default());
                        }
                        me.way.set(0);
                        me.show(id);
                        me.root.grab_focus();
                    }
                });
                row.append(&to);
            }
            // Four places, even for one photo.
            (like.len()..4).for_each(|_| row.append(&gtk::Box::default()));
            b.append(&row);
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
        if !self.bin.get()
            && let Some(title) = when.first_child()
        {
            // The name and the way to change it are one line.
            when.remove(&title);
            title.set_hexpand(true);
            title.set_valign(gtk::Align::Center);
            let edit = gtk::Button::builder().label("Edit").tooltip_text("Edit Date and Place").css_classes(["flat"]).build();
            let (to, id) = (ui.clone(), item.id());
            edit.connect_clicked(move |_| crate::places::edit(&to, id));
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            line.append(&title);
            line.append(&edit);
            // Or the panel would take half of the window.
            line.set_hexpand(false);
            when.append(&line);
        }
        fact(&when, "yaad-time-symbolic", &format!("{} at {}", item.date(), crate::look::clock(item.time())), "");
        if let Some(at) = item.photo.file.place {
            let spot = degrees(at);
            match &place {
                Some(_) => fact(&when, "yaad-place-symbolic", &item.places.join(", "), &spot),
                None => fact(&when, "yaad-place-symbolic", &spot, ""),
            }
        }
        let f = &item.photo.file;
        let file = section("File");
        if !f.camera.is_empty() || !f.exposure.is_empty() {
            fact(&file, "yaad-camera-symbolic", if f.camera.is_empty() { "Camera" } else { &f.camera }, &f.exposure);
        }
        let long = f.length.map(|l| format!("Video, {}, ", crate::player::clock(l))).unwrap_or_default();
        let mut about = format!("{long}{} × {}, {}", f.width, f.height, glib::format_size(f.size));
        for o in &item.others {
            let name = std::path::Path::new(&o.key.0).file_name().unwrap_or_default().to_string_lossy();
            about += &format!(", with {name}, {}", glib::format_size(o.photo.file.size));
        }
        fact(&file, "yaad-photos-symbolic", &name, &about);
        let dir = std::path::Path::new(&item.key.0).parent().unwrap_or(std::path::Path::new("/"));
        if item.id() < 0 {
            fact(&file, "yaad-lock-symbolic", "Encrypted in the locked album", "");
        } else {
            fact(&file, "yaad-album-symbolic", &crate::dialogs::short(dir), "");
        }
        if let Some(name) = ui.beside.of(&item.key.0) {
            fact(&file, "yaad-thing-symbolic", "Labels saved with the photo", &name);
        }
    }
}
