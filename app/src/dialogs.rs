//! Preferences, shortcuts, About, and the small questions.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::grid::words;
use crate::settings::Settings;
use crate::state::{Page, counted};
use crate::thumbs::Slot;
use crate::ui::{Room, Ui, card, clear, models_dir};
use crate::wrap::Wrap;
use yaad_models::{Does, Pack};

pub fn cannot_start(app: &adw::Application, why: &str) {
    eprintln!("yaad: {why}");
    let w = adw::ApplicationWindow::builder().application(app).title("Yaad").default_width(420).default_height(260).build();
    let page = adw::StatusPage::builder().title("Yaad Can’t Open Its Library").description(glib::markup_escape_text(why)).build();
    let bar = adw::ToolbarView::builder().content(&page).build();
    bar.add_top_bar(&adw::HeaderBar::new());
    w.set_content(Some(&bar));
    w.present();
}

pub fn choose_folder(ui: &Rc<Ui>, then: impl Fn(&std::path::Path) + 'static) {
    let ask = gtk::FileDialog::builder().title("Choose Photo Folder").modal(true).build();
    ask.set_initial_folder(Some(&gio::File::for_path(&ui.settings.borrow().folder)));
    let me = ui.clone();
    ask.select_folder(Some(&ui.window), gio::Cancellable::NONE, move |r| {
        let Some(path) = r.ok().and_then(|f| f.path()) else { return };
        me.settings.borrow_mut().folder = path.clone();
        me.settings.borrow().save();
        me.send_folder();
        then(&path);
    });
}

/// A folder as people write it: `~/Pictures/2025`.
pub fn short(dir: &std::path::Path) -> String {
    match dir.strip_prefix(glib::home_dir()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    }
}

/// Make an album (and put photos in it), or change one.
pub fn album(ui: &Rc<Ui>, old: Option<i64>, ids: Vec<i64>) {
    let was = old.and_then(|id| ui.state.borrow().album(id).cloned());
    let vertical = gtk::Orientation::Vertical;
    let body = gtk::Box::builder().orientation(vertical).spacing(16).margin_start(24).margin_end(24).margin_bottom(24).margin_top(4).build();
    let name = gtk::Entry::builder().placeholder_text("Summer 2027").activates_default(true).build();
    named(&name, "Name");
    name.set_text(was.as_ref().map_or("", |a| &a.name));
    let field = gtk::Box::builder().orientation(vertical).spacing(6).build();
    field.append(&words("Name", "name"));
    field.append(&name);
    let wrong = words("", "danger-text");
    wrong.set_visible(false);
    field.append(&wrong);
    body.append(&field);

    let group = Rc::new(std::cell::RefCell::new(was.as_ref().map_or(String::new(), |a| a.group.clone())));
    let groups = ui.state.borrow().groups.clone();
    if !groups.is_empty() {
        let field = gtk::Box::builder().orientation(vertical).spacing(6).build();
        field.append(&words("Group", "name"));
        let flow = Wrap::new(0);
        let mut first: Option<gtk::ToggleButton> = None;
        for g in std::iter::once(String::new()).chain(groups) {
            let label = if g.is_empty() { "No Group" } else { &g };
            let b = gtk::ToggleButton::builder().label(label).active(*group.borrow() == g).css_classes(["pickone"]).build();
            b.set_group(first.as_ref());
            first.get_or_insert(b.clone());
            let group = group.clone();
            b.connect_toggled(move |b| {
                if b.is_active() {
                    group.replace(g.clone());
                }
            });
            flow.add(&b);
        }
        field.append(&flow);
        body.append(&field);
    }

    // Not for one that finds its photos by itself, and there must be some.
    let lock = Rc::new(std::cell::Cell::new(false));
    let some = !ids.is_empty() || was.as_ref().is_some_and(|a| !a.photos.is_empty());
    if some && was.as_ref().is_none_or(|a| a.query.is_none()) {
        let list = card();
        let l = lock.clone();
        list.append(&row("Lock This Album", "Encrypts its photos and hides them until you type your PIN", Some(&switch("Lock This Album", false, move |on| l.set(on)))));
        body.append(&list);
    }

    let acts = gtk::Box::builder().spacing(8).margin_top(16).margin_bottom(16).margin_start(24).margin_end(24).build();
    let bar = adw::ToolbarView::builder().content(&body).build();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.add_bottom_bar(&acts);
    let title = if was.is_some() { "Edit Album" } else { "New Album" };
    let d = adw::Dialog::builder().title(title).content_width(440).child(&bar).build();
    let left = if let Some(a) = &was {
        let b = gtk::Button::builder().label("Delete Album").css_classes(["flat", "danger"]).build();
        let (me, id) = (ui.clone(), a.id);
        b.connect_clicked(glib::clone!(#[weak] d, move |_| {
            d.close();
            me.remove_album(id);
        }));
        b
    } else {
        let b = gtk::Button::builder().label("Cancel").build();
        b.connect_clicked(glib::clone!(#[weak] d, move |_| {
            d.close();
        }));
        b
    };
    left.set_hexpand(true);
    left.set_halign(if was.is_some() { gtk::Align::Start } else { gtk::Align::End });
    acts.append(&left);
    let done = gtk::Button::builder().label(if was.is_some() { "Save" } else { "Create" }).css_classes(["suggested-action"]).build();
    acts.append(&done);
    d.set_default_widget(Some(&done));

    let (me, own) = (ui.clone(), old);
    let check = glib::clone!(#[weak] done, #[weak] wrong, move |n: &gtk::Entry| {
        let text = n.text().trim().to_owned();
        let taken = me.state.borrow().albums.iter().any(|a| a.name == text && Some(a.id) != own);
        wrong.set_text("You have an album with this name.");
        wrong.set_visible(taken);
        done.set_sensitive(!text.is_empty() && !taken);
    });
    check(&name);
    name.connect_changed(check);
    let (me, n) = (ui.clone(), name.clone());
    done.connect_clicked(glib::clone!(#[weak] d, move |_| {
        let (name, group) = (n.text().trim().to_owned(), group.borrow().clone());
        let mut id = old;
        me.change(|l| {
            let a = match old {
                Some(a) => a,
                None => l.add_album(&name, None)?,
            };
            id = Some(a);
            l.edit_album(a, &name, &group)
        });
        d.close();
        if let (Some(id), true) = (id, lock.get()) {
            let mut all = ids.clone();
            all.extend(me.state.borrow().album(id).iter().flat_map(|a| a.photos.iter()));
            crate::locked::put(&me, all, Some((id, name)));
        } else if let (Some(id), false) = (id, ids.is_empty()) {
            me.to_album(id, ids.clone(), true);
        } else if let (Some(id), None) = (id, old) {
            me.go(Page::Album(id));
        }
    }));
    d.present(Some(&ui.window));
    name.grab_focus();
}

/// Make an album group, or change one.
pub fn group_name(ui: &Rc<Ui>, old: Option<String>) {
    let name = gtk::Entry::builder().placeholder_text("Work").activates_default(true).build();
    named(&name, "Name");
    name.set_text(old.as_deref().unwrap_or_default());
    let ask = adw::AlertDialog::builder().heading(if old.is_some() { "Edit Group" } else { "New Group" }).extra_child(&name).build();
    ask.add_response("cancel", "Cancel");
    if let Some(old) = old.clone() {
        ask.add_response("delete", "Delete Group");
        ask.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let me = ui.clone();
        ask.connect_response(Some("delete"), move |_, _| me.remove_group(old.clone()));
    }
    ask.add_response("save", if old.is_some() { "Save" } else { "Create" });
    ask.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    ask.set_default_response(Some("save"));
    ask.set_close_response("cancel");
    ask.set_response_enabled("save", old.is_some());
    let (me, a, own) = (ui.clone(), ask.downgrade(), old.clone());
    name.connect_changed(move |n| {
        let text = n.text().trim().to_owned();
        let taken = own.as_ref() != Some(&text) && me.state.borrow().groups.contains(&text);
        if let Some(a) = a.upgrade() {
            a.set_body(if taken { "You have a group with this name." } else { "" });
            a.set_response_enabled("save", !text.is_empty() && !taken);
        }
    });
    let (me, n) = (ui.clone(), name.clone());
    ask.connect_response(Some("save"), move |_, _| {
        let new = n.text().trim().to_owned();
        me.change(|l| match &old {
            Some(old) => l.rename_group(old, &new),
            None => l.add_group(&new),
        });
    });
    ask.present(Some(&ui.window));
    name.grab_focus();
}

/// Choose an album for photos, by name if there are many.
pub fn add_to_album(ui: &Rc<Ui>, ids: Vec<i64>) {
    if ids.is_empty() {
        return;
    }
    let vertical = gtk::Orientation::Vertical;
    let find = gtk::Entry::builder().placeholder_text("Search albums").primary_icon_name("system-search-symbolic").css_classes(["search"]).build();
    named(&find, "Search albums");
    let holder = gtk::Box::builder().orientation(vertical).build();
    let body = gtk::Box::builder().orientation(vertical).spacing(16).margin_start(24).margin_end(24).margin_bottom(24).margin_top(4).build();
    body.append(&find);
    body.append(&holder);
    let new = gtk::Button::builder().label("New Album…").halign(gtk::Align::End).margin_top(16).margin_bottom(16).margin_end(24).build();
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&body).build();
    let bar = adw::ToolbarView::builder().content(&scroll).build();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.add_bottom_bar(&new);
    let title = if ids.len() == 1 { "Add to Album".to_owned() } else { format!("Add {} to Album", ui.state.borrow().count(&ids)) };
    let d = adw::Dialog::builder().title(title).content_width(440).content_height(480).child(&bar).build();
    let (me, i) = (ui.clone(), ids.clone());
    new.connect_clicked(glib::clone!(#[weak] d, move |_| {
        d.close();
        album(&me, None, i.clone());
    }));
    let me = ui.clone();
    let fill = glib::clone!(#[weak] d, #[weak] holder, move |text: &str| {
        clear(&holder);
        let state = me.state.borrow();
        let hits: Vec<_> = state
            .albums
            .iter()
            .filter(|a| a.query.is_none() && (yaad_query::alike(text, &a.name) || yaad_query::alike(text, &a.group)))
            .collect();
        let locked = yaad_query::alike(text, "Locked Album");
        if hits.is_empty() && !locked {
            let l = words("No album has this name.", "dim");
            l.set_xalign(0.5);
            return holder.append(&l);
        }
        let list = card();
        for a in &hits {
            let inside = state.in_album(a);
            let b = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).build();
            let face = Slot::new(gtk::ContentFit::Cover);
            if let Some(i) = inside.first() {
                me.thumbs.show(&face, &i.key, (0, 0));
            }
            let size = gtk::Box::builder().width_request(36).height_request(36).build();
            let o = gtk::Overlay::builder().child(&size).overflow(gtk::Overflow::Hidden).css_classes(["face"]).build();
            o.add_overlay(&face.picture);
            b.append(&o);
            let t = gtk::Box::builder().orientation(vertical).hexpand(true).valign(gtk::Align::Center).build();
            t.append(&words(&a.name, "body"));
            let n = counted(inside.iter());
            t.append(&words(&if a.group.is_empty() { n } else { format!("{}, {n}", a.group) }, "sub"));
            b.append(&t);
            if ids.iter().all(|i| a.photos.contains(i)) {
                b.append(&gtk::Image::from_icon_name("yaad-check-symbolic"));
            }
            let row = gtk::ListBoxRow::builder().child(&b).build();
            named(&row, &format!("{}, {}", a.name, counted(inside.iter())));
            list.append(&row);
        }
        if locked {
            let r = row("Locked Album", "Encrypts them, and hides them from Photos, Search and Memories", Some(gtk::Image::from_icon_name("yaad-lock-symbolic").upcast_ref()));
            r.set_activatable(true);
            list.append(&r);
        }
        let to: Vec<i64> = hits.iter().map(|a| a.id).collect();
        let (me, ids) = (me.clone(), ids.clone());
        list.connect_row_activated(glib::clone!(#[weak] d, move |_, r| {
            d.close();
            match to.get(r.index() as usize) {
                Some(a) => me.to_album(*a, ids.clone(), true),
                None => crate::locked::put(&me, ids.clone(), None),
            }
        }));
        holder.append(&list);
    });
    fill("");
    find.connect_changed(move |f| fill(&f.text()));
    d.present(Some(&ui.window));
}

fn dialog(title: &str, width: i32, child: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let bar = adw::ToolbarView::new();
    bar.add_top_bar(&adw::HeaderBar::new());
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(child)
        .build();
    bar.set_content(Some(&scroll));
    adw::Dialog::builder().title(title).content_width(width).child(&bar).build()
}

pub fn shortcuts(ui: &Rc<Ui>) {
    let list = card();
    for (name, keys) in [
        ("Search", "Ctrl F"),
        ("Show or Hide the Sidebar", "F9"),
        ("Select Photos", "Ctrl S"),
        ("Select All", "Ctrl A"),
        ("Previous or Next Photo", "← →"),
        ("Favourite", "F"),
        ("Edit", "E"),
        ("Details", "I"),
        ("Move to Trash", "Delete"),
        ("Import Photos", "Ctrl I"),
        ("New Album", "Ctrl N"),
        ("Zoom In", "Ctrl +"),
        ("Zoom Out", "Ctrl −"),
        ("Preferences", "Ctrl ,"),
        ("Keyboard Shortcuts", "Ctrl ?"),
        ("Quit", "Ctrl Q"),
    ] {
        let b = gtk::Box::builder().spacing(4).build();
        let l = words(name, "body");
        l.set_hexpand(true);
        b.append(&l);
        for k in keys.split(' ') {
            b.append(&gtk::Label::builder().label(k).valign(gtk::Align::Center).css_classes(["keycap"]).build());
        }
        let row = gtk::ListBoxRow::builder().child(&b).activatable(false).build();
        named(&row, &format!("{name}, {keys}"));
        list.append(&row);
    }
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_start(24).margin_end(24).margin_top(4).margin_bottom(24).build();
    b.append(&list);
    dialog("Keyboard Shortcuts", 440, &b).present(Some(&ui.window));
}

pub fn about(ui: &Rc<Ui>) {
    let d = adw::AboutDialog::builder()
        .application_name("Yaad")
        .application_icon(crate::APP_ID)
        .developer_name("Taara")
        .version(env!("CARGO_PKG_VERSION"))
        .website("https://taara-apps.github.io")
        .license_type(gtk::License::Gpl30)
        .developers(["The Taara Apps contributors https://github.com/taara-apps/yaad/graphs/contributors"])
        .release_notes_version(env!("CARGO_PKG_VERSION"))
        .release_notes(NEWS)
        .comments("Keep your photos close.\n\nThis is an alpha version. Parts are missing, there are bugs, and an update may not be able to read an older library. Your photo files are not changed.")
        .issue_url("https://github.com/taara-apps/yaad/issues")
        .build();
    d.add_acknowledgement_section(Some("Typeface"), &["Lexend https://www.lexend.com"]);
    d.add_acknowledgement_section(
        Some("Maps and Places"),
        &[
            "GeoNames, names of places, CC BY 4.0 https://www.geonames.org",
            "Natural Earth, outlines of the world https://www.naturalearthdata.com",
            "OpenStreetMap contributors, street maps https://www.openstreetmap.org/copyright",
        ],
    );
    d.present(Some(&ui.window));
    support(&d);
}

/// "Support Taara", under "Report an Issue". The dialog has no place for it,
/// so it goes in the dialog's own list, or among the details.
fn support(d: &adw::AboutDialog) {
    fn find(w: &gtk::Widget, title: &str) -> Option<gtk::Widget> {
        if w.downcast_ref::<adw::PreferencesRow>().is_some_and(|r| r.title().replace('_', "") == title) {
            return Some(w.clone());
        }
        children(w).iter().find_map(|w| find(w, title))
    }
    let issue = find(d.upcast_ref(), "Report an Issue");
    let Some(list) = issue.and_then(|r| r.parent()).and_downcast::<gtk::ListBox>() else {
        return d.add_link("Support Taara", DONATE);
    };
    let row = adw::ActionRow::builder().title("Support Taara").activatable(true).tooltip_text(DONATE).build();
    row.add_suffix(&gtk::Image::from_icon_name("yaad-link-symbolic"));
    row.connect_activated(|r| {
        let on = r.root().and_downcast::<gtk::Window>();
        gtk::UriLauncher::new(DONATE).launch(on.as_ref(), gio::Cancellable::NONE, |_| ());
    });
    list.append(&row);
}

pub const DONATE: &str = "https://ko-fi.com/taaraapps";

/// What is new in this version, for About.
const NEWS: &str = "<p>The first version. It has:</p>\
    <ul>\
    <li>A timeline of your photos by year, month or day</li>\
    <li>Albums, album groups, and smart albums that fill themselves</li>\
    <li>Search by date, season, colour, folder or name</li>\
    <li>JPEG, HEIC, AVIF and camera RAW, with a RAW and its JPEG as one photo</li>\
    <li>Videos and Live Photos</li>\
    <li>Places on a map that works offline, and a way to correct the date and the place</li>\
    <li>Memories of your trips, days and people, and birthdays</li>\
    <li>Clean Up, for copies, similar shots, blurry photos and old screenshots</li>\
    <li>People: the faces in your photos in groups, once you download what finds them</li>\
    <li>Search in your own words, such as “dog in the snow”, with a download too</li>\
    <li>An editor for copies of photos and videos: colours, crop, marks, and a way to remove objects</li>\
    <li>Models that you add yourself, for tags, captions and text</li>\
    </ul>";

// ------------------------------------------------------------ preferences

/// What a screen reader says for something that has no words of its own.
pub fn named(what: &impl IsA<gtk::Accessible>, name: &str) {
    what.update_property(&[gtk::accessible::Property::Label(name)]);
}

/// A setting: what it is, a line about it, and the control.
pub fn row(name: &str, about: &str, control: Option<&gtk::Widget>) -> gtk::ListBoxRow {
    let b = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).build();
    let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
    t.append(&words(name, "setting"));
    if !about.is_empty() {
        t.append(&words(about, "sub"));
    }
    b.append(&t);
    if let Some(c) = control {
        c.set_valign(gtk::Align::Center);
        b.append(c);
    }
    // The name is what the search in Preferences looks at.
    let row = gtk::ListBoxRow::builder().child(&b).activatable(false).name(format!("{name}\n{about}")).css_classes(["set"]).build();
    named(&row, name);
    row
}

pub fn switch(name: &str, on: bool, f: impl Fn(bool) + 'static) -> gtk::Widget {
    let s = gtk::Switch::builder().active(on).build();
    s.update_property(&[gtk::accessible::Property::Label(name)]);
    s.connect_active_notify(move |s| f(s.is_active()));
    s.upcast()
}

pub fn group(page: &gtk::Box, title: &str) -> gtk::ListBox {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    b.append(&words(title, "heading"));
    let list = card();
    b.append(&list);
    page.append(&b);
    list
}

/// A line to slide along, 0 to 100. `then` runs when it has stopped moving.
pub fn slider(ui: &Rc<Ui>, name: &str, now: f64, set: fn(&mut Settings, f64), then: fn(&Rc<Ui>)) -> gtk::Widget {
    let line = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 5.0);
    line.set_value(now);
    line.set_width_request(180);
    line.set_draw_value(false);
    named(&line, name);
    let (me, waits) = (ui.clone(), Rc::new(Cell::new(0u32)));
    line.connect_value_changed(move |l| {
        set(&mut me.settings.borrow_mut(), l.value());
        let mine = waits.get() + 1;
        waits.set(mine);
        let (me, waits) = (me.clone(), waits.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
            if waits.get() == mine {
                me.settings.borrow().save();
                then(&me);
            }
        });
    });
    line.upcast()
}

/// The pages of Preferences, in order.
const TABS: [(&str, &str); 5] = [
    ("General", "yaad-general-symbolic"),
    ("Smart Features", "yaad-smart-symbolic"),
    ("Models", "yaad-models-symbolic"),
    ("Privacy", "yaad-lock-symbolic"),
    ("Advanced", "yaad-size-symbolic"),
];
const MODELS: usize = 2;
const PRIVACY: usize = 3;

/// What people type for a setting that has another name.
const ALSO: [(&str, &str); 21] = [
    ("Clean Up", "duplicates copies blurry similar screenshots space"),
    ("Memories", "stories trips birthday slideshow"),
    ("Use the Internet", "online network offline web map streets updates download models"),
    ("Detailed Street Maps", "internet osm openstreetmap streets"),
    ("Places", "map location gps geo where"),
    ("Search in Your Own Words", "smart semantic meaning sentence siglip words"),
    ("People", "faces names persons family group recognition"),
    ("Check for Updates Automatically", "internet online network version"),
    ("Style", "dark mode light theme appearance colour color"),
    ("Watch for New Photos", "import folder"),
    ("Save Labels With Photos", "xmp sidecar metadata export names tags places darktable digikam lightroom"),
    ("Fuzzy Search", "spelling typo mistakes"),
    ("Only When Plugged In", "battery power charger"),
    ("What Yaad Has Learned", "data privacy delete"),
    ("Remove Location", "gps privacy share place"),
    ("PIN", "locked album password private hidden vault secret"),
    ("Blur Faces", "privacy share people hide"),
    ("Things", "tags labels"),
    ("Add a Model", "install"),
    ("Pause When Hot", "temperature heat cool fan warm noise"),
    ("Automatic", "power speed performance processor cores memory slow fast"),
];

struct Prefs {
    ui: Rc<Ui>,
    page: gtk::Box,
    title: adw::WindowTitle,
    find: gtk::SearchEntry,
    tabs: gtk::Box,
    /// Set while the search is changed from here, not by a person.
    quiet: Cell<bool>,
    tab: Cell<usize>,
    /// The model job that is open, on the page of the models.
    job: Cell<Option<usize>>,
}

/// Opens a page of Preferences, and a job on the page of the models.
type Go = Rc<dyn Fn(usize, Option<usize>)>;

impl Prefs {
    fn fill(self: &Rc<Self>, tab: usize, page: &gtk::Box, job: Option<usize>) {
        let me = self.clone();
        let go: Go = Rc::new(move |tab, job| {
            let me = me.clone();
            // Not while the button that asked for it is still busy.
            glib::idle_add_local_once(move || {
                // What has the focus goes away: without this, Escape does too.
                me.page.set_focusable(true);
                me.page.grab_focus();
                me.go(tab, job);
            });
        });
        match tab {
            0 => fill_general(&self.ui, page),
            1 => fill_smart(&self.ui, page, &go),
            MODELS => fill_models(&self.ui, page, job, &go),
            3 => fill_privacy(&self.ui, page, &go),
            _ => fill_advanced(&self.ui, page),
        }
    }

    fn go(self: &Rc<Self>, tab: usize, job: Option<usize>) {
        self.tab.set(tab);
        self.job.set(job);
        self.quiet.set(true);
        self.find.set_text("");
        self.quiet.set(false);
        self.show();
    }

    fn show(self: &Rc<Self>) {
        self.ui.learned.borrow_mut().clear();
        self.ui.fetching.take();
        clear(&self.page);
        let typed = self.find.text().trim().to_lowercase();
        for (n, b) in children(&self.tabs).iter().enumerate() {
            let here = typed.is_empty() && n == self.tab.get();
            b.set_css_classes(if here { &["on"] } else { &[] });
        }
        if typed.is_empty() {
            self.title.set_title(TABS[self.tab.get()].0);
            self.fill(self.tab.get(), &self.page, self.job.get());
        } else {
            self.title.set_title("Search");
            self.found(&typed);
        }
    }

    /// The settings that fit what was typed, under the name of their page.
    fn found(self: &Rc<Self>, typed: &str) {
        for (tab, (name, _)) in TABS.iter().enumerate() {
            let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
            self.fill(tab, &page, None);
            let mut any = false;
            for part in children(&page) {
                let mut here = false;
                for piece in children(&part) {
                    let Some(list) = piece.downcast_ref::<gtk::ListBox>() else {
                        piece.set_visible(false);
                        continue;
                    };
                    for row in children(list) {
                        let fits = fits(typed, &row.widget_name());
                        row.set_visible(fits);
                        if fits && !here {
                            row.add_css_class("lead");
                        }
                        here |= fits;
                    }
                }
                part.set_visible(here);
                any |= here;
            }
            if any {
                page.prepend(&words(name, "heading"));
                self.page.append(&page);
            }
        }
        if self.page.first_child().is_none() {
            let none = adw::StatusPage::builder()
                .icon_name("system-search-symbolic")
                .title("No Settings Found")
                .description("Try another word.")
                .css_classes(["compact"])
                .build();
            self.page.append(&none);
        }
    }
}

/// Does a setting, "its name, a line, about it", fit what was typed?
fn fits(typed: &str, setting: &str) -> bool {
    let (name, about) = setting.split_once('\n').unwrap_or((setting, ""));
    let also = ALSO.iter().find(|a| a.0 == name).map_or("", |a| a.1);
    yaad_query::alike(typed, name)
        || typed.split_whitespace().all(|w| also.split(' ').any(|v| v.starts_with(w)))
        || (typed.chars().count() > 2 && about.to_lowercase().contains(typed))
}

pub fn preferences(ui: &Rc<Ui>) {
    open(ui, 0);
}

/// The page with "Use the Internet".
pub fn privacy(ui: &Rc<Ui>) {
    open(ui, PRIVACY);
}

fn open(ui: &Rc<Ui>, tab: usize) {
    let vertical = gtk::Orientation::Vertical;
    let find = gtk::SearchEntry::builder().placeholder_text("Search settings").css_classes(["find"]).build();
    named(&find, "Search settings");
    find.set_width_chars(5);
    find.set_max_width_chars(10);
    let tabs = gtk::Box::builder()
        .orientation(vertical)
        .spacing(4)
        .valign(gtk::Align::Center)
        .css_classes(["tabs"])
        .build();
    for (name, icon) in TABS {
        let b = gtk::Box::builder().spacing(12).build();
        b.append(&gtk::Image::from_icon_name(icon));
        b.append(&gtk::Label::new(Some(name)));
        tabs.append(&gtk::Button::builder().child(&b).build());
    }
    let page = gtk::Box::builder().orientation(vertical).spacing(24).margin_start(24).margin_end(24).margin_top(4).margin_bottom(32).build();
    let title = adw::WindowTitle::new("", "");
    let side = gtk::Box::builder().orientation(vertical).width_request(192).spacing(12).margin_start(20).margin_top(12).build();
    let top = gtk::Box::builder().orientation(vertical).margin_start(16).margin_end(16).build();
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&page).build();
    let body = gtk::Box::builder().orientation(vertical).build();
    body.append(&top);
    body.append(&scroll);
    let header = adw::HeaderBar::new();
    let bar = adw::ToolbarView::builder().content(&body).hexpand(true).build();
    bar.add_top_bar(&header);
    let whole = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    whole.append(&side);
    whole.append(&bar);

    let across = gtk::ScrolledWindow::builder()
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hscrollbar_policy(gtk::PolicyType::External)
        .hexpand(true)
        .build();
    header.set_title_widget(Some(&title));
    side.append(&find);
    side.append(&tabs);

    let me = Rc::new(Prefs {
        ui: ui.clone(), page, title, find, tabs,
        quiet: Cell::default(), tab: Cell::default(), job: Cell::default(),
    });
    for (n, b) in children(&me.tabs).iter().filter_map(|w| w.downcast_ref::<gtk::Button>()).enumerate() {
        let p = me.clone();
        b.connect_clicked(move |_| p.go(n, None));
    }
    let p = me.clone();
    me.find.connect_search_changed(move |_| {
        if !p.quiet.get() {
            p.show();
        }
    });
    me.go(tab, None);

    let d = adw::Dialog::builder().title("Preferences").content_width(760).content_height(600).child(&whole).build();
    d.set_size_request(340, 240);
    // On phones the pages go in the bar, where they can be moved sideways,
    // and the search goes over the page.
    let place = {
        let (me, d) = (me.clone(), d.downgrade());
        Rc::new(move |phone: bool| {
            let Some(d) = d.upgrade() else { return };
            if phone != side.is_visible() {
                return;
            }
            side.set_visible(!phone);
            for w in children(&me.tabs) {
                if let Some(icon) = w.first_child().and_then(|b| b.first_child()) {
                    icon.set_visible(!phone);
                }
            }
            let edge = if phone { 16 } else { 24 };
            me.page.set_margin_start(edge);
            me.page.set_margin_end(edge);
            top.set_margin_bottom(if phone { 16 } else { 0 });
            d.set_content_height(if phone { 740 } else { 600 });
            if phone {
                side.remove(&me.find);
                side.remove(&me.tabs);
                me.tabs.set_orientation(gtk::Orientation::Horizontal);
                top.append(&me.find);
                across.set_child(Some(&me.tabs));
                header.set_title_widget(Some(&across));
            } else {
                top.remove(&me.find);
                across.set_child(gtk::Widget::NONE);
                me.tabs.set_orientation(gtk::Orientation::Vertical);
                side.append(&me.find);
                side.append(&me.tabs);
                header.set_title_widget(Some(&me.title));
            }
        })
    };
    place(ui.room.get() == Room::Phone);
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 599px").expect("a condition"));
    // Not while the dialog changes its size: see `place_groups`.
    let p = place.clone();
    narrow.connect_apply(move |_| {
        let p = p.clone();
        glib::idle_add_local_once(move || p(true));
    });
    narrow.connect_unapply(move |_| {
        let p = place.clone();
        glib::idle_add_local_once(move || p(false));
    });
    d.add_breakpoint(narrow);
    let p = me.clone();
    me.find.connect_stop_search(glib::clone!(#[weak] d, move |f| {
        if f.text().is_empty() {
            d.close();
        } else {
            f.set_text("");
        }
    }));
    d.connect_closed(move |_| {
        p.ui.learned.borrow_mut().clear();
        p.ui.fetching.take();
        // The page holds what holds the page.
        clear(&p.page);
    });
    d.present(Some(&ui.window));
}

fn children(of: &impl IsA<gtk::Widget>) -> Vec<gtk::Widget> {
    std::iter::successors(of.first_child(), |w| w.next_sibling()).collect()
}

fn fill_general(ui: &Rc<Ui>, page: &gtk::Box) {
    let look = group(page, "Appearance");
    let styles = gtk::Box::builder().css_classes(["segments"]).build();
    let mut first: Option<gtk::ToggleButton> = None;
    for (name, id) in [("System", "system"), ("Light", "light"), ("Dark", "dark")] {
        let b = gtk::ToggleButton::builder().label(name).active(ui.settings.borrow().style == id).build();
        b.set_group(first.as_ref());
        first.get_or_insert(b.clone());
        let me = ui.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                me.settings.borrow_mut().style = id.into();
                me.settings.borrow().save();
                crate::look::style(id);
            }
        });
        styles.append(&b);
    }
    look.append(&row("Style", "Light or dark, or as the system is set", Some(styles.upcast_ref())));
    let (stack, watch) = (ui.settings.borrow().stack, ui.settings.borrow().watch);
    let me = ui.clone();
    let s = switch("Group Similar Photos", stack, move |on| {
        me.settings.borrow_mut().stack = on;
        me.settings.borrow().save();
        me.reload();
    });
    look.append(&row("Group Similar Photos", "Shows the best one, with a count", Some(&s)));

    let library = group(page, "Library");
    fn folder_row(ui: &Rc<Ui>, list: &gtk::ListBox) {
        if let Some(old) = list.row_at_index(0).filter(|_| list.row_at_index(1).is_some()) {
            list.remove(&old);
        }
        let folder = ui.settings.borrow().folder.clone();
        let name = short(&folder);
        let change = gtk::Button::builder().label("Change…").build();
        let (me, l) = (ui.clone(), list.clone());
        change.connect_clicked(move |_| {
            let (me2, l) = (me.clone(), l.clone());
            choose_folder(&me, move |_| folder_row(&me2, &l));
        });
        let n = counted(ui.state.borrow().live());
        list.prepend(&row(&name, &n, Some(change.upcast_ref())));
    }
    let me = ui.clone();
    let s = switch("Watch for New Photos", watch, move |on| {
        me.settings.borrow_mut().watch = on;
        me.settings.borrow().save();
        me.send_folder();
    });
    library.append(&row("Watch for New Photos", "Adds photos when they arrive in the folder", Some(&s)));
    let me = ui.clone();
    let labels = ui.settings.borrow().labels;
    let s = switch("Save Labels With Photos", labels, move |on| {
        me.settings.borrow_mut().labels = on;
        me.settings.borrow().save();
        me.labels_soon();
    });
    library.append(&row("Save Labels With Photos", "Writes names, tags and places to XMP files that other apps can read", Some(&s)));
    // `folder_row` takes the first of two rows out before it adds one.
    library.prepend(&row("", "", None));
    folder_row(ui, &library);
}

fn fill_smart(ui: &Rc<Ui>, page: &gtk::Box, go: &Go) {
    let find = group(page, "Find");
    let to = go.clone();
    let scenes = crate::get::switch(ui, "Search in Your Own Words", crate::sense::JOB, move || to(MODELS, Some(SEARCH)));
    find.append(&row("Search in Your Own Words", "“Dog in the snow” finds the photo. It happens on this computer.", Some(&scenes)));
    let fuzzy = ui.settings.borrow().fuzzy;
    let me = ui.clone();
    let s = switch("Fuzzy Search", fuzzy, move |on| {
        me.settings.borrow_mut().fuzzy = on;
        me.settings.borrow().save();
        me.later();
    });
    find.append(&row("Fuzzy Search", "Finds “montain” as “mountain”", Some(&s)));

    let enjoy = group(page, "Enjoy and Tidy");
    let memories = ui.settings.borrow().memories;
    let me = ui.clone();
    let s = switch("Memories", memories, move |on| {
        me.settings.borrow_mut().memories = on;
        me.settings.borrow().save();
        me.later();
    });
    enjoy.append(&row("Memories", "Makes short stories of your trips, days and people", Some(&s)));

    let clean = ui.settings.borrow().clean;
    let me = ui.clone();
    let s = switch("Clean Up", clean, move |on| {
        me.settings.borrow_mut().clean = on;
        me.settings.borrow().save();
        me.later();
    });
    enjoy.append(&row("Clean Up", "Finds similar, blurry and old photos", Some(&s)));

    let learning = group(page, "Learning");
    let to = go.clone();
    let people = crate::get::switch(ui, "People", crate::eyes::JOB, move || to(MODELS, Some(PEOPLE)));
    learning.append(&row("People", "Groups faces so that you can name them. It happens on this computer.", Some(&people)));
    let places = ui.settings.borrow().places;
    let me = ui.clone();
    let s = switch("Places", places, move |on| {
        me.settings.borrow_mut().places = on;
        me.settings.borrow().save();
        me.reload();
    });
    learning.append(&row("Places", "Shows photos on a map, and says what each place is called. It happens on this computer.", Some(&s)));
    let change = gtk::Button::builder().label("Change…").build();
    let go = go.clone();
    change.connect_clicked(move |_| go(MODELS, None));
    learning.append(&row("Models", "Choose what reads your photos", Some(change.upcast_ref())));
    let plugged = ui.settings.borrow().plugged;
    let me = ui.clone();
    let s = switch("Only When Plugged In", plugged, move |on| {
        me.settings.borrow_mut().plugged = on;
        me.settings.borrow().save();
        me.send_models();
    });
    learning.append(&row("Only When Plugged In", "Models read new photos when the charger is in", Some(&s)));
    let forget = gtk::Button::builder().label("Delete").css_classes(["danger"]).build();
    let me = ui.clone();
    let on = [people, scenes].map(|w| w.downcast::<gtk::Switch>().ok());
    forget.connect_clicked(move |b| {
        let ask = adw::AlertDialog::builder()
            .heading("Delete What Yaad Has Learned?")
            .body("All tags, captions and text go, and what search knows about your photos. So do all faces, and the names you gave to people. The models are turned off, and have to read every photo again. Your photos stay.")
            .build();
        ask.add_responses(&[("cancel", "Cancel"), ("delete", "Delete")]);
        ask.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        ask.set_close_response("cancel");
        let (me, button, on) = (me.clone(), b.clone(), on.clone());
        ask.connect_response(Some("delete"), move |_, _| {
            // Off first: otherwise they would start again at once.
            me.settings.borrow_mut().jobs.clear();
            me.settings.borrow().save();
            me.send_models();
            me.work.forget(None);
            me.work.forget_faces();
            on.iter().flatten().for_each(|s| s.set_active(false));
            button.set_label("Deleted");
        });
        ask.present(Some(b));
    });
    learning.append(&row(
        "What Yaad Has Learned",
        "Deletes tags, captions, text, faces, names and what search knows, and turns the models off. Your photos stay.",
        Some(forget.upcast_ref()),
    ));
}

// ----------------------------------------------------------- privacy

/// One switch for all of it, and what it lets through.
fn fill_privacy(ui: &Rc<Ui>, page: &gtk::Box, go: &Go) {
    let list = group(page, "Internet");
    let (on, streets, updates) = {
        let s = ui.settings.borrow();
        (s.internet, s.streets, s.updates)
    };
    let me = ui.clone();
    let map = switch("Detailed Street Maps", streets, move |on| {
        me.settings.borrow_mut().streets = on;
        me.settings.borrow().save();
        if !on {
            // What was downloaded says where somebody has looked.
            crate::map::trim(0);
        }
        me.later();
    });
    let me = ui.clone();
    let update = switch(crate::updates::AUTO, updates, move |on| {
        me.settings.borrow_mut().updates = on;
        me.settings.borrow().save();
    });
    let below = [map.clone(), update.clone()];
    below.iter().for_each(|w| w.set_sensitive(on));
    let me = ui.clone();
    let all = switch("Use the Internet", on, move |on| {
        me.settings.borrow_mut().internet = on;
        me.settings.borrow().save();
        below.iter().for_each(|w| w.set_sensitive(on));
        me.later();
    });
    list.append(&row("Use the Internet", "Yaad works without it. While this is off, nothing is downloaded: no models, maps or news of updates.", Some(&all)));
    list.append(&row("Detailed Street Maps", "Downloads the map of the places you look at. openstreetmap.org sees which part of the map that is, and your IP address, but not your photos.", Some(&map)));
    list.append(&row(crate::updates::AUTO, crate::updates::AUTO_ABOUT, Some(&update)));
    crate::share::rows(ui, &group(page, "When You Share"));
    if crate::locked::vault(ui).is_some() {
        let change = gtk::Button::builder().label("Change…").valign(gtk::Align::Center).build();
        let me = ui.clone();
        change.connect_clicked(move |_| crate::locked::change_password(&me));
        group(page, "Locked Album").append(&row("PIN", "Opens the locked album. Nobody can reset it.", Some(change.upcast_ref())));
    }
    let go = go.clone();
    ui.fetching.replace(Some(Box::new(move || go(PRIVACY, None))));
}

// ---------------------------------------------------------- advanced

/// How hard the models may work: Yaad's choice for this computer, or a person's.
fn fill_advanced(ui: &Rc<Ui>, page: &gtk::Box) {
    use yaad_choose::{Computer, Level};
    let c = Computer::here();
    let own = Level::of(&c);
    let uses = |l: Level| match l.threads(&c) {
        1 => "1 processor core".to_owned(),
        n => format!("{n} processor cores"),
    };
    let gb = (c.memory as f64 / f64::from(1 << 30)).round();
    let chose = if own == Level::Off { "Light".to_owned() } else { format!("{own:?}") };
    let choices = [
        ("auto", "Automatic", format!("Yaad chose {chose} for this computer: {} cores, {gb} GB of memory", c.hands)),
        ("light", "Light", format!("For 8 GB of memory or less. Uses {}.", uses(Level::Light))),
        ("standard", "Standard", format!("For most computers. Uses {}.", uses(Level::Standard))),
        ("best", "Best", format!("For a strong computer. Uses {}.", uses(Level::Best))),
    ];
    let list = group(page, "Power for Models");
    let now = ui.settings.borrow().power.clone();
    let now = if choices.iter().any(|c| c.0 == now) { now } else { "auto".into() };
    let mut first: Option<gtk::CheckButton> = None;
    for (key, name, about) in choices {
        let radio = gtk::CheckButton::builder().active(now == key).css_classes(["choice"]).build();
        radio.set_group(first.as_ref());
        first.get_or_insert(radio.clone());
        radio.update_property(&[gtk::accessible::Property::Label(name)]);
        let me = ui.clone();
        radio.connect_toggled(move |r| {
            if r.is_active() {
                me.settings.borrow_mut().power = key.into();
                me.settings.borrow().save();
                me.send_models();
            }
        });
        list.append(&row(name, &about, Some(radio.upcast_ref())));
    }
    let note = words("This is for the ONNX models that you add. A model that is a program decides for itself.", "sub");
    note.set_margin_start(16);
    note.set_margin_end(16);
    if let Some(b) = list.parent().and_downcast::<gtk::Box>() {
        b.append(&note);
    }

    let me = ui.clone();
    let cool = switch("Pause When Hot", ui.settings.borrow().cool, move |on| {
        me.settings.borrow_mut().cool = on;
        me.settings.borrow().save();
        me.send_models();
    });
    let about = match yaad_choose::Heat::here() {
        Some(h) => format!("Models wait when the processor is at {:.0} °C or more. It’s at {:.0} °C now.", h.hot, h.now),
        None => "This computer doesn’t tell Yaad how warm it is, so models don’t wait".to_owned(),
    };
    group(page, "Temperature").append(&row("Pause When Hot", &about, Some(&cool)));
}

// ------------------------------------------------------------ models

/// What a model can be chosen for: its key in the settings, its name, what
/// it does, and what a model has to be able to do.
const JOBS: [(&str, &str, &str, Does); 3] = [
    ("things", "Things", "Names what is in each photo", Does::Tags),
    ("text", "Text in Photos", "Reads receipts, notes and signs", Does::Text),
    ("captions", "Captions", "Describes each photo in a sentence", Does::Caption),
];
/// The pages of the networks that Yaad can download.
const PEOPLE: usize = JOBS.len();
const SEARCH: usize = JOBS.len() + 1;
const OBJECTS: usize = JOBS.len() + 2;

/// Every model that can be chosen.
pub fn models(s: &Settings) -> Vec<Pack> {
    let mut all = yaad_models::installed(&models_dir()).0;
    all.extend(Pack::server(&s.server, &s.server_model));
    all
}

/// All the jobs, or one job and its models.
fn fill_models(ui: &Rc<Ui>, page: &gtk::Box, job: Option<usize>, go: &Go) {
    let go = go.clone();
    let again = move |job| go(MODELS, job);
    let all = models(&ui.settings.borrow());
    match job {
        None => every_job(ui, page, &all, again),
        Some(PEOPLE) => {
            page.append(&to_all(again.clone()));
            crate::people::fill(ui, page, move || again(Some(PEOPLE)));
        }
        Some(SEARCH) => {
            page.append(&to_all(again.clone()));
            crate::sense::fill(ui, page, move || again(Some(SEARCH)));
        }
        Some(OBJECTS) => {
            page.append(&to_all(again.clone()));
            crate::get::choices(ui, page, "Objects", crate::erase::JOB, "The editor can’t remove objects or copy a subject.", {
                let again = again.clone();
                move || again(Some(OBJECTS))
            });
            if !yaad_models::has_runtime() {
                page.append(&words("This needs ONNX Runtime, which isn’t on this computer.", "danger-text"));
            }
            crate::get::on_disk(ui, page, crate::erase::JOB, "Removes the download. Your edited copies stay.", move || again(Some(OBJECTS)));
        }
        Some(job) => one_job(ui, page, &all, job, again),
    }
}

fn every_job(ui: &Rc<Ui>, page: &gtk::Box, all: &[Pack], again: impl Fn(Option<usize>) + Clone + 'static) {
    let list = group(page, "Model for Each Job");
    let sets = [
        ("Search", crate::sense::JOB, "Understands the words that you type", SEARCH),
        ("People", crate::eyes::JOB, "Finds faces and puts them in groups", PEOPLE),
        ("Objects", crate::erase::JOB, "Finds what the editor can remove", OBJECTS),
    ];
    for (name, job, about, to) in sets {
        let change = gtk::Button::builder().label("Change…").build();
        named(&change, &format!("Change {name}"));
        let go = again.clone();
        change.connect_clicked(move |_| go(Some(to)));
        let now = crate::get::chosen(&ui.settings.borrow(), job).map_or("Off", |s| s.name);
        list.append(&row(name, &format!("{now}. {about}."), Some(change.upcast_ref())));
    }
    for (n, (key, name, about, _)) in JOBS.iter().enumerate() {
        let now = ui.settings.borrow().jobs.get(*key).and_then(|id| all.iter().find(|m| m.id == *id)).map_or("Off", |m| &m.name).to_owned();
        let change = gtk::Button::builder().label("Change…").build();
        change.update_property(&[gtk::accessible::Property::Label(&format!("Change {name}"))]);
        let again = again.clone();
        change.connect_clicked(move |_| again(Some(n)));
        list.append(&row(name, &format!("{now}. {about}."), Some(change.upcast_ref())));
    }
    let note = "Yaad comes without models and works without them. The models you add run on this computer.";
    let now = words(note, "sub");
    now.set_margin_start(16);
    now.set_margin_end(16);
    let show = {
        let now = now.clone();
        move |doing: &str| now.set_text(if doing.is_empty() { note } else { doing })
    };
    show(&ui.learning.borrow());
    ui.learned.borrow_mut().push(Box::new(show));
    if let Some(b) = list.parent().and_downcast::<gtk::Box>() {
        b.append(&now);
    }

    let mine: Vec<_> = all.iter().filter(|m| m.id != yaad_models::SERVER).collect();
    let bad = yaad_models::installed(&models_dir()).1;
    let own = group(page, "Your Models");
    for m in mine {
        let bin = gtk::Button::builder().label("Remove").build();
        bin.update_property(&[gtk::accessible::Property::Label(&format!("Remove {}", m.name))]);
        let (me, id, again) = (ui.clone(), m.id.clone(), again.clone());
        bin.connect_clicked(move |_| {
            me.settings.borrow_mut().jobs.retain(|_, x| *x != id);
            me.settings.borrow().save();
            me.send_models();
            me.work.forget(Some(&id));
            if let Err(e) = yaad_models::remove(&id, &models_dir()) {
                tell(&me, "The Model Couldn’t Be Removed", &e);
            }
            again(None);
        });
        own.append(&row(&m.name, &line(m), Some(bin.upcast_ref())));
    }
    for (name, why) in bad {
        own.append(&row(&name, &why, None));
    }
    own.append(&add_row(ui, again.clone(), None));

    let reset = group(page, "Reset");
    let read = gtk::Button::builder().label("Read Again").build();
    let me = ui.clone();
    read.connect_clicked(move |b| {
        me.work.forget(None);
        b.set_sensitive(false);
    });
    reset.append(&row("Read All Photos Again", "Use this when a model has changed", Some(read.upcast_ref())));
}

fn line(m: &Pack) -> String {
    let program = if m.is_program() { " It runs as a program on this computer." } else { "" };
    format!("{}{program}", m.about).trim().to_owned()
}

fn add_row(ui: &Rc<Ui>, again: impl Fn(Option<usize>) + Clone + 'static, job: Option<usize>) -> gtk::ListBoxRow {
    let add = gtk::Button::builder().label("Add…").build();
    let me = ui.clone();
    add.connect_clicked(move |_| {
        let again = again.clone();
        add_model(&me, move || again(job));
    });
    row("Add a Model", "Choose the folder of a model that you trust", Some(add.upcast_ref()))
}

fn to_all(again: impl Fn(Option<usize>) + 'static) -> gtk::Button {
    let back = gtk::Box::builder().spacing(8).build();
    back.append(&gtk::Image::from_icon_name("yaad-back-symbolic"));
    back.append(&gtk::Label::new(Some("All Models")));
    let back = gtk::Button::builder().child(&back).css_classes(["flat"]).halign(gtk::Align::Start).build();
    back.connect_clicked(move |_| again(None));
    back
}

fn one_job(ui: &Rc<Ui>, page: &gtk::Box, all: &[Pack], job: usize, again: impl Fn(Option<usize>) + Clone + 'static) {
    let (key, name, _, does) = JOBS[job];
    page.append(&to_all(again.clone()));

    let list = group(page, name);
    let now = ui.settings.borrow().jobs.get(key).cloned().filter(|id| all.iter().any(|m| m.id == *id));
    let mut first: Option<gtk::CheckButton> = None;
    let off = match key {
        "captions" => "No captions. Search still works.",
        "text" => "Yaad does not read text in photos.",
        _ => "Search uses dates, colours and file names.",
    };
    let server = all.iter().filter(|m| m.id == yaad_models::SERVER);
    let choices = all
        .iter()
        .filter(|m| m.id != yaad_models::SERVER && m.does.contains(&does))
        .chain(server)
        .map(|m| (Some(m.id.clone()), m.name.clone(), line(m)))
        .chain([(None, "Off".to_owned(), off.to_owned())]);
    for (id, name, about) in choices {
        let radio = gtk::CheckButton::builder().active(now == id).css_classes(["choice"]).build();
        radio.set_group(first.as_ref());
        first.get_or_insert(radio.clone());
        radio.update_property(&[gtk::accessible::Property::Label(&name)]);
        let (me, again) = (ui.clone(), again.clone());
        radio.connect_toggled(move |r| {
            if !r.is_active() {
                return;
            }
            {
                let mut s = me.settings.borrow_mut();
                match &id {
                    Some(id) => s.jobs.insert(key.into(), id.clone()),
                    None => s.jobs.remove(key),
                };
                s.save();
            }
            me.send_models();
            // What the new model already said can be shown at once.
            me.reload();
            again(Some(job));
        });
        list.append(&row(&name, &about, Some(radio.upcast_ref())));
    }
    if now.as_deref() == Some(yaad_models::SERVER) || !all.iter().any(|m| m.id == yaad_models::SERVER) {
        for (n, (label, about)) in [
            ("Server Address", "Ollama and other local servers"),
            ("Model Name", "Leave it empty to use the server’s first model"),
        ]
        .into_iter()
        .enumerate()
        {
            let entry = gtk::Entry::builder().width_chars(22).build();
            entry.update_property(&[gtk::accessible::Property::Label(label)]);
            {
                let s = ui.settings.borrow();
                entry.set_text(if n == 0 { &s.server } else { &s.server_model });
                entry.set_placeholder_text(Some(if n == 0 { "http://localhost:11434" } else { "llava" }));
            }
            let line = row(label, about, Some(entry.upcast_ref()));
            let me = ui.clone();
            let save = move |e: &gtk::Entry| {
                let text = e.text().trim().to_owned();
                if n == 0 && let Err(why) = Pack::server(&text, "") {
                    e.add_css_class("error");
                    return e.set_tooltip_text(Some(&why));
                }
                e.remove_css_class("error");
                e.set_tooltip_text(None);
                {
                    let mut s = me.settings.borrow_mut();
                    let old = if n == 0 { &mut s.server } else { &mut s.server_model };
                    if *old == text {
                        return;
                    }
                    *old = text;
                    s.save();
                }
                me.send_models();
            };
            let leave = gtk::EventControllerFocus::new();
            leave.connect_leave(glib::clone!(#[weak] entry, #[strong] save, move |_| save(&entry)));
            entry.add_controller(leave);
            entry.connect_activate(save);
            list.append(&line);
        }
    }
    list.append(&add_row(ui, again, Some(job)));
}

fn add_model(ui: &Rc<Ui>, then: impl Fn() + Clone + 'static) {
    let ask = gtk::FileDialog::builder().title("Choose a Model’s Folder").modal(true).build();
    let me = ui.clone();
    ask.select_folder(Some(&ui.window), gio::Cancellable::NONE, move |r| {
        let Some(from) = r.ok().and_then(|f| f.path()) else { return };
        let pack = match yaad_models::Pack::read(&from) {
            Ok(p) => p,
            Err(e) => return tell(&me, "This Isn’t a Model Yaad Can Use", &e),
        };
        let install = {
            let (me, then) = (me.clone(), then.clone());
            move || {
                let (me, then, from) = (me.clone(), then.clone(), from.clone());
                glib::spawn_future_local(async move {
                    // Models can be large: copied on another thread.
                    let done = gio::spawn_blocking(move || yaad_models::install(&from, &models_dir())).await;
                    match done {
                        Ok(Ok(_)) => {
                            me.send_models();
                            then();
                        }
                        Ok(Err(e)) => tell(&me, "The Model Couldn’t Be Added", &e),
                        Err(_) => tell(&me, "The Model Couldn’t Be Added", "Something went wrong while copying it."),
                    }
                });
            }
        };
        if !pack.is_program() {
            return install();
        }
        let sure = adw::AlertDialog::builder()
            .heading(format!("Add “{}”?", pack.name))
            .body("This model is a program. It can do everything you can do on this computer: read your files and use the internet. Only add it if you trust where it came from.")
            .build();
        sure.add_responses(&[("cancel", "Cancel"), ("add", "Add Model")]);
        sure.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        sure.set_close_response("cancel");
        sure.connect_response(Some("add"), move |_, _| install());
        sure.present(Some(&me.window));
    });
}

fn tell(ui: &Rc<Ui>, title: &str, text: &str) {
    let d = adw::AlertDialog::builder().heading(title).body(text).build();
    d.add_response("ok", "Close");
    d.present(Some(&ui.window));
}

#[cfg(test)]
mod tests {
    use super::fits;

    #[test]
    fn settings_are_found_by_name_line_or_other_words() {
        assert!(fits("fuzy", "Fuzzy Search\nFinds “montain” as “mountain”"));
        assert!(fits("dark", "Style\nLight or not"));
        assert!(fits("charger", "Only When Plugged In\nReads new photos"));
        assert!(fits("receipts", "Text in Photos\nReads receipts, notes and signs"));
        assert!(!fits("dark", "Fuzzy Search\nFinds “montain” as “mountain”"));
    }
}
