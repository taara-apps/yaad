//! The window: the ways around, the bar on top, and what each page shows.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use yaad_library::Library;

use crate::grid::{Card, Cover, Did, Goal, Grid, Line, Tile, words};
use crate::sense::Sense;
use crate::settings::Settings;
use crate::state::{Group, Heap, Item, MONTHS, Page, Read, Scrap, State, Who, counted, photos};
use crate::thumbs::Thumbs;
use crate::viewer::Viewer;
use crate::work::{Event, Limits, Work};
use crate::wrap::Wrap;

/// What is on the page, while it is drawn.
#[derive(Default)]
struct Asked {
    asked: std::cell::OnceCell<String>,
    shown: std::cell::OnceCell<Rc<Vec<Rc<Item>>>>,
}

type Placed = HashMap<u64, Rc<Vec<yaad_layout::Band>>>;

/// How much room there is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Room {
    Wide,
    Tablet,
    Phone,
}

/// How much of it there is.
#[derive(Clone, Copy, PartialEq)]
pub enum Space {
    Normal,
    /// A large screen: photos and details are larger.
    Large,
    /// A phone on its side: bars are lower, and extras go.
    Low,
}

/// Hears what the models are doing.
type Listener = Box<dyn Fn(&str)>;
/// A name, an icon, where it leads and how many photos are there.
type Place = (String, &'static str, Page, usize);

pub struct Ui {
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    /// Photos are being copied into the library.
    pub importing: Cell<bool>,
    /// So many photos are left to look at for Clean Up.
    measuring: Cell<usize>,
    /// The files with labels beside the photos.
    pub beside: crate::labels::Beside,
    /// The last message with an Undo.
    undo: glib::WeakRef<adw::Toast>,
    split: adw::OverlaySplitView,
    nav: gtk::Box,
    rail: gtk::Box,
    orbit: gtk::Box,
    header: adw::HeaderBar,
    starts: gtk::Box,
    ends: gtk::Box,
    middle: gtk::Stack,
    groups: gtk::Box,
    title: gtk::Label,
    sub: gtk::Label,
    /// The page's name on phones, with what is on it.
    big: gtk::Label,
    big_sub: gtk::Label,
    big_box: gtk::Box,
    find: gtk::Box,
    entry: gtk::Entry,
    chips: gtk::Box,
    pages: gtk::Stack,
    places: Rc<crate::places::Places>,
    /// The way through the folders, or what can be made on Albums.
    above: gtk::Box,
    note: gtk::Box,
    others: gtk::Box,
    pub grid: Rc<Grid>,
    months: gtk::Box,
    actions: gtk::Box,
    /// The parts of View Options.
    sizes: gtk::Box,
    order: gtk::Box,
    pub thumbs: Rc<Thumbs>,
    pub viewer: Rc<Viewer>,
    pub story: Rc<crate::story::Story>,

    pub lib: RefCell<Library>,
    pub state: RefCell<State>,
    pub settings: RefCell<Settings>,
    pub work: Work,
    page: RefCell<Page>,
    /// Pages to go back to.
    trail: RefCell<Vec<Page>>,
    group: Cell<Group>,
    picked: RefCell<Option<BTreeSet<i64>>>,
    /// What a person said on the Clean Up page: this one goes, or stays.
    marks: RefCell<std::collections::HashMap<i64, bool>>,
    pub room: Cell<Room>,
    space: Cell<Space>,
    width: Cell<i32>,
    scanning: Cell<bool>,
    trouble: RefCell<String>,
    /// Photos left out because of their names.
    unnamed: Cell<usize>,
    /// Says what is wrong with the folder.
    banner: adw::Banner,
    /// What the models are doing, for Preferences.
    pub learning: RefCell<String>,
    pub learned: RefCell<Vec<Listener>>,
    /// Knows what photos look like, for the search.
    pub sense: Rc<Sense>,
    /// Photos that a search found only by their looks.
    looks: RefCell<HashSet<i64>>,
    /// Networks that are being downloaded.
    pub fetch: crate::get::Fetch,
    /// For Preferences: the download has begun or ended.
    pub fetching: RefCell<Option<Box<dyn Fn()>>>,
    memory: gio::MemoryMonitor,
    power: gio::PowerProfileMonitor,
    redraw: Cell<bool>,
    drawing: RefCell<Option<Asked>>,
    /// The width has changed, and how long the page took the last time.
    narrowed: Cell<bool>,
    slow: Cell<std::time::Duration>,
    /// Where the photos of each part go, for this width.
    placed: RefCell<(i32, Placed)>,
    /// Search for these words as they are.
    exact: Cell<bool>,
    /// The page is new: start at its top.
    fresh: Cell<bool>,
    /// The album groups that are open in the sidebar.
    open: RefCell<BTreeSet<String>>,
}

pub fn models_dir() -> PathBuf {
    glib::user_data_dir().join("yaad/models")
}

impl Ui {
    pub fn new(app: &adw::Application) -> Result<Rc<Ui>, String> {
        let data = glib::user_data_dir().join("yaad");
        std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
        let db = data.join("library.db");
        let lib = Library::open(&db).map_err(|e| e.to_string())?;
        let settings = Settings::load();
        crate::share::tidy();
        crate::locked::shut();
        crate::look::style(&settings.style);
        let cache = glib::user_cache_dir().join("yaad");
        let thumbs = Thumbs::new(cache.join("thumbs"));
        let (tell, told) = async_channel::unbounded();
        let (answer, answers) = async_channel::unbounded();
        let sense = Sense::start(db.clone(), answer);
        let work = Work::start(db, cache, tell);

        let vertical = gtk::Orientation::Vertical;
        let icon = |name: &str, tip: &str, action: &str| {
            gtk::Button::builder().icon_name(name).tooltip_text(tip).action_name(action).css_classes(["flat", "image-button"]).build()
        };
        let label = |class: &str| gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).css_classes([class]).build();

        // The bar on top.
        let (starts, ends) = (gtk::Box::builder().spacing(4).build(), gtk::Box::builder().spacing(4).build());
        starts.append(&icon("yaad-back-symbolic", "Back", "win.back"));
        starts.append(&icon("yaad-sidebar-symbolic", "Sidebar (F9)", "win.sidebar"));
        let cancel = gtk::Button::builder().label("Cancel").action_name("win.select").build();
        starts.append(&cancel);
        let all = gtk::Button::builder().label("Select All").action_name("win.select-all").build();
        ends.append(&all);
        ends.append(&icon("yaad-select-symbolic", "Select (Ctrl+S)", "win.select"));
        let size = gtk::Scale::with_range(gtk::Orientation::Horizontal, 110.0, 300.0, 1.0);
        size.set_value(settings.row);
        size.set_width_request(224);
        let size_box = gtk::Box::new(vertical, 12);
        let (sizes, order) = (gtk::Box::new(vertical, 12), gtk::Box::new(vertical, 12));
        sizes.append(&words("Photo Size", "name"));
        sizes.append(&size);
        order.append(&words("Sort By", "name"));
        size_box.append(&sizes);
        size_box.append(&order);
        let sorts = gtk::Box::builder().css_classes(["segments"]).homogeneous(true).build();
        let taken = gtk::ToggleButton::builder().label("Date Taken").active(!settings.by_added).build();
        let added = gtk::ToggleButton::builder().label("Date Added").active(settings.by_added).group(&taken).build();
        sorts.append(&taken);
        sorts.append(&added);
        order.append(&sorts);
        let show = gtk::Box::builder().spacing(12).build();
        let named = words("Show Highlights", "name");
        named.set_hexpand(true);
        named.set_valign(gtk::Align::Center);
        show.append(&named);
        let highlights = gtk::Switch::builder().active(settings.highlights).valign(gtk::Align::Center).tooltip_text("Cards above your photos: birthdays, faces to name and photos to check").build();
        crate::dialogs::named(&highlights, "Show Highlights");
        show.append(&highlights);
        order.append(&show);
        let sizing = gtk::MenuButton::builder()
            .icon_name("yaad-size-symbolic")
            .tooltip_text("View Options")
            .css_classes(["flat"])
            .popover(&gtk::Popover::builder().child(&size_box).has_arrow(false).css_classes(["size"]).build())
            .build();
        ends.append(&sizing);
        ends.append(&icon("system-search-symbolic", "Search (Ctrl+F)", "win.search"));
        let menu = gio::Menu::new();
        let main = gio::Menu::new();
        main.append(Some("Import Photos…"), Some("win.import"));
        main.append(Some("New Album…"), Some("win.new-album"));
        menu.append_section(None, &main);
        let more = gio::Menu::new();
        more.append(Some("Preferences"), Some("win.preferences"));
        more.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
        more.append(Some("Check for Updates…"), Some("win.updates"));
        menu.append_section(None, &more);
        let taara = gio::Menu::new();
        taara.append(Some("Donate to Taara"), Some("win.donate"));
        taara.append(Some("About Yaad"), Some("win.about"));
        menu.append_section(None, &taara);
        ends.append(
            &gtk::MenuButton::builder()
                .icon_name("open-menu-symbolic")
                .tooltip_text("Main Menu")
                .css_classes(["flat"])
                .primary(true)
                .popover(&gtk::PopoverMenu::builder().menu_model(&menu).has_arrow(false).build())
                .build(),
        );
        let groups = gtk::Box::builder().css_classes(["segments"]).valign(gtk::Align::Center).build();
        let (title, sub) = (label("name"), label("title-sub"));
        let titles = gtk::Box::builder().orientation(vertical).valign(gtk::Align::Center).build();
        titles.append(&title);
        titles.append(&sub);
        let middle = gtk::Stack::builder().hhomogeneous(false).build();
        middle.add_named(&groups, Some("groups"));
        middle.add_named(&titles, Some("title"));
        let header = adw::HeaderBar::builder().title_widget(&middle).build();
        header.pack_start(&starts);
        header.pack_end(&ends);

        // The page under it.
        let (big, big_sub) = (words("", "big"), words("", "sub"));
        let big_box = gtk::Box::builder().orientation(vertical).margin_start(16).margin_bottom(8).build();
        big_box.append(&big);
        big_box.append(&big_sub);
        let entry = gtk::Entry::builder()
            .placeholder_text("Search people, places, things or text")
            .primary_icon_name("system-search-symbolic")
            .css_classes(["search"])
            .hexpand(true)
            .build();
        crate::dialogs::named(&entry, "Search people, places, things or text");
        let find = gtk::Box::builder().orientation(vertical).spacing(16).margin_top(16).margin_bottom(16).build();
        find.append(&adw::Clamp::builder().maximum_size(480).margin_start(16).margin_end(16).child(&entry).build());
        let chips = gtk::Box::builder().orientation(vertical).build();
        find.append(&chips);

        let slot: Rc<RefCell<std::rc::Weak<Ui>>> = Rc::new(RefCell::new(std::rc::Weak::new()));
        let told_ui = slot.clone();
        let grid = Grid::new(thumbs.clone(), move |d| {
            if let Some(ui) = told_ui.borrow().upgrade() {
                ui.did(d);
            }
        });
        // It has no size of its own; it only knows how wide the page is.
        let ruler = gtk::DrawingArea::builder().can_target(false).build();
        let over = gtk::Overlay::builder().child(&grid.scroll).build();
        over.add_overlay(&ruler);
        let months = gtk::Box::builder()
            .orientation(vertical)
            .halign(gtk::Align::End)
            .margin_top(16)
            .margin_bottom(16)
            .margin_end(4)
            .css_classes(["months"])
            .build();
        over.add_overlay(&months);
        let scroller = |child: &gtk::Box| {
            gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(child).build()
        };
        let note = gtk::Box::builder().orientation(vertical).build();
        let others = gtk::Box::builder().orientation(vertical).build();
        let pages = gtk::Stack::builder().vexpand(true).build();
        pages.add_named(&over, Some("grid"));
        pages.add_named(&scroller(&note), Some("note"));
        pages.add_named(&scroller(&others), Some("library"));
        let places = crate::places::Places::new();
        pages.add_named(&places.view, Some("places"));
        let actions = gtk::Box::builder().spacing(8).valign(gtk::Align::End).css_classes(["actions"]).build();
        let with_actions = gtk::Overlay::builder().child(&pages).build();
        with_actions.add_overlay(&actions);

        let body = gtk::Box::builder().orientation(vertical).hexpand(true).build();
        let banner = adw::Banner::builder().button_label("Choose Folder…").build();
        body.append(&header);
        body.append(&banner);
        body.append(&big_box);
        body.append(&find);
        let above = gtk::Box::builder().orientation(vertical).build();
        body.append(&above);
        body.append(&with_actions);

        // The ways around: a sidebar, a rail or a bar at the bottom.
        let nav = gtk::Box::builder().orientation(vertical).margin_bottom(16).build();
        let side = gtk::Box::builder().orientation(vertical).css_classes(["side"]).build();
        let side_bar = adw::HeaderBar::builder()
            .title_widget(&gtk::Box::builder().build())
            .show_end_title_buttons(false)
            .build();
        let name = words("Yaad", "app-name");
        name.set_margin_start(12);
        side_bar.pack_start(&name);
        let alpha = words("Alpha", "alpha");
        alpha.set_wrap(false);
        alpha.set_valign(gtk::Align::Center);
        alpha.set_tooltip_text(Some("An early version: parts are missing, and there are bugs"));
        side_bar.pack_start(&alpha);
        side_bar.pack_end(&icon("yaad-add-symbolic", "Import Photos… (Ctrl+I)", "win.import"));
        side.append(&side_bar);
        let nav_scroll = scroller(&nav);
        nav_scroll.set_vexpand(true);
        side.append(&nav_scroll);
        let rail = gtk::Box::builder().orientation(vertical).spacing(8).width_request(80).css_classes(["rail"]).build();
        let row = gtk::Box::builder().build();
        row.append(&rail);
        row.append(&body);
        let split = adw::OverlaySplitView::builder()
            .sidebar(&side)
            .content(&row)
            .min_sidebar_width(280.0)
            .max_sidebar_width(280.0)
            .show_sidebar(settings.sidebar)
            .build();
        let orbit = gtk::Box::builder().homogeneous(true).valign(gtk::Align::End).css_classes(["orbit"]).build();
        let viewer = Viewer::new(thumbs.clone());
        let layers = gtk::Overlay::builder().child(&split).build();
        layers.add_overlay(&orbit);
        layers.add_overlay(&viewer.root);
        let story = crate::story::Story::new(thumbs.clone());
        layers.add_overlay(&story.root);
        // What an open photo covers is not there for the keyboard or a screen reader.
        let under = layers.child().expect("what is under the viewer");
        for over in [viewer.root.upcast_ref::<gtk::Widget>(), story.root.upcast_ref()] {
            over.connect_visible_notify(glib::clone!(#[weak] under, move |v| {
                under.set_can_focus(!v.is_visible());
                under.update_state(&[gtk::accessible::State::Hidden(v.is_visible())]);
            }));
        }
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&layers));
        let (width, height, maximized) = settings.window.unwrap_or_else(|| {
            // Not larger than a small laptop's screen, with its bars.
            let screen = gtk::gdk::Display::default().and_then(|d| d.monitors().item(0).and_downcast::<gtk::gdk::Monitor>());
            let (w, h) = screen.map_or((1280, 860), |m| (m.geometry().width() * 9 / 10, m.geometry().height() * 17 / 20));
            (w.min(1280), h.min(860), false)
        });
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Yaad")
            .icon_name(crate::APP_ID)
            .default_width(width)
            .default_height(height)
            .maximized(maximized)
            .width_request(360)
            .height_request(320)
            .content(&toasts)
            .build();

        let ui = Rc::new(Ui {
            window, toasts, split, nav, rail, orbit, header, starts, ends, middle, groups, title, sub, big, big_sub, big_box,
            find, entry, chips, places, pages, above, note, others, grid, months, actions, sizes, order, thumbs, viewer, story,
            lib: lib.into(),
            state: RefCell::default(),
            settings: settings.into(),
            work,
            page: Page::Photos.into(),
            trail: RefCell::default(),
            group: Group::All.into(),
            picked: RefCell::default(),
            marks: RefCell::default(),
            room: Room::Wide.into(),
            space: Space::Normal.into(),
            width: 0.into(),
            scanning: false.into(),
            trouble: RefCell::default(),
            unnamed: Cell::default(),
            banner,
            learning: RefCell::default(),
            learned: RefCell::default(),
            undo: glib::WeakRef::new(),
            sense,
            looks: RefCell::default(),
            fetch: Default::default(),
            fetching: RefCell::default(),
            importing: Cell::new(false),
            measuring: Cell::new(0),
            beside: Default::default(),
            memory: gio::MemoryMonitor::dup_default(),
            power: gio::PowerProfileMonitor::get_default(),
            redraw: false.into(),
            drawing: RefCell::default(),
            narrowed: Cell::default(),
            slow: Cell::default(),
            placed: RefCell::default(),
            exact: false.into(),
            fresh: false.into(),
            open: RefCell::default(),
        });
        slot.replace(Rc::downgrade(&ui));
        ui.viewer.attach(&ui);
        ui.actions();
        ui.group_buttons();
        ui.rooms();
        ui.save_strength();
        let me = Rc::downgrade(&ui);
        ui.window.connect_close_request(move |w| {
            if let Some(me) = me.upgrade() {
                let (width, height) = w.default_size();
                me.settings.borrow_mut().window = Some((width, height, w.is_maximized()));
                me.settings.borrow().save();
                me.lock();
            }
            glib::Propagation::Proceed
        });
        // To a screen with larger or smaller pixels.
        let me = Rc::downgrade(&ui);
        ui.window.connect_realize(move |w| {
            let me = me.clone();
            w.surface().inspect(|s| {
                s.connect_scale_notify(move |_| {
                    if let Some(me) = me.upgrade() {
                        me.grid.renew();
                        me.later();
                    }
                });
            });
        });

        let me = ui.clone();
        ruler.connect_resize(move |_, w, _| {
            if me.width.replace(w) != w {
                me.resized();
            }
        });
        let me = ui.clone();
        size.connect_value_changed(move |s| {
            me.settings.borrow_mut().row = s.value();
            me.later();
        });
        let me = ui.clone();
        added.connect_toggled(move |b| {
            me.settings.borrow_mut().by_added = b.is_active();
            me.set_group(Group::All);
        });
        let me = ui.clone();
        highlights.connect_active_notify(move |b| {
            me.settings.borrow_mut().highlights = b.is_active();
            me.later();
        });
        let me = ui.clone();
        sizing.connect_active_notify(move |b| {
            if !b.is_active() {
                me.settings.borrow().save();
            }
        });
        let me = ui.clone();
        ui.entry.connect_changed(move |e| {
            let any = !e.text().is_empty();
            e.set_secondary_icon_name(any.then_some("edit-clear-symbolic"));
            e.set_secondary_icon_tooltip_text(any.then_some("Clear"));
            me.exact.set(false);
            me.fresh.set(true);
            me.later();
        });
        ui.entry.connect_icon_release(|e, which| {
            if which == gtk::EntryIconPosition::Secondary {
                e.set_text("");
            }
        });
        let me = ui.clone();
        ui.entry.connect_activate(move |_| me.remember_search());
        let me = ui.clone();
        glib::spawn_future_local(async move {
            while let Ok(e) = told.recv().await {
                me.heard(e);
            }
        });
        let me = ui.clone();
        glib::spawn_future_local(async move {
            while let Ok(said) = answers.recv().await {
                if let crate::sense::Said::Like(photo, found) = said {
                    me.viewer.alike(photo, found);
                } else if me.sense.heard(said) {
                    me.later();
                }
            }
        });

        let me = Rc::downgrade(&ui);
        ui.banner.connect_button_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                crate::dialogs::choose_folder(&me, |_| {});
            }
        });
        ui.reload();
        ui.send_folder();
        ui.send_models();
        let old = ui.settings.borrow().way < crate::eyes::WAY;
        if old && crate::eyes::Eyes::of(&ui.settings.borrow()).is_some() {
            ui.work.group(true);
            ui.settings.borrow_mut().way = crate::eyes::WAY;
            ui.settings.borrow().save();
        }
        ui.empty_trash();
        Ok(ui)
    }

    // -------------------------------------------------------- what's new

    pub fn send_folder(&self) {
        let s = self.settings.borrow();
        self.trouble.borrow_mut().clear();
        self.work.folder(&s.folder, s.watch);
    }

    /// Tell the search what answers, and how close a photo must be.
    pub fn send_sense(&self) {
        let s = self.settings.borrow();
        self.sense.set(crate::get::chosen(&s, crate::sense::JOB).filter(|s| s.here()), s.close);
    }

    /// Tell the background which models are on.
    pub fn send_models(&self) {
        self.send_sense();
        let s = self.settings.borrow();
        let on = crate::dialogs::models(&s).into_iter().filter(|m| s.jobs.values().any(|j| *j == m.id)).collect();
        let sense = crate::get::chosen(&s, crate::sense::JOB).filter(|s| s.here());
        self.work.models(on, crate::eyes::Eyes::of(&s), sense, Limits { plugged: s.plugged, cool: s.cool, threads: s.threads() });
    }

    fn heard(self: &Rc<Self>, e: Event) {
        match e {
            Event::Changed => self.reload(),
            Event::Measuring(left) => {
                self.measuring.set(left);
                if *self.page.borrow() == Page::CleanUp {
                    self.later();
                }
            }
            Event::Scenes => {
                self.sense.photos();
                self.later();
            }
            Event::Scanning(on) => {
                self.scanning.set(on);
                if on {
                    self.trouble.borrow_mut().clear();
                } else {
                    self.grid.again();
                    crate::gentle::give_back();
                }
                self.later();
            }
            Event::Folder(e) => {
                eprintln!("yaad: {e}");
                self.trouble.replace(e);
                self.later();
            }
            Event::Unnamed(n) => {
                if self.unnamed.replace(n) != n && n > 0 {
                    self.say(&format!("{} left out: the file name can’t be read", photos(n)), None::<fn(&Rc<Ui>)>);
                }
            }
            Event::Learning { model, left } => {
                self.learns(if left > 0 { format!("{model}: {} to go", photos(left)) } else { String::new() });
            }
            Event::TooHot => self.learns("Waiting until the computer is cooler".into()),
            Event::Trouble { model, error } => {
                eprintln!("yaad: {model}: {error}");
                let short: String = error.lines().next().unwrap_or_default().chars().take(90).collect();
                self.say(&format!("{model} stopped: {short}"), None::<fn(&Rc<Ui>)>);
            }
        }
    }

    /// The person whose page this is may have become somebody else.
    fn nobody(self: &Rc<Self>) {
        let Page::Person(who) = *self.page.borrow() else { return };
        if self.state.borrow().person(who).is_none() {
            let to = self.trail.borrow_mut().pop().unwrap_or(Page::People);
            self.page.replace(to);
            self.fresh.set(true);
        }
    }

    /// These faces have another name now: so does the page that shows them.
    pub fn instead(self: &Rc<Self>, old: Option<Who>, new: Option<Who>) {
        if let Some((old, new)) = old.zip(new).filter(|(old, _)| *self.page.borrow() == Page::Person(*old)) {
            debug_assert!(old != new || self.state.borrow().person(new).is_some());
            self.page.replace(Page::Person(new));
        }
    }

    pub fn fetched(&self) {
        if let Some(f) = &*self.fetching.borrow() {
            f();
        }
    }

    fn learns(self: &Rc<Self>, now: String) {
        for f in self.learned.borrow().iter() {
            f(&now);
        }
        // The search says when it doesn't know all photos yet.
        let turn = self.learning.borrow().starts_with("Search") != now.starts_with("Search");
        self.learning.replace(now);
        if turn && *self.page.borrow() == Page::Search {
            self.later();
        }
        if *self.page.borrow() == Page::People {
            self.later();
        }
    }

    /// Read the library again and show it.
    pub fn reload(self: &Rc<Self>) {
        let start = std::time::Instant::now();
        let read = {
            let lib = self.lib.borrow();
            Read::all(&lib)
        };
        match read {
            Ok(all) => {
                let mut state = State::new(all, &self.settings.borrow());
                state.sense = self.sense.clone();
                // The library doesn't know of these.
                state.locked = std::mem::take(&mut self.state.borrow_mut().locked);
                self.state.replace(state);
                self.nobody();
                self.viewer.refresh();
                self.later();
                self.labels_soon();
            }
            Err(e) => self.say(&format!("The library can't be read: {e}"), None::<fn(&Rc<Ui>)>),
        }
        crate::times::say("reload", start);
    }

    /// Change albums or groups, then show them. False when it didn't work.
    pub fn change(self: &Rc<Self>, f: impl FnOnce(&mut Library) -> Result<(), yaad_library::Error>) -> bool {
        let read = {
            let mut lib = self.lib.borrow_mut();
            f(&mut lib).and_then(|()| Ok((lib.albums()?, lib.groups()?)))
        };
        self.changed(read, |s, (a, g)| (s.albums, s.groups) = (a, g))
    }

    fn love(self: &Rc<Self>, ids: &[i64], on: bool) -> bool {
        let ids = &self.state.borrow().whole(ids);
        let done = self.lib.borrow_mut().set_favourite(ids, on);
        self.changed(done, |s, ()| s.touch(ids, |p| p.favourite = on))
    }

    /// Into Yaad's Trash (with the time), or out of it.
    fn set_trashed(self: &Rc<Self>, ids: &[i64], when: Option<i64>) -> bool {
        let ids = &self.state.borrow().whole(ids);
        let done = self.lib.borrow_mut().set_trashed(ids, when);
        self.changed(done, |s, ()| s.touch(ids, |p| p.trashed = when))
    }

    /// The library is saved: show the same change here. If it isn't, show
    /// what the library says.
    fn changed<T>(self: &Rc<Self>, done: Result<T, yaad_library::Error>, f: impl FnOnce(&mut State, T)) -> bool {
        match done {
            Ok(t) => {
                let start = std::time::Instant::now();
                f(&mut self.state.borrow_mut(), t);
                self.viewer.refresh();
                self.later();
                self.labels_soon();
                crate::times::say("change", start);
                true
            }
            Err(e) => {
                self.say(&format!("That couldn't be saved: {e}"), None::<fn(&Rc<Ui>)>);
                self.reload();
                false
            }
        }
    }

    /// A short message, with a way back if there is one.
    pub fn say(self: &Rc<Self>, text: &str, undo: Option<impl Fn(&Rc<Ui>) + 'static>) {
        let toast = adw::Toast::builder().title(glib::markup_escape_text(text)).timeout(5).build();
        if let Some(undo) = undo {
            toast.set_button_label(Some("Undo"));
            let me = self.clone();
            toast.connect_button_clicked(move |_| undo(&me));
            // Messages wait for each other. Undo is always for the last thing
            // that was done.
            if let Some(old) = self.undo.upgrade() {
                old.dismiss();
            }
            self.undo.set(Some(&toast));
        }
        self.toasts.add_toast(toast);
    }

    /// A message that leads somewhere.
    pub fn tell(self: &Rc<Self>, text: &str, button: &str, seconds: u32, f: impl Fn(&Rc<Ui>) + 'static) {
        let toast = adw::Toast::builder().title(glib::markup_escape_text(text)).button_label(button).timeout(seconds).build();
        let me = self.clone();
        toast.connect_button_clicked(move |_| f(&me));
        self.toasts.add_toast(toast);
    }

    /// In the browser.
    pub fn open(&self, address: &str) {
        gtk::UriLauncher::new(address).launch(Some(&self.window), gio::Cancellable::NONE, |_| ());
    }

    // -------------------------------------------------------- doing things

    pub fn trash(self: &Rc<Self>, ids: Vec<i64>) {
        if ids.is_empty() {
            return;
        }
        let now = glib::DateTime::now_utc().map_or(0, |t| t.to_unix());
        if self.set_trashed(&ids, Some(now)) {
            self.say(
                &format!("{} moved to Trash", self.state.borrow().count(&ids)),
                Some(move |ui: &Rc<Ui>| {
                    ui.set_trashed(&ids, None);
                }),
            );
        }
    }

    /// Out of Trash, to where they were.
    pub fn restore(self: &Rc<Self>, ids: Vec<i64>) {
        let was: Vec<(i64, Option<i64>)> = {
            let state = self.state.borrow();
            ids.iter().filter_map(|i| Some((*i, state.get(*i)?.photo.trashed))).collect()
        };
        if !ids.is_empty() && self.set_trashed(&ids, None) {
            self.say(
                &format!("{} restored", self.state.borrow().count(&ids)),
                Some(move |ui: &Rc<Ui>| {
                    for (id, when) in &was {
                        ui.set_trashed(&[*id], *when);
                    }
                }),
            );
        }
    }

    /// Ask, then move the files of photos in Trash to the computer's own Trash.
    fn throw_away(self: &Rc<Self>, ids: Vec<i64>) {
        if ids.is_empty() {
            return;
        }
        let ask = adw::AlertDialog::builder()
            .heading(format!("Delete {}?", self.state.borrow().count(&ids)))
            .body("The files go to the computer’s own Trash. You can still get them back from there.")
            .build();
        ask.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
        ask.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        ask.set_close_response("cancel");
        let me = self.clone();
        ask.connect_response(Some("delete"), move |_, _| {
            me.select(false);
            let files = {
                let state = me.state.borrow();
                ids.iter().filter_map(|i| state.get(*i).cloned()).collect()
            };
            me.to_system_trash(files, true);
        });
        ask.present(Some(&self.window));
    }

    /// All together, and one message at the end.
    fn to_system_trash(self: &Rc<Self>, gone: Vec<Rc<Item>>, tell: bool) {
        if gone.is_empty() {
            return;
        }
        let me = self.clone();
        glib::spawn_future_local(async move {
            let (mut done, mut kept) = (Vec::new(), Vec::new());
            let all = counted(&gone);
            for item in gone {
                let mut whole = true;
                for i in std::iter::once(&item).chain(&item.others) {
                    let path = &i.key.0;
                    match gio::File::for_path(path).trash_future(glib::Priority::LOW).await {
                        Ok(()) => done.push((i.id(), path.clone())),
                        Err(e) => {
                            eprintln!("yaad: {path}: {e}");
                            whole = false;
                        }
                    }
                }
                if !whole {
                    kept.push(item);
                }
            }
            let saved = {
                let (ids, paths): (Vec<i64>, Vec<String>) = done.into_iter().unzip();
                let mut lib = me.lib.borrow_mut();
                lib.set_trashed(&ids, None).and_then(|()| lib.gone(&paths))
            };
            me.reload();
            match saved {
                Err(e) => me.say(&format!("That couldn't be saved: {e}"), None::<fn(&Rc<Ui>)>),
                Ok(()) if !kept.is_empty() && tell => {
                    me.say(&format!("{} couldn’t be moved to the computer’s Trash", counted(&kept)), None::<fn(&Rc<Ui>)>);
                }
                Ok(()) if tell => me.say(&format!("{all} deleted"), None::<fn(&Rc<Ui>)>),
                Ok(()) => {}
            }
        });
    }

    pub fn favourite(self: &Rc<Self>, id: i64) {
        let on = self.state.borrow().get(id).is_some_and(|i| i.photo.favourite);
        self.love(&[id], !on);
    }

    pub fn copy(self: &Rc<Self>, text: &str) {
        self.window.clipboard().set_text(text);
        self.say("Text copied", None::<fn(&Rc<Ui>)>);
    }

    /// Photos that were in Trash for 30 days go to the computer's own Trash,
    /// where they can still be found.
    fn empty_trash(self: &Rc<Self>) {
        let old = glib::DateTime::now_utc().map_or(0, |t| t.to_unix()) - 30 * 24 * 3600;
        let due = self
            .state
            .borrow()
            .items
            .iter()
            .filter(|i| i.photo.trashed.is_some_and(|t| t < old))
            .cloned()
            .collect();
        self.to_system_trash(due, false);
    }

    fn did(self: &Rc<Self>, d: Did) {
        match d {
            Did::Photo(id) => {
                if let Some(p) = self.picked.borrow_mut().as_mut() {
                    if !p.remove(&id) {
                        p.insert(id);
                    }
                } else {
                    self.remember_search();
                    let list = self.shown().iter().map(|i| i.id()).collect();
                    return self.viewer.open(id, list);
                }
                self.show_picked();
            }
            Did::Cover(Goal::Photo(id)) => {
                let list = self.with_text().iter().map(|i| i.id()).collect();
                self.viewer.open(id, list);
            }
            Did::Cover(Goal::Thing(t)) => self.go(Page::Thing(t)),
            Did::Cover(Goal::Locked(a)) => self.go(Page::Locked(Some(a))),
            Did::Cover(Goal::Album(a)) => self.go(Page::Album(a)),
            Did::Cover(Goal::Person(who)) => self.go(Page::Person(who)),
            Did::Cover(Goal::Memory(id)) => self.go(Page::Memory(id)),
            Did::Cover(Goal::People) => self.go(Page::People),
            Did::Cover(Goal::Play(id)) | Did::Edit(Goal::Play(id)) => {
                let tale = self.state.borrow().memory(&id);
                if let Some(t) = tale {
                    self.story.play(self, &t.title, &t.sub, t.items);
                }
            }
            Did::Cover(Goal::Birthday(p)) | Did::Edit(Goal::Birthday(p)) => crate::people::ask_birthday(self, p),
            Did::Cover(Goal::CleanUp) => self.go(Page::CleanUp),
            Did::Mark(id, go) => self.mark(id, go),
            Did::Cover(Goal::Folder(f)) => {
                let Page::Folder(mut at) = self.page.borrow().clone() else { return };
                at.push(f);
                self.go(Page::Folder(at));
            }
            Did::Cover(Goal::Year(y)) => {
                self.set_group(Group::Months);
                let me = self.clone();
                glib::idle_add_local_once(move || me.grid.jump(y, None));
            }
            Did::Cover(Goal::Month(y, m)) => {
                // Months have headings only in the order of the days they were taken.
                let taken = self.order.first_child().and_then(|l| l.next_sibling()).and_then(|b| b.first_child()).and_downcast::<gtk::ToggleButton>();
                if let Some(b) = taken {
                    b.set_active(true);
                }
                self.set_group(Group::All);
                let me = self.clone();
                // After the photos are back in the list.
                glib::idle_add_local_once(move || me.grid.jump(y, Some(m)));
            }
            Did::Leave(way) => {
                let back = way == gtk::DirectionType::TabBackward;
                let stops: [&gtk::Widget; 4] = if back {
                    [self.above.upcast_ref(), self.find.upcast_ref(), self.big_box.upcast_ref(), self.header.upcast_ref()]
                } else {
                    [self.actions.upcast_ref(), self.months.upcast_ref(), self.orbit.upcast_ref(), if self.rail.is_mapped() { self.rail.upcast_ref() } else { self.nav.upcast_ref() }]
                };
                stops.iter().any(|w| w.is_mapped() && w.child_focus(way));
            }
            Did::Edit(Goal::Album(id)) => crate::dialogs::album(self, Some(id), Vec::new()),
            Did::Edit(Goal::Person(who)) => {
                let faces = self.state.borrow().person(who).map(|p| p.faces.clone()).unwrap_or_default();
                crate::people::ask_who(self, faces);
            }
            Did::Edit(_) => {}
            Did::Answer(ask, said) => crate::people::answer(self, ask, said),
            Did::Share => {
                let ids: Vec<i64> = self.shown().iter().map(|i| i.id()).collect();
                crate::share::ask(self, &ids);
            }
            Did::EditGroup(name) => crate::dialogs::group_name(self, Some(name)),
        }
    }

    pub fn remove_group(self: &Rc<Self>, name: String) {
        let inside: Vec<_> = self.state.borrow().albums.iter().filter(|a| a.group == name).cloned().collect();
        if self.change(|l| l.remove_group(&name)) {
            self.say(
                "Group deleted. The albums stay.",
                Some(move |ui: &Rc<Ui>| {
                    ui.change(|l| {
                        l.add_group(&name)?;
                        inside.iter().try_for_each(|a| l.edit_album(a.id, &a.name, &name))
                    });
                }),
            );
        }
    }

    pub fn remove_album(self: &Rc<Self>, id: i64) {
        let Some(album) = self.state.borrow().album(id).cloned() else { return };
        self.back();
        if self.change(|l| l.remove_album(id)) {
            self.say(
                "Album deleted. The photos stay.",
                Some(move |ui: &Rc<Ui>| {
                    ui.change(|l| {
                        let id = l.add_album(&album.name, album.query.as_deref())?;
                        l.edit_album(id, &album.name, &album.group)?;
                        l.album_put(id, &album.photos.iter().copied().collect::<Vec<_>>(), true)
                    });
                }),
            );
        }
    }

    /// Put photos in an album, or take them out.
    pub fn to_album(self: &Rc<Self>, album: i64, ids: Vec<i64>, inside: bool) {
        let (name, ids) = {
            let state = self.state.borrow();
            let Some(a) = state.album(album) else { return };
            let there = |i: &i64| state.whole(&[*i]).iter().any(|i| a.photos.contains(i));
            let ids: Vec<i64> = ids.into_iter().filter(|i| there(i) != inside).collect();
            (a.name.clone(), ids)
        };
        self.select(false);
        let n = self.state.borrow().count(&ids);
        let ids = self.state.borrow().whole(&ids);
        if self.change(|l| l.album_put(album, &ids, inside)) {
            let how = if inside { "added to" } else { "removed from" };
            self.say(
                &format!("{n} {how} {name}"),
                Some(move |ui: &Rc<Ui>| {
                    ui.change(|l| l.album_put(album, &ids, !inside));
                }),
            );
        }
    }

    // -------------------------------------------------------- moving around

    pub fn go(self: &Rc<Self>, page: Page) {
        self.viewer.close();
        self.select(false);
        let old = self.page.replace(page.clone());
        if old == page {
            return;
        }
        let mut trail = self.trail.borrow_mut();
        match &page {
            Page::Thing(_) | Page::Person(_) | Page::Place(_) | Page::Memory(_) => trail.push(old),
            Page::Folder(at) if !at.is_empty() => {
                trail.clear();
                if self.room.get() == Room::Phone {
                    trail.push(Page::Library);
                }
                trail.extend((0..at.len()).map(|n| Page::Folder(at[..n].to_vec())));
            }
            Page::Album(_) if old == Page::Albums => trail.push(old),
            Page::Locked(Some(_)) => trail.push(old),
            // On a phone, these are inside Library.
            _ if self.room.get() == Room::Phone && !root(&page) => {
                trail.clear();
                trail.push(Page::Library);
            }
            _ => trail.clear(),
        }
        drop(trail);
        if self.split.is_collapsed() {
            self.split.set_show_sidebar(false);
        }
        self.fresh.set(true);
        if page == Page::Search {
            self.entry.set_text("");
        }
        if page == Page::CleanUp {
            self.work.measure();
            // Whoever came here with Enter may press it once more: the
            // keyboard must not be at the button that throws them all away.
            self.grid.scroll.grab_focus();
        }
        self.draw();
        if page == Page::Search {
            self.entry.grab_focus();
            self.sense.ready();
        }
    }

    pub fn search(self: &Rc<Self>, text: &str) {
        self.go(Page::Search);
        self.entry.set_text(text);
        self.entry.set_position(-1);
    }

    fn back(self: &Rc<Self>) {
        let to = self.trail.borrow_mut().pop().unwrap_or(Page::Photos);
        self.select(false);
        self.page.replace(to);
        self.fresh.set(true);
        self.draw();
    }

    fn set_group(self: &Rc<Self>, g: Group) {
        self.group.set(g);
        self.fresh.set(true);
        self.draw();
    }

    fn remember_search(&self) {
        let text = self.entry.text().trim().to_owned();
        if *self.page.borrow() == Page::Search && !text.is_empty() {
            let mut s = self.settings.borrow_mut();
            s.recent.retain(|r| !r.eq_ignore_ascii_case(&text));
            s.recent.insert(0, text);
            s.recent.truncate(6);
            s.save();
        }
    }

    pub fn select(self: &Rc<Self>, on: bool) {
        if self.picked.borrow().is_some() != on {
            self.picked.replace(on.then(BTreeSet::new));
            self.bar();
            self.show_picked();
        }
    }

    fn picks(&self) -> Vec<i64> {
        self.picked.borrow().iter().flatten().copied().collect()
    }

    /// Messages come up above what is at the bottom, not over it.
    fn lift(&self) {
        if self.room.get() == Room::Phone || self.actions.is_visible() {
            self.window.add_css_class("above-bar");
        } else {
            self.window.remove_css_class("above-bar");
        }
    }

    fn show_picked(&self) {
        let picked = self.picked.borrow().clone();
        let clean = *self.page.borrow() == Page::CleanUp && self.actions.first_child().is_some();
        self.actions.set_visible(picked.is_some() || clean);
        self.lift();
        // Both have their place at the bottom.
        self.orbit.set_visible(self.room.get() == Room::Phone && picked.is_none() && !clean);
        if let Some(p) = &picked {
            self.title.set_text(&format!("{} Selected", p.len()));
            let mut child = self.actions.first_child();
            while let Some(c) = child {
                c.set_sensitive(!p.is_empty());
                child = c.next_sibling();
            }
        }
        self.grid.pick(picked);
    }

    fn actions(self: &Rc<Self>) {
        // A dialog opened from the menu gives the focus back to the menu, which
        // is closed by then, and no key would work.
        let me = Rc::downgrade(self);
        self.window.connect_visible_dialog_notify(move |w| {
            if let (None, Some(me)) = (w.visible_dialog(), me.upgrade()) {
                glib::idle_add_local_once(move || {
                    if !me.viewer.take_keys() {
                        GtkWindowExt::set_focus(&me.window, gtk::Widget::NONE);
                    }
                });
            }
        });
        let act = |name: &str, keys: &[&str], f: fn(&Rc<Ui>)| {
            let a = gio::SimpleAction::new(name, None);
            let me = self.clone();
            let (quit, all) = (name == "quit", name == "select-all");
            a.connect_activate(move |_, _| {
                // The words in a field, when that is where the person is.
                let field = gtk::prelude::GtkWindowExt::focus(&me.window).and_downcast::<gtk::Text>();
                if let Some(field) = field.filter(|_| all) {
                    return field.select_region(0, -1);
                }
                // Not behind the back of an open dialog.
                if quit || me.window.visible_dialog().is_none() {
                    f(&me);
                }
            });
            self.window.add_action(&a);
            if let Some(app) = self.window.application() {
                app.set_accels_for_action(&format!("win.{name}"), keys);
            }
        };
        act("search", &["<Ctrl>f"], |ui| {
            let on = *ui.page.borrow() == Page::Search;
            let typing = GtkWindowExt::focus(&ui.window).is_some_and(|f| f.is_ancestor(&ui.entry));
            // Back to the field first, if the keyboard is somewhere else.
            if on && !typing && !ui.viewer.root.is_visible() && ui.picked.borrow().is_none() {
                ui.entry.grab_focus();
            } else {
                ui.go(if on { Page::Photos } else { Page::Search });
            }
        });
        act("back", &["<Alt>Left"], |ui| {
            if !ui.trail.borrow().is_empty() {
                ui.back();
            }
        });
        act("sidebar", &["F9"], |ui| {
            let on = !ui.split.shows_sidebar();
            ui.split.set_show_sidebar(on);
            if !ui.split.is_collapsed() {
                ui.settings.borrow_mut().sidebar = on;
                ui.settings.borrow().save();
            }
        });
        act("select", &["<Ctrl>s"], |ui| {
            // There it means what it means everywhere: save.
            if ui.viewer.root.is_visible() {
                return ui.viewer.save();
            }
            let on = ui.picked.borrow().is_none();
            if on && !ui.can_select() {
                ui.go(Page::Photos);
                ui.set_group(Group::All);
            }
            ui.select(on && ui.can_select());
        });
        act("select-all", &["<Ctrl>a"], |ui| {
            if ui.picked.borrow().is_none() && ui.can_select() && !ui.viewer.root.is_visible() {
                ui.select(true);
            }
            if ui.picked.borrow().is_some() {
                let all = ui.shown().iter().map(|i| i.id()).collect();
                ui.picked.replace(Some(all));
                ui.show_picked();
            }
        });
        act("import", &["<Ctrl>i"], crate::import::ask);
        act("new-album", &["<Ctrl>n"], |ui| crate::dialogs::album(ui, None, Vec::new()));
        act("zoom-in", &["<Ctrl>plus", "<Ctrl>equal", "<Ctrl>KP_Add"], |ui| ui.viewer.zoom_by(0.5));
        act("zoom-out", &["<Ctrl>minus", "<Ctrl>KP_Subtract"], |ui| ui.viewer.zoom_by(-0.5));
        act("preferences", &["<Ctrl>comma"], crate::dialogs::preferences);
        act("shortcuts", &["<Ctrl>question", "F1"], crate::dialogs::shortcuts);
        act("updates", &[], crate::updates::check);
        act("donate", &[], |ui| ui.open(crate::dialogs::DONATE));
        act("about", &[], crate::dialogs::about);
        act("quit", &["<Ctrl>q"], |ui| ui.window.close());

        let keys = gtk::EventControllerKey::new();
        let me = self.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            use gtk::gdk::Key;
            let picking = me.picked.borrow().is_some();
            match key {
                Key::Escape if picking => me.select(false),
                Key::Delete if picking => {
                    let ids = me.picks();
                    let locked = matches!(*me.page.borrow(), Page::Locked(_));
                    if locked {
                        crate::locked::delete(&me, ids);
                    } else if *me.page.borrow() == Page::Trash {
                        me.throw_away(ids);
                    } else {
                        me.select(false);
                        me.trash(ids);
                    }
                }
                Key::Escape if *me.page.borrow() == Page::Search => me.go(Page::Photos),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.window.add_controller(keys);
    }

    /// Asks for less when nobody looks, and when the system has little to give.
    fn save_strength(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.window.connect_suspended_notify(move |w| {
            if let Some(me) = me.upgrade() {
                me.grid.hide(w.is_suspended());
            }
        });
        let me = Rc::downgrade(self);
        self.memory.connect_low_memory_warning(move |_, _| {
            if let Some(me) = me.upgrade() {
                me.thumbs.forget();
            }
        });
        let me = Rc::downgrade(self);
        self.power.connect_power_saver_enabled_notify(move |p| {
            if let Some(me) = me.upgrade() {
                me.work.rest(p.is_power_saver_enabled());
            }
        });
        self.work.rest(self.power.is_power_saver_enabled());
    }

    fn rooms(self: &Rc<Self>) {
        // Where more than one fits, the last one counts.
        for (when, room, space) in [
            ("min-width: 1500px", Room::Wide, Space::Large),
            ("max-width: 900px", Room::Tablet, Space::Normal),
            ("max-width: 599px", Room::Phone, Space::Normal),
            ("max-height: 520px and min-width: 901px", Room::Wide, Space::Low),
            ("max-height: 520px and min-width: 600px and max-width: 900px", Room::Tablet, Space::Low),
        ] {
            let bp = adw::Breakpoint::new(adw::BreakpointCondition::parse(when).expect("a condition from this list"));
            let me = self.clone();
            bp.connect_apply(move |_| {
                me.space.set(space);
                me.set_room(room);
            });
            let me = self.clone();
            bp.connect_unapply(move |_| {
                me.space.set(Space::Normal);
                me.set_room(Room::Wide);
            });
            self.window.add_breakpoint(bp);
        }
        self.set_room(Room::Wide);
    }

    fn set_room(self: &Rc<Self>, room: Room) {
        self.room.set(room);
        let wide = room == Room::Wide;
        self.split.set_collapsed(!wide);
        self.split.set_show_sidebar(wide && self.settings.borrow().sidebar);
        self.rail.set_visible(room == Room::Tablet);
        self.orbit.set_visible(room == Room::Phone);
        let low = self.space.get() == Space::Low;
        for (class, on) in [("phone", room == Room::Phone), ("low", low)] {
            if on {
                self.window.add_css_class(class);
            } else {
                self.window.remove_css_class(class);
            }
        }
        self.lift();
        self.viewer.set_phone(room == Room::Phone);
        self.viewer.set_space(self.space.get());
        // There is no room for more, and phones have no use for it.
        self.header.set_decoration_layout((room == Room::Phone).then_some(":close"));
        if !(room == Room::Phone) && *self.page.borrow() == Page::Library {
            self.page.replace(Page::Photos);
        }
        self.later();
    }

    // -------------------------------------------------------- drawing

    /// Draw soon, and once, however many reasons there are.
    pub fn later(self: &Rc<Self>) {
        if !self.redraw.replace(true) {
            let me = self.clone();
            glib::idle_add_local_once(move || {
                if me.redraw.get() {
                    me.draw();
                }
            });
        }
    }

    /// The page has a new width. Only what it shows moves, and if that takes
    /// long, it waits until the window holds still.
    fn resized(self: &Rc<Self>) {
        let first = !self.narrowed.replace(true);
        if self.redraw.get() {
            return;
        }
        let me = self.clone();
        let place = move || {
            if me.narrowed.replace(false) && !me.redraw.get() {
                let start = std::time::Instant::now();
                me.content();
                me.show_picked();
                me.slow.set(start.elapsed());
                crate::times::say("resize", start);
            }
        };
        if self.slow.get().as_millis() < 15 {
            if first {
                glib::idle_add_local_once(place);
            }
        } else {
            let me = self.clone();
            let width = self.width.get();
            glib::timeout_add_local_once(std::time::Duration::from_millis(120), move || {
                if me.width.get() == width {
                    place();
                }
            });
        }
    }

    fn can_select(&self) -> bool {
        let page = self.page.borrow();
        let grid = match *page {
            Page::Photos => self.group.get() == Group::All,
            Page::Search | Page::Videos | Page::Favourites | Page::Trash | Page::Album(_) | Page::Thing(_) | Page::Person(_) | Page::Place(_) | Page::Memory(_) | Page::Folder(_) | Page::Locked(_) => true,
            _ => false,
        };
        grid && !self.shown().is_empty()
    }

    /// The photos on this page.
    fn shown(&self) -> Rc<Vec<Rc<Item>>> {
        match self.drawing.borrow().as_ref() {
            Some(d) => d.shown.get_or_init(|| self.found()).clone(),
            None => self.found(),
        }
    }

    fn found(&self) -> Rc<Vec<Rc<Item>>> {
        let page = self.page.borrow();
        if *page == Page::Search {
            let found = self.state.borrow().find(&self.asked());
            self.looks.replace(found.iter().filter(|f| f.0.rank == 1).map(|f| f.1.id()).collect());
            return Rc::new(found.into_iter().map(|f| f.1).collect());
        }
        let mut all = self.state.borrow().on(&page, "");
        // Years and months are of the day a photo was taken.
        if *page == Page::Photos && self.group.get() == Group::All && self.settings.borrow().by_added {
            all.sort_by_key(|i| std::cmp::Reverse(i.photo.added));
        }
        Rc::new(all)
    }

    /// The search, with its slips put right.
    fn asked(&self) -> String {
        let text = self.entry.text();
        if self.exact.get() || !self.settings.borrow().fuzzy {
            return text.into();
        }
        if let Some(d) = self.drawing.borrow().as_ref() {
            return d.asked.get_or_init(|| self.mended(&text)).clone();
        }
        self.mended(&text)
    }

    fn mended(&self, text: &str) -> String {
        let state = self.state.borrow();
        yaad_query::mend(text, &state.names, &state.words, |w| self.sense.knows(w))
    }

    fn with_text(&self) -> Vec<Rc<Item>> {
        self.state.borrow().live().filter(|i| !i.text.is_empty()).cloned().collect()
    }

    fn draw(self: &Rc<Self>) {
        let start = std::time::Instant::now();
        self.redraw.set(false);
        self.narrowed.set(false);
        // An album can go away under the page that shows it.
        let gone = matches!(*self.page.borrow(), Page::Album(a) if self.state.borrow().album(a).is_none());
        if gone {
            self.page.replace(Page::Photos);
            self.trail.borrow_mut().clear();
        }
        // So can one inside the locked album.
        if matches!(&*self.page.borrow(), Page::Locked(Some(a)) if !self.state.borrow().locked.iter().any(|l| l.1.as_ref() == Some(a))) {
            self.trail.borrow_mut().pop();
            self.page.replace(Page::Locked(None));
        }
        if !matches!(*self.page.borrow(), Page::Locked(_)) {
            self.lock();
        }
        // Several parts ask for the same: find it once.
        self.drawing.replace(Some(Asked::default()));
        self.navigation();
        self.place_groups();
        self.bar();
        self.finder();
        self.above();
        self.content();
        self.show_picked();
        self.drawing.replace(None);
        crate::times::say("draw", start);
    }

    /// Years, Months and All are in the bar, or under the page's name on phones.
    /// Not while the window changes its size: it would keep the old height.
    fn place_groups(&self) {
        let phone = self.room.get() == Room::Phone;
        let below = self.groups.parent().as_ref() == Some(self.big_box.upcast_ref());
        if phone && !below {
            self.middle.remove(&self.groups);
            self.groups.set_halign(gtk::Align::Start);
            self.groups.set_margin_top(12);
            self.big_box.append(&self.groups);
        } else if !phone && below {
            self.big_box.remove(&self.groups);
            self.groups.set_halign(gtk::Align::Center);
            self.groups.set_margin_top(0);
            self.middle.add_named(&self.groups, Some("groups"));
        }
    }

    /// The bar on top.
    fn bar(&self) {
        let page = self.page.borrow().clone();
        let picking = self.picked.borrow().is_some();
        let phone = self.room.get() == Room::Phone;
        let (title, sub) = self.titles(&page);
        let groups = page == Page::Photos && !picking;
        self.groups.set_visible(groups);
        self.middle.set_visible_child_name(if groups && !phone { "groups" } else { "title" });
        self.middle.set_visible(picking || !phone);
        self.title.set_text(&title);
        self.sub.set_text(&sub);
        self.sub.set_visible(!picking && !sub.is_empty());
        self.big.set_text(&title);
        self.big_sub.set_text(&sub);
        self.big_sub.set_visible(!sub.is_empty());
        self.big_box.set_visible(phone && !picking && !matches!(page, Page::Album(_) | Page::Thing(_) | Page::Person(_) | Page::Place(_) | Page::Memory(_)));
        self.window.set_title(Some(&format!("{title} – Yaad")));
        let kids = |b: &gtk::Box| {
            let mut all = Vec::new();
            let mut child = b.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                all.push(c);
            }
            all
        };
        let deep = !self.trail.borrow().is_empty();
        let starts = kids(&self.starts);
        starts[0].set_visible(deep && !picking);
        starts[1].set_visible(!deep && !picking && self.room.get() == Room::Wide);
        starts[2].set_visible(picking);
        let ends = kids(&self.ends);
        ends[0].set_visible(picking);
        ends[1].set_visible(!picking && self.can_select());
        ends[2].set_visible(!picking && self.can_select() && (!phone || page == Page::Photos));
        self.sizes.set_visible(!phone);
        self.order.set_visible(page == Page::Photos);
        ends[3].set_visible(!picking && !phone);
        ends[4].set_visible(!picking);
        if page == Page::Search {
            ends[3].add_css_class("on");
        } else {
            ends[3].remove_css_class("on");
        }
        self.header.set_show_title(true);
        // An empty page says it itself.
        let folder = self.settings.borrow().folder.clone();
        self.banner.set_title(&glib::markup_escape_text(&if folder.is_dir() {
            format!("Yaad can’t read all of {}", crate::dialogs::short(&folder))
        } else {
            format!("Photo folder not found: {}", crate::dialogs::short(&folder))
        }));
        let known = !self.state.borrow().items.is_empty();
        self.banner.set_revealed(known && !self.scanning.get() && !self.trouble.borrow().is_empty());
    }

    fn titles(&self, page: &Page) -> (String, String) {
        let n = || counted(self.shown().iter());
        let state = self.state.borrow();
        match page {
            Page::Photos => ("Photos".into(), n()),
            Page::Search => ("Search".into(), if self.entry.text().is_empty() { String::new() } else { n() }),
            Page::Videos if self.shown().is_empty() => ("Videos".into(), "0 videos".into()),
            Page::Videos => ("Videos".into(), n()),
            Page::Favourites => ("Favourites".into(), n()),
            Page::Things => ("Things and Text".into(), String::new()),
            Page::Folder(at) => {
                let below = state.below(at);
                (at.last().map_or("Folders", |f| f).to_owned(), counted(below.iter().flat_map(|b| &b.1).chain(self.shown().iter())))
            }
            Page::Albums => {
                let n = state.albums.len();
                ("Albums".into(), format!("{n} {}", if n == 1 { "album" } else { "albums" }))
            }
            Page::People => {
                let n = crate::people::covers(&state).len();
                let learning = self.learning.borrow();
                // Without anybody, the page itself says it.
                ("People".into(), match (n, learning.strip_prefix("People: ")) {
                    (0, _) => String::new(),
                    (_, Some(left)) => format!("Looking for people: {left}"),
                    (1, None) => "1 person".into(),
                    (n, None) => format!("{n} people"),
                })
            }
            Page::Person(who) => {
                let name = state.person(*who).map(|p| p.name.clone()).filter(|n| !n.is_empty());
                (name.unwrap_or_else(|| "No Name Yet".into()), n())
            }
            Page::Thing(t) => (t.clone(), n()),
            Page::Places => {
                let n = crate::places::count(&state);
                ("Places".into(), if n == 0 { String::new() } else { format!("{n} {}", if n == 1 { "place" } else { "places" }) })
            }
            Page::Place(at) => (crate::places::title(at), n()),
            Page::CleanUp => ("Clean Up".into(), match self.measuring.get() {
                0 => String::new(),
                n => format!("Looking for blurry photos, {n} left"),
            }),
            Page::Memories => {
                let n = state.memories().len();
                ("Memories".into(), if n == 0 { String::new() } else { format!("{n} {}", if n == 1 { "memory" } else { "memories" }) })
            }
            Page::Memory(id) => (state.memory(id).map(|t| t.title).unwrap_or_default(), n()),
            Page::Album(a) => (state.album(*a).map(|a| a.name.clone()).unwrap_or_default(), n()),
            Page::Trash => ("Trash".into(), n()),
            Page::Locked(None) => ("Locked Album".into(), if crate::locked::is_open() { n() } else { String::new() }),
            Page::Locked(Some(a)) => (a.clone(), n()),
            Page::Library => ("Library".into(), String::new()),
        }
    }

    fn has_labels(&self) -> bool {
        self.state.borrow().live().any(|i| !i.things.is_empty() || !i.text.is_empty())
    }

    fn places(&self) -> Vec<(&'static str, Vec<Place>)> {
        let s = self.state.borrow();
        let live = s.live().count();
        let videos = s.live().filter(|i| i.is_video()).count();
        let loved = s.live().filter(|i| i.photo.favourite).count();
        let (memories, clean) = (self.settings.borrow().memories, self.settings.borrow().clean);
        let mut all = vec![(
            "Library",
            vec![
                ("Photos".to_owned(), "yaad-photos-symbolic", Page::Photos, live),
                ("Videos".to_owned(), "yaad-video-symbolic", Page::Videos, videos),
                ("Favourites".to_owned(), "yaad-heart-symbolic", Page::Favourites, loved),
                ("Folders".to_owned(), "yaad-album-symbolic", Page::Folder(Vec::new()), 0),
            ],
        )];
        if memories {
            all[0].1.insert(2, ("Memories".to_owned(), "yaad-memories-symbolic", Page::Memories, s.memories().len()));
        }
        let mut explore = vec![("People".to_owned(), "yaad-people-symbolic", Page::People, crate::people::covers(&s).len())];
        if self.settings.borrow().places {
            explore.push(("Places".to_owned(), "yaad-place-symbolic", Page::Places, crate::places::count(&s)));
        }
        // Only there when a model has said something.
        if self.has_labels() {
            explore.push(("Things and Text".to_owned(), "yaad-text-symbolic", Page::Things, 0));
        }
        all.push(("Explore", explore));
        all.push(("Albums", vec![("All Albums".to_owned(), "yaad-library-symbolic", Page::Albums, s.albums.len())]));
        let mut tidy = vec![("Locked Album".to_owned(), "yaad-lock-symbolic", Page::Locked(None), 0), ("Trash".to_owned(), "yaad-trash-symbolic", Page::Trash, s.items.len() - live)];
        if clean {
            tidy.insert(1, ("Clean Up".to_owned(), "yaad-stack-symbolic", Page::CleanUp, self.scraps(&s).len()));
        }
        all.push(("Tidy", tidy));
        all
    }

    fn navigation(self: &Rc<Self>) {
        let page = self.page.borrow().clone();
        let places = self.places();
        clear(&self.nav);
        for (head, items) in &places {
            let title = words(head, "kind");
            title.set_margin_top(16);
            title.set_margin_start(24);
            title.set_margin_bottom(4);
            if *head == "Albums" {
                title.set_hexpand(true);
                title.set_valign(gtk::Align::End);
                let b = gtk::Box::builder().margin_end(16).build();
                b.append(&title);
                let add = gtk::Button::builder()
                    .icon_name("yaad-add-symbolic")
                    .tooltip_text("New Album (Ctrl+N)")
                    .action_name("win.new-album")
                    .valign(gtk::Align::End)
                    .css_classes(["flat", "image-button", "small"])
                    .build();
                b.append(&add);
                self.nav.append(&b);
            } else {
                self.nav.append(&title);
            }
            let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["nav"]).build();
            for (name, icon, to, count) in items {
                let row = self.place_row(name, icon, *count, false);
                list.append(&row);
                let inside = matches!((to, &page), (Page::Folder(_), Page::Folder(_)) | (Page::Locked(_), Page::Locked(_)));
                if *to == page || inside {
                    here(&row);
                }
            }
            let mut to: Vec<Result<Page, String>> = items.iter().map(|i| Ok(i.2.clone())).collect();
            if *head == "Albums" {
                self.album_rows(&list, &mut to, &page);
            }
            let me = self.clone();
            list.connect_row_activated(move |_, r| match to[r.index() as usize].clone() {
                Ok(page) => me.go(page),
                Err(group) => {
                    let mut open = me.open.borrow_mut();
                    if !open.remove(&group) {
                        open.insert(group);
                    }
                    drop(open);
                    me.later();
                }
            });
            self.nav.append(&list);
        }
        if self.room.get() == Room::Phone {
            clear(&self.others);
            for (head, items) in places {
                let items: Vec<_> = items.into_iter().filter(|i| !matches!(i.2, Page::Photos | Page::Memories)).collect();
                let title = words(if head == "Library" { "Explore" } else { head }, "kind");
                if head != "Explore" {
                    title.set_margin_start(32);
                    title.set_margin_top(16);
                    title.set_margin_bottom(8);
                    self.others.append(&title);
                }
                let list = card();
                list.set_margin_start(16);
                list.set_margin_end(16);
                list.set_margin_bottom(8);
                for (name, icon, _, count) in &items {
                    list.append(&self.place_row(name, icon, *count, true));
                }
                let me = self.clone();
                list.connect_row_activated(move |_, r| me.go(items[r.index() as usize].2.clone()));
                self.others.append(&list);
            }
            self.others.append(&gtk::Box::builder().height_request(96).build());
        }
        self.quick(&self.rail, true, &page);
        self.quick(&self.orbit, false, &page);
    }

    /// Groups that open and close, and the albums.
    fn album_rows(&self, list: &gtk::ListBox, to: &mut Vec<Result<Page, String>>, page: &Page) {
        let s = self.state.borrow();
        let album = |a: &yaad_library::Album, inside: bool| {
            let icon = if a.query.is_some() { "yaad-smart-symbolic" } else { "yaad-photos-symbolic" };
            let row = self.place_row(&a.name, icon, s.in_album(a).len(), false);
            if inside {
                row.add_css_class("inside");
            }
            list.append(&row);
            if *page == Page::Album(a.id) {
                here(&row);
            }
            Ok(Page::Album(a.id))
        };
        for g in &s.groups {
            let open = self.open.borrow().contains(g);
            let inside: Vec<_> = s.albums.iter().filter(|a| a.group == *g).collect();
            let row = self.place_row(g, if open { "yaad-down-symbolic" } else { "yaad-next-symbolic" }, inside.len(), false);
            row.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
            list.append(&row);
            to.push(Err(g.clone()));
            if open {
                to.extend(inside.into_iter().map(|a| album(a, true)));
            }
        }
        to.extend(s.albums.iter().filter(|a| a.group.is_empty()).map(|a| album(a, false)));
    }

    fn place_row(&self, name: &str, icon: &str, count: usize, arrow: bool) -> gtk::ListBoxRow {
        let b = gtk::Box::builder().spacing(12).build();
        b.append(&gtk::Image::from_icon_name(icon));
        let l = gtk::Label::builder().label(name).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        b.append(&l);
        if count > 0 {
            b.append(&gtk::Label::builder().label(count.to_string()).css_classes(["dim", "number"]).build());
        }
        if arrow {
            b.append(&gtk::Image::from_icon_name("yaad-next-symbolic"));
        }
        let row = gtk::ListBoxRow::builder().child(&b).build();
        crate::dialogs::named(&row, &if count > 0 { format!("{name}, {count}") } else { name.to_owned() });
        row
    }

    /// The rail on tablets and the bar at the bottom of phones.
    fn quick(self: &Rc<Self>, to: &gtk::Box, rail: bool, now: &Page) {
        clear(to);
        let mut items = vec![
            ("Photos", "yaad-photos-symbolic", Page::Photos),
            ("Search", "system-search-symbolic", Page::Search),
        ];
        if rail {
            let b = gtk::Button::builder()
                .icon_name("yaad-sidebar-symbolic")
                .tooltip_text("Show Sidebar")
                .action_name("win.sidebar")
                .halign(gtk::Align::Center)
                .css_classes(["flat", "image-button"])
                .margin_top(9)
                .build();
            to.append(&b);
            items.insert(1, ("People", "yaad-people-symbolic", Page::People));
            let mut at = 2;
            if self.settings.borrow().memories {
                items.insert(1, ("Memories", "yaad-memories-symbolic", Page::Memories));
                at += 1;
            }
            if self.settings.borrow().places {
                items.insert(at, ("Places", "yaad-place-symbolic", Page::Places));
                at += 1;
            }
            if self.has_labels() {
                items.insert(at, ("Things", "yaad-text-symbolic", Page::Things));
            }
        } else {
            if self.settings.borrow().memories {
                items.push(("Memories", "yaad-memories-symbolic", Page::Memories));
            }
            items.push(("Library", "yaad-library-symbolic", Page::Library));
        }
        for (name, icon, page) in items {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).valign(gtk::Align::Center).build();
            let i = gtk::Image::builder().icon_name(icon).pixel_size(if rail { 20 } else { 18 }).css_classes(["pill"]).build();
            i.set_halign(gtk::Align::Center);
            b.append(&i);
            if rail && self.space.get() == Space::Low {
                b.set_tooltip_text(Some(name));
                i.update_property(&[gtk::accessible::Property::Label(name)]);
            } else {
                b.append(&gtk::Label::new(Some(name)));
            }
            let button = gtk::Button::builder().child(&b).build();
            let here = *now == page || (!rail && page == Page::Library && !root(now));
            if here {
                button.add_css_class("on");
            }
            let me = self.clone();
            button.connect_clicked(move |_| me.go(page.clone()));
            to.append(&button);
        }
    }

    fn group_buttons(self: &Rc<Self>) {
        let mut first: Option<gtk::ToggleButton> = None;
        for (name, g) in [("Years", Group::Years), ("Months", Group::Months), ("All", Group::All)] {
            let b = gtk::ToggleButton::builder().label(name).active(g == Group::All).build();
            b.set_group(first.as_ref());
            first.get_or_insert(b.clone());
            let me = self.clone();
            b.connect_toggled(move |b| {
                if b.is_active() && me.group.get() != g {
                    me.set_group(g);
                }
            });
            self.groups.append(&b);
        }
    }

    /// Keep the three buttons and the page in step.
    fn show_group(&self) {
        let at = match self.group.get() {
            Group::Years => 0,
            Group::Months => 1,
            Group::All => 2,
        };
        let mut child = self.groups.first_child();
        for _ in 0..at {
            child = child.and_then(|c| c.next_sibling());
        }
        if let Some(b) = child.and_downcast::<gtk::ToggleButton>() {
            b.set_active(true);
        }
    }

    /// The search field and what it understood.
    fn finder(self: &Rc<Self>) {
        let on = *self.page.borrow() == Page::Search && self.picked.borrow().is_none();
        self.find.set_visible(on);
        clear(&self.chips);
        if !on {
            return;
        }
        let typed = self.entry.text().to_string();
        let text = self.asked();
        let chips = yaad_query::read(&text, &self.state.borrow().names);
        self.chips.set_visible(!chips.is_empty());
        if chips.is_empty() {
            return;
        }
        let side = self.side();
        let flow = Wrap::new(side);
        flow.add(&gtk::Label::builder().label("Yaad looked for").css_classes(["dim"]).build());
        for c in chips {
            let b = gtk::Box::builder().spacing(8).build();
            b.append(&gtk::Image::from_icon_name(icon_of(c.kind)));
            let words = gtk::Box::builder().spacing(4).build();
            words.append(&gtk::Label::builder().label(c.kind.name()).css_classes(["key"]).build());
            words.append(&gtk::Label::new(Some(&c.value)));
            b.append(&words);
            b.append(&gtk::Image::from_icon_name("yaad-close-symbolic"));
            let button = gtk::Button::builder().child(&b).css_classes(["chip"]).tooltip_text(format!("Remove {}", c.value)).build();
            let me = self.clone();
            button.connect_clicked(move |_| {
                me.entry.set_text(&yaad_query::without(&me.asked(), &c));
                me.entry.set_position(-1);
            });
            flow.add(&button);
        }
        if !self.shown().is_empty() {
            let save = gtk::Button::builder().label("Save as Smart Album").build();
            let me = self.clone();
            save.connect_clicked(move |_| me.save_search());
            flow.add(&save);
        }
        self.chips.append(&flow);
        let left = self.learning.borrow();
        if self.sense.is_on()
            && let Some(left) = left.strip_prefix("Search: ")
        {
            let l = words(&format!("Yaad still reads your photos: {left}"), "sub");
            l.set_margin_top(8);
            l.set_margin_start(side);
            l.set_margin_end(side);
            self.chips.append(&l);
        }
        if !text.eq_ignore_ascii_case(&typed) && !self.shown().is_empty() {
            let said = Wrap::new(side);
            said.set_margin_top(8);
            let l = gtk::Label::new(None);
            l.set_markup(&format!("Showing results for <b>“{}”</b>.", glib::markup_escape_text(&text)));
            said.add(&l);
            let as_is = gtk::Button::builder().label(format!("Search for “{typed}”")).css_classes(["flat"]).build();
            let me = self.clone();
            as_is.connect_clicked(move |_| {
                me.exact.set(true);
                me.later();
            });
            said.add(&as_is);
            self.chips.append(&said);
        }
    }

    /// The way through the folders; what can be made on Albums.
    fn above(self: &Rc<Self>) {
        clear(&self.above);
        let bar = Wrap::new(self.side());
        bar.set_margin_top(24);
        match &*self.page.borrow() {
            Page::Folder(at) => {
                bar.set_margin_start(self.side() - 12);
                let top = self.settings.borrow().folder.file_name().map_or_else(|| "/".into(), |n| n.to_string_lossy().into_owned());
                for n in 0..=at.len() {
                    let b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                    if n > 0 {
                        b.append(&gtk::Image::builder().icon_name("yaad-next-symbolic").css_classes(["dim"]).build());
                    }
                    let name = if n == 0 { &top } else { &at[n - 1] };
                    let button = gtk::Button::builder().label(name).css_classes(["flat"]).build();
                    if n < at.len() {
                        button.add_css_class("dim");
                    }
                    let (me, to) = (self.clone(), at[..n].to_vec());
                    button.connect_clicked(move |_| {
                        if to.is_empty() {
                            me.trail.borrow_mut().retain(|p| *p == Page::Library);
                        }
                        me.go(Page::Folder(to.clone()));
                    });
                    b.append(&button);
                    bar.add(&b);
                }
            }
            Page::Albums => {
                let make = |name: &str, icon: &str| {
                    let b = gtk::Box::builder().spacing(8).build();
                    b.append(&gtk::Image::from_icon_name(icon));
                    b.append(&gtk::Label::new(Some(name)));
                    let b = gtk::Button::builder().child(&b).build();
                    bar.add(&b);
                    b
                };
                let new = make("New Album", "yaad-add-symbolic");
                new.add_css_class("suggested-action");
                new.set_action_name(Some("win.new-album"));
                let me = self.clone();
                make("New Group", "yaad-album-symbolic").connect_clicked(move |_| crate::dialogs::group_name(&me, None));
            }
            Page::Trash => {
                let ids: Vec<i64> = self.shown().iter().map(|i| i.id()).collect();
                if ids.is_empty() {
                    return;
                }
                let all = gtk::Button::builder().label("Restore All").build();
                let (me, back) = (self.clone(), ids.clone());
                all.connect_clicked(move |_| me.restore(back.clone()));
                bar.add(&all);
                let empty = gtk::Button::builder().label("Empty Trash…").css_classes(["danger"]).build();
                let me = self.clone();
                empty.connect_clicked(move |_| me.throw_away(ids.clone()));
                bar.add(&empty);
            }
            _ => return,
        }
        self.above.append(&bar);
    }

    fn save_search(self: &Rc<Self>) {
        let query = self.asked().trim().to_owned();
        let mut name = query.clone();
        if let Some(c) = name.chars().next() {
            name.replace_range(..c.len_utf8(), &c.to_uppercase().to_string());
        }
        if self.state.borrow().albums.iter().any(|a| a.name == name) {
            return self.say(&format!("There is already an album “{name}”"), None::<fn(&Rc<Ui>)>);
        }
        if self.change(|l| l.add_album(&name, Some(&query)).map(drop)) {
            self.say("Smart album saved. New photos join by themselves.", None::<fn(&Rc<Ui>)>);
        }
    }

    pub fn side(&self) -> i32 {
        match self.room.get() {
            Room::Wide => 48,
            Room::Tablet => 24,
            Room::Phone => 16,
        }
    }

    fn content(self: &Rc<Self>) {
        let page = self.page.borrow().clone();
        clear(&self.months);
        if page == Page::Library {
            return self.pages.set_visible_child_name("library");
        }
        let shown = self.shown();
        self.action_bar(&page);
        if matches!(page, Page::Locked(_)) && !crate::locked::is_open() {
            crate::locked::fill(self, &self.note);
            return self.pages.set_visible_child_name("note");
        }
        let covers = match &page {
            Page::Things => true,
            Page::Memories => !self.state.borrow().memories().is_empty(),
            Page::Places => crate::places::count(&self.state.borrow()) > 0,
            Page::CleanUp => !self.heaps(&self.state.borrow()).is_empty(),
            Page::People => !crate::people::covers(&self.state.borrow()).is_empty(),
            Page::Albums => !self.state.borrow().albums.is_empty() || !self.state.borrow().groups.is_empty(),
            Page::Folder(at) => !self.state.borrow().below(at).is_empty(),
            _ => false,
        };
        if shown.is_empty() && !covers {
            clear(&self.note);
            self.empty(&page);
            return self.pages.set_visible_child_name("note");
        }
        if page == Page::Places {
            self.places.fill(self);
            return self.pages.set_visible_child_name("places");
        }
        self.pages.set_visible_child_name("grid");
        let width = self.width.get();
        if width < 100 {
            // Not on screen yet: the ruler will say when.
            return;
        }
        let inner = width - 2 * self.side();
        let scale = crate::look::scale(&self.window);
        self.thumbs.fit((f64::from(width) * f64::from(self.pages.height()) * scale * scale) as usize);
        let mut lines = Vec::new();
        let group = self.group.get();
        self.show_group();
        match &page {
            Page::Photos if group == Group::Years => {
                lines.push(Line::Space(24));
                let covers = by(&shown, |i| i.year).into_iter().map(|(y, l)| cover(&l, y.to_string(), counted(l.iter()), Goal::Year(y)));
                self.covers(&mut lines, covers.collect(), inner, 220, 0.75);
            }
            Page::Photos if group == Group::Months => {
                lines.push(Line::Space(24));
                let covers = by(&shown, |i| (i.year, i.month)).into_iter().map(|((y, m), l)| {
                    cover(&l, format!("{} {y}", MONTHS[m as usize - 1]), counted(l.iter()), Goal::Month(y, m))
                });
                self.covers(&mut lines, covers.collect(), inner, 220, 0.75);
            }
            Page::Photos if self.settings.borrow().by_added => {
                lines.push(Line::Space(24));
                for (day, l) in by(&shown, |i| local_day(i.photo.added)) {
                    let behind = &self.state.borrow().behind;
                    let front: Vec<_> = l.iter().filter(|i| !behind.contains(&i.id())).cloned().collect();
                    if front.is_empty() {
                        continue;
                    }
                    lines.push(Line::Heading { title: format!("Added {}", said_day(day)), sub: counted(l.iter()), month: None });
                    self.wall(&mut lines, &front, inner, &[], None);
                    lines.push(Line::Space(28));
                }
            }
            Page::Photos => {
                lines.push(Line::Space(24));
                let cards = self.highlights();
                if !cards.is_empty() {
                    lines.push(Line::Strip { cards });
                }
                let months = by(&shown, |i| (i.year, i.month));
                let front = |l: &[Rc<Item>]| -> Vec<Rc<Item>> {
                    let state = self.state.borrow();
                    l.iter().filter(|i| !state.behind.contains(&i.id())).cloned().collect()
                };
                let fronts: Vec<_> = months.iter().map(|m| front(&m.1)).collect();
                self.place(&fronts, inner);
                for (((y, m), l), front) in months.iter().zip(&fronts) {
                    if front.is_empty() {
                        continue;
                    }
                    let mut places: Vec<&str> = Vec::new();
                    for p in l.iter().filter_map(|i| i.places.first()) {
                        if !places.contains(&p.as_str()) {
                            places.push(p);
                        }
                    }
                    let sub = match &places[..] {
                        [] => counted(l.iter()),
                        few if few.len() < 5 => few.join(", "),
                        many => format!("{} and {} more places", many[..3].join(", "), many.len() - 3),
                    };
                    lines.push(Line::Heading { title: format!("{} {y}", MONTHS[*m as usize - 1]), sub, month: Some((*y, *m)) });
                    self.wall(&mut lines, front, inner, &[], None);
                    lines.push(Line::Space(28));
                }
                if self.room.get() == Room::Wide {
                    self.month_buttons(&months.iter().map(|m| m.0).collect::<Vec<_>>());
                }
            }
            Page::Things => {
                lines.push(Line::Space(24));
                let head = |title: &str| Line::Heading { title: title.into(), sub: String::new(), month: None };
                let texts: Vec<_> = self
                    .with_text()
                    .iter()
                    .map(|i| {
                        let mut said = i.text.lines().map(str::trim).filter(|l| !l.is_empty());
                        let first = said.next().unwrap_or_default().to_owned();
                        Cover { key: Some(i.key.clone()), title: first, sub: said.collect::<Vec<_>>().join(", "), goal: Goal::Photo(i.id()) }
                    })
                    .collect();
                if !texts.is_empty() {
                    lines.push(head("Text in Photos"));
                    self.covers(&mut lines, texts, inner, 220, 0.75);
                    lines.push(Line::Space(8));
                }
                let state = self.state.borrow();
                let mut things: Vec<_> = state
                    .names
                    .things
                    .iter()
                    .map(|t| (t, state.on(&Page::Thing(t.clone()), "")))
                    .filter(|t| !t.1.is_empty())
                    .collect();
                things.sort_by_key(|t| std::cmp::Reverse(t.1.len()));
                if !things.is_empty() {
                    lines.push(head("Things and Scenes"));
                    // A photo can have many things in it: show it once if possible.
                    let mut used = BTreeSet::new();
                    let covers = things.iter().map(|(t, l)| {
                        let face = l.iter().find(|i| !used.contains(&i.id())).unwrap_or(&l[0]);
                        used.insert(face.id());
                        cover(std::slice::from_ref(face), (*t).clone(), counted(l.iter()), Goal::Thing((*t).clone()))
                    });
                    self.covers(&mut lines, covers.collect(), inner, 140, 1.0);
                }
            }
            Page::Locked(None) => {
                lines.push(Line::Space(24));
                let state = self.state.borrow();
                let names: BTreeSet<&String> = state.locked.iter().filter_map(|l| l.1.as_ref()).collect();
                let covers = names.iter().map(|name| {
                    let l = state.on(&Page::Locked(Some((*name).clone())), "");
                    cover(&l, (*name).clone(), counted(l.iter()), Goal::Locked((*name).clone()))
                });
                self.covers(&mut lines, covers.collect(), inner, 200, 0.75);
                let alone: Vec<_> = state.locked.iter().filter(|l| l.1.is_none()).map(|l| l.0.clone()).collect();
                if !names.is_empty() && !alone.is_empty() {
                    lines.push(Line::Space(24));
                }
                drop(state);
                self.wall(&mut lines, &alone, inner, &[], None);
            }
            Page::CleanUp => {
                lines.push(Line::Space(24));
                for h in self.heaps(&self.state.borrow()) {
                    lines.push(Line::Heap { title: h.title.into(), sub: h.sub, scraps: h.scraps });
                }
            }
            Page::Memories => {
                lines.push(Line::Space(24));
                let tales = self.state.borrow().memories();
                if let Some(t) = tales.first() {
                    let sub = format!("{} · {}", t.sub, counted(t.items.iter()));
                    lines.push(Line::Hero { key: best(&t.items).key.clone(), title: t.title.clone(), sub, id: t.id.clone() });
                }
                if tales.len() > 1 {
                    lines.push(Line::Heading { title: "More Memories".into(), sub: "From your trips, days and people".into(), month: None });
                    let covers = tales[1..].iter().map(|t| cover(&t.items, t.title.clone(), t.sub.clone(), Goal::Memory(t.id.clone())));
                    self.covers(&mut lines, covers.collect(), inner, 160, 0.75);
                }
            }
            Page::People => {
                lines.push(Line::Space(24));
                let state = self.state.borrow();
                lines.extend(crate::people::ask(&state));
                self.covers(&mut lines, crate::people::covers(&state), inner, 160, 1.0);
            }
            Page::Folder(at) => {
                lines.push(Line::Space(16));
                let below = self.state.borrow().below(at);
                let covers = below.iter().map(|(f, l)| cover(l, f.clone(), counted(l.iter()), Goal::Folder(f.clone())));
                self.covers(&mut lines, covers.collect(), inner, 200, 0.75);
                self.wall(&mut lines, &shown, inner, &[], None);
            }
            Page::Albums => {
                lines.push(Line::Space(32));
                let state = self.state.borrow();
                let loose = String::new();
                for g in state.groups.iter().chain([&loose]) {
                    let inside: Vec<_> = state.albums.iter().filter(|a| a.group == *g).collect();
                    if g.is_empty() && inside.is_empty() {
                        continue;
                    }
                    let title = if !g.is_empty() { g } else if state.groups.is_empty() { "Your Albums" } else { "Other Albums" };
                    let sub = if inside.is_empty() { "No albums in this group yet." } else { "" };
                    lines.push(if g.is_empty() {
                        Line::Heading { title: title.into(), sub: sub.into(), month: None }
                    } else {
                        Line::Group { name: g.clone(), sub: sub.into() }
                    });
                    let covers = inside.iter().map(|a| {
                        let l = state.in_album(a);
                        let sub = format!("{}{}", if a.query.is_some() { "Smart, " } else { "" }, counted(l.iter()));
                        Cover { key: (!l.is_empty()).then(|| best(&l).key.clone()), title: a.name.clone(), sub, goal: Goal::Album(a.id) }
                    });
                    self.covers(&mut lines, covers.collect(), inner, 200, 0.75);
                    lines.push(Line::Space(8));
                }
            }
            Page::Album(_) | Page::Thing(_) | Page::Person(_) | Page::Place(_) | Page::Memory(_) => {
                let state = self.state.borrow();
                let album = if let Page::Album(a) = &page { state.album(*a) } else { None };
                let kind = match album {
                    Some(a) if a.query.is_some() => "Smart album".to_owned(),
                    Some(a) if !a.group.is_empty() => format!("Album in {}", a.group),
                    Some(_) => "Album".into(),
                    None if matches!(page, Page::Person(_)) => "Person".into(),
                    None if matches!(page, Page::Place(_)) => "Place".into(),
                    None if matches!(page, Page::Memory(_)) => "Memory".into(),
                    None => "Thing".into(),
                };
                let who = if let Page::Person(who) = page { Some(who) } else { None };
                let face = who.and_then(|w| state.person(w)).and_then(|p| crate::people::key(&state, p.best()?));
                let mut sub = counted(shown.iter());
                if let Some(q) = album.and_then(|a| a.query.as_ref()) {
                    sub = format!("Finds “{q}” · {sub}");
                }
                let tale = if let Page::Memory(id) = &page { state.memory(id) } else { None };
                if let Some(t) = &tale {
                    sub = format!("{} · {sub}", t.sub);
                }
                lines.push(Line::Detail {
                    key: face.unwrap_or_else(|| best(&shown).key.clone()),
                    kind,
                    title: self.titles(&page).0,
                    sub,
                    edit: who.map(Goal::Person).or(album.map(|a| Goal::Album(a.id))).or(tale.map(|t| Goal::Play(t.id))),
                    more: match who {
                        Some(Who::Named(p)) => Some((crate::people::birthday(&state, p), Goal::Birthday(p))),
                        _ => None,
                    },
                });
                drop(state);
                self.wall(&mut lines, &shown, inner, &[], None);
            }
            Page::Search => {
                let asked = self.asked();
                let chips = yaad_query::read(&asked, &self.state.borrow().names);
                self.wall(&mut lines, &shown, inner, &chips, yaad_query::scene(&asked, &chips));
            }
            _ => {
                lines.push(Line::Space(24));
                self.wall(&mut lines, &shown, inner, &[], None);
            }
        }
        // Room for the bars that float over the end.
        lines.push(Line::Space(if self.room.get() == Room::Phone { 104 } else { 72 }));
        self.grid.set(lines, self.side());
        if self.fresh.take() {
            self.grid.top();
        }
    }

    /// What wants a look today.
    fn highlights(&self) -> Vec<Card> {
        if !self.settings.borrow().highlights || self.picked.borrow().is_some() {
            return Vec::new();
        }
        let state = self.state.borrow();
        let mut out = Vec::new();
        if self.settings.borrow().memories {
            for t in state.memories().iter().filter(|t| t.birthday) {
                out.push(Card { key: best(&t.items).key.clone(), kind: "Birthday today".into(), title: t.title.clone(), sub: "Play the memory".into(), goal: Goal::Play(t.id.clone()) });
            }
        }
        if let Some(Line::Ask { faces, name, .. }) = crate::people::ask(&state) {
            out.push(Card { key: faces[1].clone(), kind: "People".into(), title: format!("Is this also {name}?"), sub: "A face to name".into(), goal: Goal::People });
        }
        if self.settings.borrow().clean {
            let scraps = self.scraps(&state);
            if let Some(first) = scraps.first() {
                let title = format!("{} to check", counted(scraps.iter()));
                out.push(Card { key: first.key.clone(), kind: "Clean Up".into(), title, sub: "Similar or blurry".into(), goal: Goal::CleanUp });
            }
        }
        out
    }

    /// What could go, with what the person has said about it.
    fn heaps(&self, state: &State) -> Vec<Heap> {
        let mut heaps = state.heaps().to_vec();
        let marks = self.marks.borrow();
        for s in heaps.iter_mut().flat_map(|h| &mut h.scraps) {
            s.go = marks.get(&s.item.id()).copied().unwrap_or(s.go);
        }
        heaps
    }

    /// The photos that go when nobody says more.
    fn scraps(&self, state: &State) -> Vec<Rc<Item>> {
        self.heaps(state).into_iter().flat_map(|h| h.scraps).filter(|s| s.go).map(|s| s.item).collect()
    }

    fn mark(self: &Rc<Self>, id: i64, go: bool) {
        self.marks.borrow_mut().insert(id, go);
        self.navigation();
        self.clean_bar();
    }

    /// How much goes, and the button for it.
    fn clean_bar(self: &Rc<Self>) {
        clear(&self.actions);
        let scraps = self.scraps(&self.state.borrow());
        let bytes: u64 = scraps.iter().map(|i| i.bytes()).sum();
        let sum = words(&format!("{}, {}", counted(scraps.iter()), glib::format_size(bytes)), "name");
        sum.set_hexpand(true);
        sum.set_margin_start(16);
        self.actions.append(&sum);
        let button = gtk::Button::builder().label("Move to Trash").css_classes(["suggested-action"]).build();
        let me = self.clone();
        button.connect_clicked(move |_| {
            // Those that stay are not asked about again.
            let (go, stay): (Vec<_>, Vec<_>) = me.heaps(&me.state.borrow()).into_iter().filter(|h| h.scraps.iter().any(|s| s.go)).flat_map(|h| h.scraps).partition(|s| s.go);
            let ids = |all: Vec<Scrap>| all.iter().map(|s| s.item.id()).collect::<Vec<_>>();
            let stay = ids(stay);
            let kept = me.lib.borrow_mut().set_kept(&stay, true);
            if let Err(e) = kept {
                return me.say(&format!("That couldn't be saved: {e}"), None::<fn(&Rc<Ui>)>);
            }
            me.state.borrow_mut().touch(&stay, |p| p.kept = true);
            me.marks.borrow_mut().clear();
            me.trash(ids(go));
        });
        self.actions.append(&button);
        self.actions.set_visible(!scraps.is_empty() && *self.page.borrow() == Page::CleanUp);
    }

    fn wall(&self, lines: &mut Vec<Line>, items: &[Rc<Item>], width: i32, chips: &[yaad_query::Chip], scene: Option<String>) {
        let state = self.state.borrow();
        let photos_page = *self.page.borrow() == Page::Photos;
        let phone = self.room.get() == Room::Phone;
        let (tall, gap) = self.row(width);
        let photos = self.shapes(items);
        let why = chips
            .iter()
            // Its badge says that already.
            .filter(|c| c.kind != yaad_query::Kind::Type)
            .map(|c| if c.kind == yaad_query::Kind::Word { format!("Text: {}", c.value) } else { c.value.clone() })
            .collect::<Vec<_>>()
            .join(", ");
        let (why, nothing): (Rc<str>, Rc<str>) = (why.into(), "".into());
        let looks = self.looks.borrow();
        let like: Rc<str> = scene.unwrap_or_default().into();
        let why = |i: &Item| match () {
            () if phone => nothing.clone(),
            () if !chips.is_empty() && looks.contains(&i.id()) => like.clone(),
            () => why.clone(),
        };
        for band in self.placed(&photos, width, tall, gap).iter() {
            let tiles = band
                .places
                .iter()
                .map(|p| (&items[p.item], p))
                .map(|(i, p)| Tile {
                    item: i.clone(),
                    x: p.x,
                    y: p.y,
                    width: p.width,
                    height: p.height,
                    stack: if photos_page { state.stacks.get(&i.id()).copied().unwrap_or(0) } else { 0 },
                    why: why(i),
                })
                .collect();
            lines.push(Line::Photos { tiles, height: band.height, gap });
        }
    }

    /// How high a row of photos should be, and the space between them.
    fn row(&self, width: i32) -> (f64, i32) {
        if self.room.get() == Room::Phone {
            // Two or three beside each other.
            return (f64::from(width) * 0.32, 3);
        }
        (self.settings.borrow().row * if self.space.get() == Space::Large { 1.35 } else { 1.0 }, 4)
    }

    fn shapes(&self, items: &[Rc<Item>]) -> Vec<yaad_layout::Photo> {
        // Among favourites, or in one's search, all are worth the same.
        let mixed = !matches!(*self.page.borrow(), Page::Favourites | Page::Search);
        items.iter().map(|i| yaad_layout::Photo { shape: i.shape, large: mixed && i.photo.favourite }).collect()
    }

    /// Works out where photos go only when they, or the width, have changed.
    fn placed(&self, photos: &[yaad_layout::Photo], width: i32, tall: f64, gap: i32) -> Rc<Vec<yaad_layout::Band>> {
        let bands = || Rc::new(yaad_layout::wall(photos, width, tall, gap));
        self.known(width).entry(mark(photos, tall, gap)).or_insert_with(bands).clone()
    }

    fn known(&self, width: i32) -> std::cell::RefMut<'_, Placed> {
        let mut placed = self.placed.borrow_mut();
        if placed.0 != width || placed.1.len() > 4000 {
            *placed = (width, HashMap::new());
        }
        std::cell::RefMut::map(placed, |p| &mut p.1)
    }

    /// Does the work of `placed` for many walls at the same time.
    fn place(&self, lists: &[Vec<Rc<Item>>], width: i32) {
        let (tall, gap) = self.row(width);
        let mut known = self.known(width);
        let all = lists.iter().map(|l| self.shapes(l)).map(|l| (mark(&l, tall, gap), l));
        let (marks, new): (Vec<_>, Vec<_>) = all.filter(|(m, _)| !known.contains_key(m)).unzip();
        let hands = std::thread::available_parallelism().map_or(1, |n| n.get());
        known.extend(marks.into_iter().zip(yaad_layout::walls(&new, width, tall, gap, hands).into_iter().map(Rc::new)));
    }

    fn covers(&self, lines: &mut Vec<Line>, covers: Vec<Cover>, width: i32, least: i32, shape: f64) {
        let across = if self.room.get() == Room::Phone { 2 } else { ((width + 24) / (least + 24)).max(1) };
        let w = (width - 24 * (across - 1)) / across;
        let height = (f64::from(w) * shape) as i32;
        for r in yaad_layout::columns(covers.len(), across as usize) {
            lines.push(Line::Covers { covers: covers[r].to_vec(), width: w, height });
        }
    }

    fn month_buttons(self: &Rc<Self>, months: &[(i32, u32)]) {
        // 24 px each: when they don't all fit, years are enough.
        let fit = (self.pages.height() - 32).max(240) as usize / 28;
        let year = |i: usize| i == 0 || months[i - 1].0 != months[i].0;
        let mut show: Vec<usize> = (0..months.len()).collect();
        if show.len() > fit {
            show.retain(|&i| year(i));
        }
        let step = show.len().div_ceil(fit).max(1);
        for i in show.into_iter().step_by(step) {
            let (y, m) = months[i];
            let text = if year(i) { y.to_string() } else { MONTHS[m as usize - 1][..3].to_owned() };
            let b = gtk::Button::builder().label(text).halign(gtk::Align::End).css_classes(["flat"]).build();
            b.update_property(&[gtk::accessible::Property::Label(&format!("{} {y}", MONTHS[m as usize - 1]))]);
            if year(i) {
                b.add_css_class("year");
            }
            let me = self.clone();
            b.connect_clicked(move |_| me.grid.jump(y, Some(m)));
            if self.months.first_child().is_some() {
                self.months.append(&gtk::Box::builder().vexpand(true).build());
            }
            self.months.append(&b);
        }
    }

    /// What can be done with the selected photos.
    fn action_bar(self: &Rc<Self>, page: &Page) {
        if *page == Page::CleanUp {
            self.clean_bar();
            if !self.actions.is_visible() {
                clear(&self.actions);
            }
            return;
        }
        clear(&self.actions);
        let phone = self.room.get() == Room::Phone;
        let make = |name: &str, icon: &str, class: &str| {
            let b = gtk::Box::builder().spacing(8).build();
            b.append(&gtk::Image::from_icon_name(icon));
            if !phone {
                b.append(&gtk::Label::new(Some(name)));
            }
            (b, name.to_owned(), class.to_owned())
        };
        let button = |(b, name, class): (gtk::Box, String, String), f: fn(&Rc<Ui>, Vec<i64>)| {
            let button = gtk::Button::builder().child(&b).tooltip_text(name).css_classes([class]).build();
            let me = self.clone();
            button.connect_clicked(move |_| f(&me, me.picks()));
            self.actions.append(&button);
            button
        };
        let last = |b: gtk::Button| {
            b.add_css_class("flat");
            b.set_hexpand(true);
            b.set_halign(gtk::Align::End);
        };
        if *page == Page::Trash {
            button(make("Restore", "yaad-back-symbolic", "suggested-action"), |ui, ids| {
                ui.select(false);
                ui.restore(ids);
            });
            return last(button(make("Delete…", "yaad-trash-symbolic", "danger"), |ui, ids| ui.throw_away(ids)));
        }
        if matches!(page, Page::Locked(_)) {
            button(make("Move Out", "yaad-back-symbolic", "suggested-action"), crate::locked::move_out);
            return last(button(make("Delete…", "yaad-trash-symbolic", "danger"), crate::locked::delete));
        }
        button(make("Share…", "yaad-share-symbolic", "suggested-action"), |ui, ids| crate::share::ask(ui, &ids));
        button(make("Favourite", "yaad-heart-symbolic", "fill"), |ui, ids| {
            ui.select(false);
            if ui.love(&ids, true) {
                ui.say(&format!("{} added to Favourites", ui.state.borrow().count(&ids)), None::<fn(&Rc<Ui>)>);
            }
        });
        let state = self.state.borrow();
        if let Page::Person(Who::Named(p)) = *page {
            let name = state.person(Who::Named(p)).map(|p| p.name.clone()).unwrap_or_default();
            button(make(&format!("Not {name}"), "yaad-close-symbolic", "fill"), |ui, ids| {
                let Page::Person(Who::Named(p)) = *ui.page.borrow() else { return };
                ui.select(false);
                crate::people::not_in(ui, ids, p);
            });
        }
        let inside = match page {
            Page::Album(a) => state.album(*a).filter(|a| a.query.is_none()).map(|a| a.id),
            _ => None,
        };
        if inside.is_some() {
            button(make("Remove From Album", "yaad-album-symbolic", "fill"), |ui, ids| {
                let album = if let Page::Album(a) = *ui.page.borrow() { a } else { return };
                ui.to_album(album, ids, false);
            });
        } else {
            button(make("Add to Album", "yaad-album-symbolic", "fill"), crate::dialogs::add_to_album);
        }
        last(button(make("Delete", "yaad-trash-symbolic", "danger"), |ui, ids| {
            ui.select(false);
            ui.trash(ids);
        }));
    }

    /// A page with nothing on it says what to do about that.
    fn empty(self: &Rc<Self>, page: &Page) {
        if *page == Page::Search {
            return self.search_ideas();
        }
        if *page == Page::People && !self.state.borrow().items.is_empty() {
            let b = crate::people::empty(self);
            for (side, set) in [(96, gtk::Box::set_margin_top as fn(&_, _)), (16, gtk::Box::set_margin_start), (16, gtk::Box::set_margin_end)] {
                set(&b, side);
            }
            return self.note.append(&adw::Clamp::builder().maximum_size(400).child(&b).build());
        }
        let folder = self.settings.borrow().folder.clone();
        let trouble = self.trouble.borrow().clone();
        let place = folder.display().to_string();
        let (title, text, steps): (&str, String, &[&str]) = match page {
            Page::Photos if !trouble.is_empty() => ("Photo Folder Not Found", format!("Yaad can’t read {place}."), &[]),
            Page::Photos if self.scanning.get() => ("Finding Your Photos", format!("Yaad is looking in {place}."), &[]),
            Page::Photos => ("No Photos Yet", format!("There are no photos in {place}."), &[]),
            Page::Videos => ("No Videos Yet", format!("Videos in {place} show here."), &[]),
            Page::Favourites => (
                "No Favourites Yet",
                "The photos you like, all in one place.".into(),
                &["Open a photo you love", "Select the heart", "Come back here to see them all"],
            ),
            Page::Locked(_) => (
                "Nothing Is Locked",
                "Photos that only you should see go here.".into(),
                &["Select photos", "Press Add to Album", "Choose Locked Album"],
            ),
            Page::CleanUp if self.measuring.get() > 0 => ("Looking at Your Photos", format!("{} left to look at.", self.measuring.get()), &[]),
            Page::CleanUp => ("All Tidy", "Yaad looks again when you add photos.".into(), &[]),
            Page::Memories => ("No Memories Yet", "Yaad makes short stories of your trips, full days and people. They come as your library grows.".into(), &[]),
            Page::Places => (
                "No Places Yet",
                "Photos that know where they were taken show here on a map. Phones can save that with each photo. For other photos, you can say it yourself:".into(),
                &["Open a photo", "Select Details", "Press Edit next to Date and Place"],
            ),
            Page::Albums => ("No Albums Yet", "Put photos together that belong together.".into(), &[]),
            Page::Trash => ("Trash Is Empty", "Photos stay here for 30 days. Then they go to the computer’s own Trash.".into(), &[]),
            Page::Album(a) if self.state.borrow().album(*a).is_some_and(|a| a.query.is_none()) => (
                "No Photos in This Album",
                "Put the photos that belong together in one place.".into(),
                &["Go to Photos", "Press Select and choose photos", "Press Add to Album"],
            ),
            _ => ("No Photos Yet", "Photos show here when they match.".into(), &[]),
        };
        let b = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(96)
            .margin_start(16)
            .margin_end(16)
            .build();
        b.append(&words(title, "section"));
        let l = words(&text, "dim");
        l.set_margin_bottom(4);
        b.append(&l);
        for (i, s) in steps.iter().enumerate() {
            let row = gtk::Box::builder().spacing(12).build();
            let n = gtk::Label::builder().label((i + 1).to_string()).css_classes(["step"]).valign(gtk::Align::Center).build();
            if i == 0 {
                n.add_css_class("first");
            }
            row.append(&n);
            row.append(&gtk::Label::new(Some(s)));
            b.append(&row);
        }
        if let Page::Album(id) = *page {
            let edit = gtk::Button::builder().label("Edit Album").halign(gtk::Align::Start).margin_top(8).build();
            let me = self.clone();
            edit.connect_clicked(move |_| crate::dialogs::album(&me, Some(id), Vec::new()));
            b.append(&edit);
        }
        if *page == Page::Photos && !self.scanning.get() {
            let choose = gtk::Button::builder().label("Choose Folder…").halign(gtk::Align::Start).css_classes(["suggested-action"]).build();
            let me = self.clone();
            choose.connect_clicked(move |_| crate::dialogs::choose_folder(&me, |_| {}));
            b.append(&choose);
        }
        self.note.append(&adw::Clamp::builder().maximum_size(320).child(&b).build());
    }

    fn search_ideas(self: &Rc<Self>) {
        let side = self.side();
        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(24)
            .margin_start(side)
            .margin_end(side)
            .margin_top(8)
            .margin_bottom(96)
            .build();
        let text = self.entry.text();
        if !text.trim().is_empty() {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_top(48).margin_bottom(24).build();
            b.append(&gtk::Image::builder().icon_name("system-search-symbolic").pixel_size(48).margin_bottom(12).build());
            let asked = self.asked();
            let scene = yaad_query::scene(&asked, &yaad_query::read(&asked, &self.state.borrow().names));
            let says = if scene.is_some_and(|s| self.sense.waits(&s)) {
                [("Looking…".to_owned(), "section"), (String::new(), "dim")]
            } else {
                [(format!("No Results for “{text}”"), "section"), ("Try a name, a place, a month or a thing.".into(), "dim")]
            };
            for (t, c) in says {
                let l = words(&t, c);
                l.set_xalign(0.5);
                l.set_justify(gtk::Justification::Center);
                b.append(&l);
            }
            page.append(&b);
        }
        let recent = self.settings.borrow().recent.clone();
        if text.is_empty() && !recent.is_empty() {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
            let head = gtk::Box::builder().build();
            let title = words("Recent Searches", "section");
            title.set_hexpand(true);
            head.append(&title);
            let forget = gtk::Button::builder().label("Clear").css_classes(["flat"]).build();
            let me = self.clone();
            forget.connect_clicked(move |_| {
                let old = std::mem::take(&mut me.settings.borrow_mut().recent);
                me.settings.borrow().save();
                me.later();
                me.say("Recent searches cleared", Some(move |ui: &Rc<Ui>| {
                    ui.settings.borrow_mut().recent = old.clone();
                    ui.settings.borrow().save();
                    ui.later();
                }));
            });
            head.append(&forget);
            b.append(&head);
            let list = card();
            for r in &recent {
                list.append(&self.place_row(r, "yaad-recent-symbolic", 0, false));
            }
            let me = self.clone();
            list.connect_row_activated(move |_, r| me.search(&recent[r.index() as usize]));
            b.append(&list);
            page.append(&b);
        }
        if let Some(row) = crate::people::faces_row(self) {
            page.append(&row);
        }
        let offer = crate::sense::offer(self);
        // Only ideas that find something here.
        let state = self.state.borrow();
        let mut ideas: Vec<String> = Vec::new();
        ideas.extend(state.names.things.iter().take(4).map(|t| t.to_lowercase()));
        for c in ["something yellow", "something blue", "something green", "sunset", "summer", "winter", "screenshots"] {
            ideas.push(c.into());
        }
        if let Some(i) = state.live().last() {
            ideas.push(i.year.to_string());
        }
        ideas.retain(|i| state.says(i));
        ideas.truncate(8);
        drop(state);
        if !ideas.is_empty() {
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
            b.append(&words("Try These", "section"));
            let flow = Wrap::new(0);
            for i in ideas {
                let button = gtk::Button::builder().label(&i).build();
                let me = self.clone();
                button.connect_clicked(move |_| me.search(&i));
                flow.add(&button);
            }
            b.append(&flow);
            page.append(&b);
        }
        if let Some(offer) = offer.filter(|_| !self.state.borrow().items.is_empty()) {
            page.append(&offer);
        }
        self.note.append(&page);
    }
}

/// This row is the page that is open.
fn here(row: &gtk::ListBoxRow) {
    row.add_css_class("here");
    row.update_state(&[gtk::accessible::State::Selected(Some(true))]);
}

/// Is it one of the places in a phone's bar?
fn root(page: &Page) -> bool {
    matches!(page, Page::Photos | Page::Search | Page::Memories | Page::Library)
}

fn icon_of(kind: yaad_query::Kind) -> &'static str {
    use yaad_query::Kind;
    match kind {
        Kind::Person => "yaad-people-symbolic",
        Kind::Place => "yaad-place-symbolic",
        Kind::Time => "yaad-time-symbolic",
        Kind::Thing => "yaad-thing-symbolic",
        Kind::Colour => "yaad-colour-symbolic",
        Kind::Type => "yaad-camera-symbolic",
        Kind::Word => "yaad-text-symbolic",
    }
}

/// Neighbours with the same key, together.
fn by<K: PartialEq>(items: &[Rc<Item>], key: impl Fn(&Item) -> K) -> Vec<(K, Vec<Rc<Item>>)> {
    let mut all: Vec<(K, Vec<Rc<Item>>)> = Vec::new();
    for i in items {
        let k = key(i);
        match all.last_mut() {
            Some(g) if g.0 == k => g.1.push(i.clone()),
            _ => all.push((k, vec![i.clone()])),
        }
    }
    all
}

fn local_day(seconds: i64) -> (i32, i32, i32) {
    glib::DateTime::from_unix_local(seconds).map_or((1970, 1, 1), |t| t.ymd())
}

/// `Today`, `Yesterday` or `on 19 December 2026`
fn said_day(day: (i32, i32, i32)) -> String {
    let now = glib::DateTime::now_local().ok();
    if now.as_ref().is_some_and(|n| n.ymd() == day) {
        "Today".into()
    } else if now.and_then(|n| n.add_days(-1).ok()).is_some_and(|n| n.ymd() == day) {
        "Yesterday".into()
    } else {
        format!("on {} {} {}", day.2, MONTHS[day.1 as usize - 1], day.0)
    }
}

/// The photo that stands for the others.
fn best(items: &[Rc<Item>]) -> &Rc<Item> {
    items.iter().find(|i| i.photo.favourite).unwrap_or(&items[0])
}

fn cover(items: &[Rc<Item>], title: String, sub: String, goal: Goal) -> Cover {
    Cover { key: Some(best(items).key.clone()), title, sub, goal }
}

pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// Rows on a white card.
pub fn card() -> gtk::ListBox {
    gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["card"]).build()
}

/// The same for walls that look the same.
fn mark(photos: &[yaad_layout::Photo], tall: f64, gap: i32) -> u64 {
    let mut hash = DefaultHasher::new();
    (tall.to_bits(), gap).hash(&mut hash);
    photos.iter().for_each(|p| (p.shape.to_bits(), p.large).hash(&mut hash));
    hash.finish()
}
