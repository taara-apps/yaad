//! Where photos were taken: the map, the places below it, and the day and the
//! place of a photo when the file has them wrong. `map.rs` draws the world.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use adw::prelude::*;
use gtk::{gio, glib};
use yaad_library::Own;
use yaad_place::{Spot, Towns, flat};

use crate::dialogs::named;
use crate::grid::words;
use crate::map::Map;
use crate::state::{Item, MONTHS, Page, State, counted};
use crate::thumbs::Slot;
use crate::ui::{Room, Ui, card};

/// Rows below the map before "Show All".
const ROWS: usize = 100;

// ------------------------------------------------------------ the names

/// As the library keeps it.
pub fn write(s: &Spot) -> String {
    [&*s.name, &s.region, &s.country].join("\t")
}

pub fn read(text: &str) -> Option<Spot> {
    let mut parts = text.split('\t').map(str::to_owned);
    let mut next = || parts.next().unwrap_or_default();
    Some(Spot { name: next(), region: next(), country: next() }).filter(|s| !s.name.is_empty())
}

/// "Uttar Pradesh, India": what a place is in.
fn within(s: &Spot) -> String {
    let mut parts = vec![&s.region, &s.country];
    parts.retain(|p| !p.is_empty() && **p != s.name);
    parts.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(", ")
}

/// "Ottawa and Gatineau"
pub fn title(at: &[Spot]) -> String {
    match at {
        [] => String::new(),
        [a] => a.name.clone(),
        [a, b] => format!("{} and {}", a.name, b.name),
        [a, more @ ..] => format!("{} and {} more", a.name, more.len()),
    }
}

/// A place and its photos, newest first.
pub struct Here {
    pub spot: Spot,
    pub items: Vec<Rc<Item>>,
}

impl Here {
    /// In the middle of where its photos were taken, on the flat map.
    fn at(&self) -> (f64, f64) {
        let all: Vec<_> = self.items.iter().filter_map(|i| i.photo.file.place).map(|p| flat(p.0, p.1)).collect();
        let n = all.len().max(1) as f64;
        (all.iter().map(|p| p.0).sum::<f64>() / n, all.iter().map(|p| p.1).sum::<f64>() / n)
    }

    /// "August 2026, May 2025"
    fn when(&self) -> String {
        let mut months: Vec<(i32, u32)> = self.items.iter().map(|i| (i.year, i.month)).collect();
        months.dedup();
        let said = months.iter().take(2).map(|(y, m)| format!("{} {y}", MONTHS[*m as usize - 1]));
        said.collect::<Vec<_>>().join(", ")
    }
}

/// A favourite, or the newest.
fn front(items: &[Rc<Item>]) -> &Rc<Item> {
    items.iter().find(|i| i.photo.favourite).unwrap_or(&items[0])
}

/// The places with the most photos first.
pub fn all(state: &State) -> Vec<Here> {
    let mut at: HashMap<&Spot, usize> = HashMap::new();
    let mut out: Vec<Here> = Vec::new();
    for i in state.live() {
        let Some(s) = &i.spot else { continue };
        let n = *at.entry(s).or_insert_with(|| {
            out.push(Here { spot: s.clone(), items: Vec::new() });
            out.len() - 1
        });
        out[n].items.push(i.clone());
    }
    out.sort_by(|a, b| b.items.len().cmp(&a.items.len()).then_with(|| a.spot.cmp(&b.spot)));
    out
}

pub fn count(state: &State) -> usize {
    state.live().filter_map(|i| i.spot.as_ref()).collect::<std::collections::HashSet<_>>().len()
}

// ------------------------------------------------------------- the page

pub struct Places {
    pub view: gtk::ScrolledWindow,
    page: gtk::Box,
    map: Map,
    whole: gtk::Button,
    closer: gtk::Button,
    further: gtk::Button,
    credit: gtk::Button,
    list: gtk::ListBox,
    here: RefCell<Vec<Here>>,
    /// Photos one by one, for when the streets are there.
    photos: RefCell<Vec<Rc<Item>>>,
    /// Which photos the page shows, to do nothing when they are the same.
    mark: Cell<u64>,
    every: Cell<bool>,
    /// Said that there are no streets, because the internet is off.
    told: Cell<bool>,
    ui: RefCell<std::rc::Weak<Ui>>,
}

impl Places {
    pub fn new() -> Rc<Places> {
        Rc::new_cyclic(|me: &std::rc::Weak<Places>| {
            let weak = me.clone();
            let map = Map::new(move |of, photos| {
                weak.upgrade().and_then(|p| p.pin(of, photos)).unwrap_or_else(|| gtk::Box::new(gtk::Orientation::Vertical, 0).upcast())
            });
            let button = |icon: &str, tip: &str| {
                let b = gtk::Button::builder().icon_name(icon).tooltip_text(tip).css_classes(["image-button"]).build();
                named(&b, tip);
                b
            };
            let whole = gtk::Button::builder().css_classes(["over-map"]).halign(gtk::Align::Start).valign(gtk::Align::End).margin_start(12).margin_bottom(12).build();
            let (further, closer) = (button("yaad-minus-symbolic", "Zoom Out (−)"), button("yaad-add-symbolic", "Zoom In (+)"));
            let zooms = gtk::Box::builder().css_classes(["over-map", "zooms"]).halign(gtk::Align::End).valign(gtk::Align::Start).margin_end(12).margin_top(12).build();
            zooms.append(&further);
            zooms.append(&closer);
            let credit = gtk::Button::builder().css_classes(["credit"]).halign(gtk::Align::End).valign(gtk::Align::End).visible(false).build();
            let over = gtk::Overlay::builder().child(&map).overflow(gtk::Overflow::Hidden).css_classes(["map-box"]).build();
            for w in [whole.upcast_ref::<gtk::Widget>(), zooms.upcast_ref(), credit.upcast_ref()] {
                over.add_overlay(w);
            }
            let list = card();
            let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(32).valign(gtk::Align::Start).build();
            page.append(&over);
            page.append(&list);
            let view = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&page).build();

            let (m, by) = (map.clone(), closer.clone());
            by.connect_clicked(move |_| m.zoom(2.0));
            let (m, by) = (map.clone(), further.clone());
            by.connect_clicked(move |_| m.zoom(0.5));
            let p = me.clone();
            whole.connect_clicked(move |_| {
                let Some(p) = p.upgrade() else { return };
                let points = if p.map.is_world() { p.home().1 } else { Vec::new() };
                p.map.show(&points);
            });
            let p = me.clone();
            list.connect_row_activated(move |_, r| {
                let Some((me, ui)) = p.upgrade().and_then(|p| Some((p.clone(), p.ui.borrow().upgrade()?))) else { return };
                let spot = me.here.borrow().get(r.index() as usize).map(|h| h.spot.clone());
                // After the places comes "Show All".
                if !me.every.get() && me.here.borrow().len() > ROWS + 10 && r.index() as usize == ROWS {
                    me.every.set(true);
                    me.rows(&ui);
                } else if let Some(s) = spot {
                    ui.go(Page::Place(vec![s]));
                }
            });
            let p = me.clone();
            credit.connect_clicked(move |_| {
                if let Some(ui) = p.upgrade().and_then(|p| p.ui.borrow().upgrade()) {
                    ui.open("https://www.openstreetmap.org/copyright");
                }
            });
            let p = me.clone();
            map.connect_moved(move || {
                if let Some(p) = p.upgrade() {
                    p.moved();
                }
            });
            Places {
                view, page, map, whole, closer, further, credit, list,
                here: RefCell::default(), photos: RefCell::default(), mark: Cell::default(), every: Cell::default(), told: Cell::default(), ui: RefCell::default(),
            }
        })
    }

    /// The country with the most photos, and its places.
    fn home(&self) -> (String, Vec<(f64, f64)>) {
        let here = self.here.borrow();
        let mut most: HashMap<&str, usize> = HashMap::new();
        for h in &*here {
            *most.entry(&h.spot.country).or_default() += h.items.len();
        }
        let Some((country, _)) = most.into_iter().max_by_key(|m| (m.1, std::cmp::Reverse(m.0))) else { return Default::default() };
        (country.to_owned(), here.iter().filter(|h| h.spot.country == country).map(Here::at).collect())
    }

    fn moved(&self) {
        let label = if self.map.is_world() { format!("Show {}", self.home().0) } else { "Show World".to_owned() };
        if self.whole.label().as_deref() != Some(&label) {
            self.whole.set_label(&label);
        }
        let (closer, further) = self.map.can();
        self.closer.set_sensitive(closer);
        self.further.set_sensitive(further);
        self.credit.set_visible(self.map.has_streets());
        let says = if self.map.failed() { "The street map can’t be downloaded now" } else { yaad_streets::CREDIT };
        if self.credit.label().as_deref() != Some(says) {
            self.credit.set_label(says);
        }
    }

    /// One or more places, or photos.
    fn pin(self: &Rc<Self>, of: &[usize], photos: bool) -> Option<gtk::Widget> {
        let ui = self.ui.borrow().upgrade()?;
        let (here, single) = (self.here.borrow(), self.photos.borrow());
        let items: Vec<Rc<Item>> = match photos {
            true => of.iter().map(|i| single[*i].clone()).collect(),
            false => of.iter().flat_map(|i| here[*i].items.iter().cloned()).collect(),
        };
        let spots: Vec<Spot> = match photos {
            true => items.iter().take(1).filter_map(|i| i.spot.clone()).collect(),
            false => of.iter().map(|i| here[*i].spot.clone()).collect(),
        };
        let face = if photos { front(&items) } else { front(&here[of[0]].items) };
        let slot = Slot::new(gtk::ContentFit::Cover);
        let pixels = (46.0 * crate::look::scale(&ui.window)) as u32;
        ui.thumbs.show(&slot, &face.key, (pixels, pixels));
        let size = gtk::Box::builder().width_request(46).height_request(46).build();
        let round = gtk::Overlay::builder().child(&size).overflow(gtk::Overflow::Hidden).css_classes(["person"]).build();
        round.add_overlay(&slot.picture);
        let b = gtk::Button::builder().child(&round).css_classes(["pin"]).build();
        let says = format!("{}, {}", title(&spots), counted(&items));
        named(&b, &says);
        b.set_tooltip_text(Some(&says));
        let badge = gtk::Label::builder()
            .label(items.len().to_string())
            .css_classes(["badge"])
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .can_target(false)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        // The badge goes over the edge of the pin.
        let whole = gtk::Overlay::builder().child(&b).css_classes(["pinned"]).build();
        whole.add_overlay(&badge);
        let me = Rc::downgrade(self);
        let of = of.to_vec();
        b.connect_clicked(move |_| {
            if let Some((me, ui)) = me.upgrade().and_then(|m| Some((m.clone(), m.ui.borrow().upgrade()?))) {
                me.open(&ui, &of, photos);
            }
        });
        Some(whole.upcast())
    }

    /// A pin was pressed: go nearer until its places are apart, then open it.
    fn open(&self, ui: &Rc<Ui>, of: &[usize], photos: bool) {
        let points: Vec<(f64, f64)> = match photos {
            true => of.iter().filter_map(|i| self.photos.borrow()[*i].photo.file.place).map(|p| flat(p.0, p.1)).collect(),
            false => of.iter().map(|i| self.here.borrow()[*i].at()).collect(),
        };
        if points.len() > 1 && self.map.apart(&points) {
            return self.map.show(&points);
        }
        if photos {
            let mut list: Vec<i64> = of.iter().map(|i| self.photos.borrow()[*i].id()).collect();
            let first = front(&of.iter().map(|i| self.photos.borrow()[*i].clone()).collect::<Vec<_>>()).id();
            list.dedup();
            return ui.viewer.open(first, list);
        }
        let spots = of.iter().map(|i| self.here.borrow()[*i].spot.clone()).collect();
        ui.go(Page::Place(spots));
    }

    /// Show what the library has now.
    pub fn fill(self: &Rc<Self>, ui: &Rc<Ui>) {
        let new = self.ui.borrow().upgrade().is_none();
        if new {
            self.ui.replace(Rc::downgrade(ui));
        }
        let (side, phone) = (ui.side(), ui.room.get() == Room::Phone);
        self.page.set_margin_start(side);
        self.page.set_margin_end(side);
        self.page.set_margin_top(if phone { 16 } else { 24 });
        self.page.set_margin_bottom(if phone { 104 } else { 48 });
        let wants = ui.settings.borrow().streets;
        let streets = wants && crate::web::on();
        // Once, until it's on again. Not over the switch that turned it off.
        if streets {
            self.told.set(false);
        } else if wants && ui.window.visible_dialog().is_none() && !self.told.replace(true) {
            crate::web::may(ui, "download street maps");
        }
        self.map.set_streets(streets);
        let state = ui.state.borrow();
        let mark = {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            for i in state.live().filter(|i| i.spot.is_some()) {
                (i.id(), i.photo.favourite, &i.spot, i.year, i.month).hash(&mut h);
                i.photo.file.place.map(|p| (p.0.to_bits(), p.1.to_bits())).hash(&mut h);
            }
            h.finish()
        };
        if self.mark.replace(mark) == mark && !new {
            return self.moved();
        }
        let here = all(&state);
        drop(state);
        let first = self.here.borrow().is_empty();
        let places: Vec<_> = here.iter().map(|h| (h.at(), h.items.len())).map(|((x, y), n)| (x, y, n)).collect();
        let photos: Vec<Rc<Item>> = here.iter().flat_map(|h| h.items.iter().cloned()).collect();
        let single = photos.iter().map(|i| i.photo.file.place.map_or((0.0, 0.0), |p| flat(p.0, p.1)));
        let single = single.map(|(x, y)| (x, y, 1)).collect();
        self.here.replace(here);
        self.photos.replace(photos);
        if first {
            self.map.start(places.iter().map(|p| (p.0, p.1)).collect());
        }
        self.map.set_things(places, single);
        self.rows(ui);
        // The size may not be known yet, and with it what is seen.
        glib::idle_add_local_once(glib::clone!(#[weak(rename_to = me)] self, move || me.moved()));
    }

    fn rows(self: &Rc<Self>, ui: &Rc<Ui>) {
        while let Some(r) = self.list.row_at_index(0) {
            self.list.remove(&r);
        }
        let here = self.here.borrow();
        let most = if self.every.get() || here.len() <= ROWS + 10 { usize::MAX } else { ROWS };
        // Two that have the same name need more than that.
        let mut names: HashMap<&str, usize> = HashMap::new();
        here.iter().for_each(|h| *names.entry(&h.spot.name).or_default() += 1);
        for h in here.iter().take(most) {
            let slot = Slot::new(gtk::ContentFit::Cover);
            let pixels = (40.0 * crate::look::scale(&ui.window)) as u32;
            ui.thumbs.show(&slot, &front(&h.items).key, (pixels, pixels));
            let size = gtk::Box::builder().width_request(40).height_request(40).build();
            let picture = gtk::Overlay::builder().child(&size).overflow(gtk::Overflow::Hidden).valign(gtk::Align::Center).css_classes(["face"]).build();
            picture.add_overlay(&slot.picture);
            let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
            let about = within(&h.spot);
            let twice = names[h.spot.name.as_str()] > 1 && !about.is_empty();
            let name = if twice { format!("{}, {about}", h.spot.name) } else { h.spot.name.clone() };
            t.append(&words(&name, "setting"));
            t.append(&words(&h.when(), "sub"));
            let b = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).build();
            b.append(&picture);
            b.append(&t);
            b.append(&gtk::Label::builder().label(h.items.len().to_string()).css_classes(["sub"]).build());
            b.append(&gtk::Image::builder().icon_name("yaad-next-symbolic").css_classes(["dim-label"]).build());
            let row = gtk::ListBoxRow::builder().child(&b).build();
            named(&row, &format!("{name}, {}", counted(&h.items)));
            self.list.append(&row);
        }
        if here.len() > most {
            let row = gtk::ListBoxRow::builder().child(&gtk::Label::new(Some(&format!("Show All {} Places", here.len())))).build();
            self.list.append(&row);
        }
    }
}

// -------------------------------------------------------- date and place

/// A field for a day, with a calendar for those who would rather point at it.
pub fn with_calendar(day: &gtk::Entry) -> gtk::Box {
    let month = gtk::Calendar::new();
    let pop = gtk::Popover::builder().child(&month).build();
    let pick = gtk::MenuButton::builder().icon_name("yaad-time-symbolic").tooltip_text("Choose the Day").popover(&pop).css_classes(["image-button"]).build();
    named(&pick, "Choose the Day");
    let line = gtk::Box::builder().spacing(8).build();
    line.append(day);
    line.append(&pick);
    pop.connect_show(glib::clone!(#[weak] day, #[weak] month, move |_| {
        if let Some(d) = moment(&day.text(), "00:00") {
            month.select_day(&d);
        }
    }));
    month.connect_day_selected(glib::clone!(#[weak] day, #[weak] pop, move |m| {
        if pop.is_visible() {
            day.set_text(&m.date().format("%Y-%m-%d").unwrap_or_default());
        }
    }));
    line
}

/// Correct the day, the time and the place of a photo. The file stays as it is.
pub fn edit(ui: &Rc<Ui>, id: i64) {
    let Some(item) = ui.state.borrow().get(id).cloned() else { return };
    let vertical = gtk::Orientation::Vertical;
    let body = gtk::Box::builder().orientation(vertical).spacing(16).margin_start(24).margin_end(24).margin_top(4).margin_bottom(16).build();
    let field = |name: &str, text: &str, hint: &str| {
        let e = gtk::Entry::builder().text(text).placeholder_text(hint).width_chars(8).hexpand(true).activates_default(true).build();
        named(&e, name);
        let b = gtk::Box::builder().orientation(vertical).spacing(6).hexpand(true).build();
        b.append(&words(name, "name"));
        b.append(&e);
        (b, e)
    };
    let taken = item.photo.file.taken.clone();
    let (day_box, day) = field("Date", taken.get(..10).unwrap_or(""), "2026-08-31");
    let (time_box, time) = field("Time", &crate::look::clock(item.time()), &crate::look::clock("18:30"));
    day_box.remove(&day);
    day_box.append(&with_calendar(&day));
    let when = gtk::Box::builder().spacing(12).homogeneous(true).build();
    when.append(&day_box);
    when.append(&time_box);
    body.append(&when);
    let wrong = words("Choose a date and a time", "danger-text");
    wrong.set_visible(false);
    body.append(&wrong);

    let place = gtk::Box::builder().orientation(vertical).spacing(8).build();
    place.append(&words("Place", "name"));
    let find = gtk::SearchEntry::builder().placeholder_text("Search places").css_classes(["find"]).build();
    named(&find, "Search places");
    place.append(&find);
    let list = card();
    place.append(&list);
    let none = words("No place has this name.", "sub");
    none.set_visible(false);
    place.append(&none);
    body.append(&place);

    let acts = gtk::Box::builder().spacing(8).margin_top(16).margin_bottom(16).margin_start(24).margin_end(24).halign(gtk::Align::End).build();
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).child(&body).build();
    let bar = adw::ToolbarView::builder().content(&scroll).build();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.add_bottom_bar(&acts);
    let d = adw::Dialog::builder().title("Date and Place").content_width(440).content_height(620).child(&bar).build();
    let cancel = gtk::Button::builder().label("Cancel").build();
    cancel.connect_clicked(glib::clone!(#[weak] d, move |_| {
        d.close();
    }));
    let save = gtk::Button::builder().label("Save").css_classes(["suggested-action"]).build();
    acts.append(&cancel);
    acts.append(&save);
    d.set_default_widget(Some(&save));

    // Where it is said to be: nothing means as it was.
    let chosen: Rc<RefCell<Option<Found>>> = Rc::default();
    let was: Option<Found> = item.photo.file.place.map(|at| {
        let coordinates = || Spot { name: crate::viewer::degrees(at), ..Spot::default() };
        (read(&item.photo.spot).unwrap_or_else(coordinates), at)
    });
    let shown: Rc<RefCell<Vec<Found>>> = Rc::default();
    let show = {
        let (chosen, was, shown) = (chosen.clone(), was.clone(), shown.clone());
        glib::clone!(#[weak] list, #[weak] none, move |found: Vec<Found>| {
            while let Some(r) = list.row_at_index(0) {
                list.remove(&r);
            }
            none.set_visible(found.is_empty());
            list.set_visible(!found.is_empty());
            let now = chosen.borrow().clone().or(was.clone());
            for (spot, _) in &found {
                let b = gtk::Box::builder().spacing(12).build();
                b.append(&gtk::Image::from_icon_name("yaad-place-symbolic"));
                let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).margin_top(6).margin_bottom(6).build();
                t.append(&words(&spot.name, "body"));
                let about = within(spot);
                if !about.is_empty() {
                    t.append(&words(&about, "sub"));
                }
                b.append(&t);
                b.append(&gtk::Image::from_icon_name("yaad-check-symbolic"));
                let row = gtk::ListBoxRow::builder().child(&b).build();
                named(&row, &format!("{}, {about}", spot.name));
                tick(&row, now.as_ref().is_some_and(|n| n.0 == *spot));
                list.append(&row);
            }
            shown.replace(found);
        })
    };
    list.connect_row_activated(glib::clone!(#[strong] chosen, #[strong] was, move |l, r| {
        let Some(one) = shown.borrow().get(r.index() as usize).cloned() else { return };
        // Its own place is where the camera says, not the middle of the town.
        chosen.replace((was.as_ref().map(|w| &w.0) != Some(&one.0)).then_some(one));
        for n in 0.. {
            let Some(row) = l.row_at_index(n) else { break };
            tick(&row, row == *r);
        }
    }));
    // Before anything is typed: its own place, then those of other photos.
    let mut known: Vec<Found> = was.clone().into_iter().collect();
    for h in all(&ui.state.borrow()) {
        if known.len() < MOST && known.iter().all(|k| k.0 != h.spot) {
            let at = h.items.iter().find_map(|i| i.photo.file.place).unwrap_or_default();
            known.push((h.spot, at));
        }
    }
    show(known.clone());
    none.set_visible(false);
    let towns: Arc<Mutex<Option<Towns>>> = Arc::default();
    let turn = Rc::new(Cell::new(0));
    let look = {
        let (known, show) = (known.clone(), show.clone());
        move |text: String| {
            turn.set(turn.get() + 1);
            let mine = turn.get();
            let (towns, turn, known, show) = (towns.clone(), turn.clone(), known.clone(), show.clone());
            glib::spawn_future_local(async move {
                let typed = text.trim().to_owned();
                if typed.is_empty() {
                    return show(known);
                }
                let found = gio::spawn_blocking(move || {
                    let mut towns = towns.lock().unwrap_or_else(|e| e.into_inner());
                    search(towns.get_or_insert_with(Towns::open), &typed)
                });
                let found = found.await.unwrap_or_default();
                if turn.get() == mine {
                    show(found);
                }
            });
        }
    };
    find.connect_search_changed(move |f| look(f.text().into()));
    find.connect_activate(glib::clone!(#[weak] list, move |_| {
        if let Some(r) = list.row_at_index(0) {
            list.emit_by_name::<()>("row-activated", &[&r]);
        }
    }));

    let ids: Vec<i64> = item.ids().collect();
    let before = ui.lib.borrow().own(&ids).unwrap_or_default();
    let spots = item_spots(&item, None);
    let put = move |ui: &Rc<Ui>, own: &[(i64, Own)], spots: &[(i64, String)]| {
        let done = {
            let mut lib = ui.lib.borrow_mut();
            lib.set_own(own).and_then(|()| lib.set_spots(spots))
        };
        match done {
            Ok(()) => ui.reload(),
            Err(e) => ui.say(&format!("That couldn't be saved: {e}"), None::<fn(&Rc<Ui>)>),
        }
    };
    let save_as = {
        let before = before.clone();
        move |ui: &Rc<Ui>, own: Vec<(i64, Own)>, new: Vec<(i64, String)>| {
            put(ui, &own, &new);
            let (before, spots) = (before.clone(), spots.clone());
            ui.say("Date and place saved", Some(move |ui: &Rc<Ui>| put(ui, &before, &spots)));
        }
    };
    if before.iter().any(|b| b.1 != Own::default()) {
        let reset = gtk::Button::builder().label("Undo All Changes").tooltip_text("Use the date and the place in the file").css_classes(["flat"]).hexpand(true).halign(gtk::Align::Start).build();
        acts.set_halign(gtk::Align::Fill);
        acts.prepend(&reset);
        let (ui, ids, save_as) = (ui.clone(), ids.clone(), save_as.clone());
        reset.connect_clicked(glib::clone!(#[weak] d, move |_| {
            d.close();
            // The place in the file has to be looked up again.
            save_as(&ui, ids.iter().map(|i| (*i, Own::default())).collect(), Vec::new());
            ui.send_folder();
        }));
    }
    let hide = wrong.clone();
    for e in [&day, &time] {
        e.connect_changed(glib::clone!(#[weak] hide, move |_| hide.set_visible(false)));
    }
    let ui2 = ui.clone();
    save.connect_clicked(glib::clone!(#[weak] d, #[weak] day, #[weak] time, move |_| {
        let Some(when) = moment(&day.text(), &time.text()) else { return wrong.set_visible(true) };
        let when = when.format("%Y-%m-%d %H:%M").unwrap_or_default().to_string();
        // The seconds say which photos are of one moment.
        let new = (taken.get(..16) != Some(&*when)).then(|| format!("{when}:00"));
        let place = chosen.borrow().clone();
        d.close();
        if new.is_none() && place.is_none() {
            return;
        }
        let own = before.iter().map(|(id, b)| {
            let taken = new.clone().or_else(|| b.taken.clone());
            (*id, Own { taken, place: place.as_ref().map(|p| p.1).or(b.place) })
        });
        let spots = item_spots(&item, place.as_ref().map(|p| write(&p.0)));
        save_as(&ui2, own.collect(), spots);
    }));
    d.present(Some(&ui.window));
}

/// A place somebody can choose, and where it is.
type Found = (Spot, (f64, f64));

/// How many places the dialog offers.
const MOST: usize = 7;

/// The names for all files of a shot: a new one, or what they had.
fn item_spots(item: &Item, new: Option<String>) -> Vec<(i64, String)> {
    let old = std::iter::once((item.id(), &item.photo)).chain(item.others.iter().map(|o| (o.id(), &o.photo)));
    old.filter(|(_, p)| new.is_some() || !p.spot.is_empty()).map(|(id, p)| (id, new.clone().unwrap_or_else(|| p.spot.clone()))).collect()
}

fn tick(row: &gtk::ListBoxRow, on: bool) {
    if let Some(t) = row.child().and_then(|b| b.last_child()) {
        t.set_opacity(if on { 1.0 } else { 0.0 });
    }
    row.update_state(&[gtk::accessible::State::Selected(Some(on))]);
}

/// Towns by name, or the place of "45.42, -75.70".
fn search(towns: &Towns, typed: &str) -> Vec<Found> {
    let numbers: Vec<f64> = typed.split([',', ' ']).filter(|p| !p.is_empty()).map_while(|p| p.trim_end_matches('°').parse().ok()).collect();
    if let [lat, lon] = numbers[..]
        && lat.abs() <= 90.0
        && lon.abs() <= 180.0
    {
        let spot = towns.at(lat, lon).unwrap_or_else(|| Spot { name: crate::viewer::degrees((lat, lon)), ..Spot::default() });
        return vec![(spot, (lat, lon))];
    }
    towns.find(typed, MOST)
}

/// "2026-08-31" and "18:30", or "6:30 PM".
pub fn moment(day: &str, time: &str) -> Option<glib::DateTime> {
    let mut day = day.trim().split('-').map(|p| p.parse::<i32>().ok());
    let (y, m, d) = (day.next()??, day.next()??, day.next()??);
    if day.next().is_some() || !(1..=9999).contains(&y) {
        return None;
    }
    let time = time.trim().to_lowercase();
    let half = [("am", 0), ("pm", 12)].into_iter().find(|h| time.ends_with(h.0));
    let bare = half.map_or(&*time, |h| time.trim_end_matches(h.0).trim_end());
    let (hour, minute) = bare.split_once(':')?;
    let (hour, minute): (i32, i32) = (hour.parse().ok()?, minute.parse().ok()?);
    let hour = match half {
        Some((_, add)) if (1..=12).contains(&hour) => hour % 12 + add,
        Some(_) => return None,
        None => hour,
    };
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
        return None;
    }
    glib::DateTime::from_utc(y, m, d, hour, minute, 0.0).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_people_type() {
        let said = |d, t| moment(d, t).map(|w| w.format("%Y-%m-%d %H:%M").unwrap().to_string()).unwrap_or_default();
        assert_eq!(said("2026-08-31", "18:30"), "2026-08-31 18:30");
        assert_eq!(said("2026-8-1", " 6:05 PM"), "2026-08-01 18:05");
        assert_eq!(said("1969-07-20", "12:00 am"), "1969-07-20 00:00");
        for (d, t) in [("2026-02-30", "10:00"), ("", "10:00"), ("2026-02-03", ""), ("2026-02-03", "25:00"), ("2026-02-03", "13:00 pm"), ("2026-02-03", "10:-5")] {
            assert_eq!(said(d, t), "", "{d} {t}");
        }
    }

    #[test]
    fn names_go_to_the_library_and_back() {
        let agra = Spot { name: "Agra".into(), region: "Uttar Pradesh".into(), country: "India".into() };
        assert_eq!(read(&write(&agra)), Some(agra.clone()));
        assert_eq!(read(""), None);
        assert_eq!(within(&agra), "Uttar Pradesh, India");
        assert_eq!(title(&[agra.clone(), Spot { name: "Delhi".into(), ..Spot::default() }]), "Agra and Delhi");
    }

    #[test]
    fn a_place_can_be_found_by_its_numbers() {
        let t = Towns::open();
        assert_eq!(search(&t, "27.1751, 78.0421")[0].0.name, "Agra");
        assert_eq!(search(&t, "agra")[0].0.country, "India");
        assert_eq!(search(&t, "35 -40")[0].0.name, "35.0000° N, 40.0000° W");
    }
}
