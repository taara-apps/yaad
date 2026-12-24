//! Preferences, shortcuts, About, and the small questions.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::grid::words;
use crate::settings::Settings;
use crate::state::{Page, photos};
use crate::thumbs::Slot;
use crate::ui::{Ui, card, clear, models_dir};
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
        if let (Some(id), false) = (id, ids.is_empty()) {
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
    if !ui.state.borrow().albums.iter().any(|a| a.query.is_none()) {
        return album(ui, None, ids);
    }
    let vertical = gtk::Orientation::Vertical;
    let find = gtk::Entry::builder().placeholder_text("Search albums").primary_icon_name("system-search-symbolic").css_classes(["search"]).build();
    let holder = gtk::Box::builder().orientation(vertical).build();
    let body = gtk::Box::builder().orientation(vertical).spacing(16).margin_start(24).margin_end(24).margin_bottom(24).margin_top(4).build();
    body.append(&find);
    body.append(&holder);
    let new = gtk::Button::builder().label("New Album…").halign(gtk::Align::End).margin_top(16).margin_bottom(16).margin_end(24).build();
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&body).build();
    let bar = adw::ToolbarView::builder().content(&scroll).build();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.add_bottom_bar(&new);
    let title = if ids.len() == 1 { "Add to Album".to_owned() } else { format!("Add {} to Album", photos(ids.len())) };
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
        if hits.is_empty() {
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
                me.thumbs.show(&face, &i.key);
            }
            let size = gtk::Box::builder().width_request(36).height_request(36).build();
            let o = gtk::Overlay::builder().child(&size).overflow(gtk::Overflow::Hidden).css_classes(["face"]).build();
            o.add_overlay(&face.picture);
            b.append(&o);
            let t = gtk::Box::builder().orientation(vertical).hexpand(true).valign(gtk::Align::Center).build();
            t.append(&words(&a.name, "body"));
            let n = photos(inside.len());
            t.append(&words(&if a.group.is_empty() { n } else { format!("{}, {n}", a.group) }, "sub"));
            b.append(&t);
            if ids.iter().all(|i| a.photos.contains(i)) {
                b.append(&gtk::Image::from_icon_name("yaad-check-symbolic"));
            }
            list.append(&gtk::ListBoxRow::builder().child(&b).build());
        }
        let to: Vec<i64> = hits.iter().map(|a| a.id).collect();
        let (me, ids) = (me.clone(), ids.clone());
        list.connect_row_activated(glib::clone!(#[weak] d, move |_, r| {
            d.close();
            me.to_album(to[r.index() as usize], ids.clone(), true);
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
        ("Details", "I"),
        ("Move to Trash", "Delete"),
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
        list.append(&gtk::ListBoxRow::builder().child(&b).activatable(false).build());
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
        .comments("Keep your photos close.\n\nThis is an alpha version. Parts are missing, there are bugs, and an update may not be able to read an older library. Your photo files are not changed.")
        .issue_url("https://github.com/taara-apps/yaad/issues")
        .build();
    d.present(Some(&ui.window));
}

// ------------------------------------------------------------ preferences

/// A setting: what it is, a line about it, and the control.
fn row(name: &str, about: &str, control: Option<&gtk::Widget>) -> gtk::ListBoxRow {
    let b = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).build();
    let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
    t.append(&words(name, "body"));
    if !about.is_empty() {
        t.append(&words(about, "sub"));
    }
    b.append(&t);
    if let Some(c) = control {
        c.set_valign(gtk::Align::Center);
        b.append(c);
    }
    gtk::ListBoxRow::builder().child(&b).activatable(false).build()
}

fn switch(name: &str, on: bool, f: impl Fn(bool) + 'static) -> gtk::Widget {
    let s = gtk::Switch::builder().active(on).build();
    s.update_property(&[gtk::accessible::Property::Label(name)]);
    s.connect_active_notify(move |s| f(s.is_active()));
    s.upcast()
}

fn group(page: &gtk::Box, title: &str) -> gtk::ListBox {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    b.append(&words(title, "heading"));
    let list = card();
    b.append(&list);
    page.append(&b);
    list
}

pub fn preferences(ui: &Rc<Ui>) {
    let vertical = gtk::Orientation::Vertical;
    let page = || {
        gtk::Box::builder().orientation(vertical).spacing(24).margin_start(24).margin_end(24).margin_top(4).margin_bottom(32).build()
    };
    let (general, smart, models) = (page(), page(), page());
    fill_general(ui, &general);
    fill_smart(ui, &smart);
    fill_models(ui, &models, None);

    let stack = gtk::Stack::builder().vexpand(true).build();
    let tabs = gtk::Box::builder().css_classes(["segments"]).halign(gtk::Align::Center).margin_bottom(16).build();
    let mut first: Option<gtk::ToggleButton> = None;
    for (name, child) in [("General", &general), ("Smart Features", &smart), ("Models", &models)] {
        let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(child).build();
        stack.add_named(&scroll, Some(name));
        let b = gtk::ToggleButton::builder().label(name).active(first.is_none()).build();
        b.set_group(first.as_ref());
        first.get_or_insert(b.clone());
        let stack = stack.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                stack.set_visible_child_name(name);
            }
        });
        tabs.append(&b);
    }
    let body = gtk::Box::builder().orientation(vertical).build();
    body.append(&tabs);
    body.append(&stack);
    let bar = adw::ToolbarView::builder().content(&body).build();
    bar.add_top_bar(&adw::HeaderBar::new());
    let d = adw::Dialog::builder().title("Preferences").content_width(560).content_height(600).child(&bar).build();
    let me = ui.clone();
    d.connect_closed(move |_| me.learned.borrow_mut().clear());
    d.present(Some(&ui.window));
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
        let n = ui.state.borrow().live().count();
        list.prepend(&row(&name, &photos(n), Some(change.upcast_ref())));
    }
    let me = ui.clone();
    let s = switch("Watch for New Photos", watch, move |on| {
        me.settings.borrow_mut().watch = on;
        me.settings.borrow().save();
        me.send_folder();
    });
    library.append(&row("Watch for New Photos", "Adds photos when they arrive in the folder", Some(&s)));
    // `folder_row` takes the first of two rows out before it adds one.
    library.prepend(&row("", "", None));
    folder_row(ui, &library);
}

fn fill_smart(ui: &Rc<Ui>, page: &gtk::Box) {
    let find = group(page, "Find");
    find.append(&row("Search in Your Own Words", "Understands dates, seasons, colours and file names", None));
    let fuzzy = ui.settings.borrow().fuzzy;
    let me = ui.clone();
    let s = switch("Fuzzy Search", fuzzy, move |on| {
        me.settings.borrow_mut().fuzzy = on;
        me.settings.borrow().save();
        me.later();
    });
    find.append(&row("Fuzzy Search", "Finds “montain” as “mountain”", Some(&s)));

    let learning = group(page, "Learning");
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
    forget.connect_clicked(move |b| {
        // Off first: otherwise they would start again at once.
        me.settings.borrow_mut().jobs.clear();
        me.settings.borrow().save();
        me.send_models();
        me.work.forget(None);
        b.set_sensitive(false);
        b.set_label("Deleted");
    });
    learning.append(&row(
        "What Yaad Has Learned",
        "Deletes tags, captions and text, and turns the models off. Your photos stay.",
        Some(forget.upcast_ref()),
    ));
}

// ------------------------------------------------------------ models

/// What a model can be chosen for: its key in the settings, its name, what
/// it does, and what a model has to be able to do.
const JOBS: [(&str, &str, &str, Does); 3] = [
    ("things", "Things", "Names what is in each photo", Does::Tags),
    ("text", "Text in Photos", "Reads receipts, notes and signs", Does::Text),
    ("captions", "Captions", "Describes each photo in a sentence", Does::Caption),
];

/// Every model that can be chosen.
pub fn models(s: &Settings) -> Vec<Pack> {
    let mut all = yaad_models::installed(&models_dir()).0;
    all.extend(Pack::server(&s.server, &s.server_model));
    all
}

/// All the jobs, or one job and its models.
fn fill_models(ui: &Rc<Ui>, page: &gtk::Box, job: Option<usize>) {
    clear(page);
    ui.learned.borrow_mut().clear();
    let again = {
        let (ui, page) = (ui.clone(), page.clone());
        move |job| {
            // Not while the button that asked for it is still busy.
            let (ui, page) = (ui.clone(), page.clone());
            glib::idle_add_local_once(move || {
                // What has the focus goes away: without this, Escape does too.
                page.set_focusable(true);
                page.grab_focus();
                fill_models(&ui, &page, job);
            });
        }
    };
    let all = models(&ui.settings.borrow());
    match job {
        None => every_job(ui, page, &all, again),
        Some(job) => one_job(ui, page, &all, job, again),
    }
}

fn every_job(ui: &Rc<Ui>, page: &gtk::Box, all: &[Pack], again: impl Fn(Option<usize>) + Clone + 'static) {
    let list = group(page, "Model for Each Job");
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

fn one_job(ui: &Rc<Ui>, page: &gtk::Box, all: &[Pack], job: usize, again: impl Fn(Option<usize>) + Clone + 'static) {
    let (key, name, _, does) = JOBS[job];
    let back = gtk::Box::builder().spacing(8).build();
    back.append(&gtk::Image::from_icon_name("yaad-back-symbolic"));
    back.append(&gtk::Label::new(Some("All Models")));
    let back = gtk::Button::builder().child(&back).css_classes(["flat"]).halign(gtk::Align::Start).build();
    let go = again.clone();
    back.connect_clicked(move |_| go(None));
    page.append(&back);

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
