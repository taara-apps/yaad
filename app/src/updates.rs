//! Looking for a newer Yaad: only when a person asks, or once a day if they
//! say so. Yaad downloads and installs nothing by itself.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::grid::words;
use crate::ui::{Room, Ui, card, clear};
use yaad_update::Release;

const NOW: &str = env!("CARGO_PKG_VERSION");
pub const AUTO: &str = "Check for Updates Automatically";
pub const AUTO_ABOUT: &str = "Once a day. Asks github.com for the newest version, and sends nothing about you or your photos.";
const DAY: i64 = 24 * 60 * 60;

/// Where the releases are. While Yaad is being made, somewhere else will do.
fn source() -> String {
    let other = if cfg!(debug_assertions) { std::env::var("YAAD_RELEASES").ok() } else { None };
    other.unwrap_or_else(|| yaad_update::RELEASES.to_owned())
}

async fn look(ui: &Rc<Ui>) -> Result<Option<Release>, String> {
    ui.settings.borrow_mut().checked = glib::real_time() / 1_000_000;
    ui.settings.borrow().save();
    gio::spawn_blocking(|| crate::web::newer(&source(), NOW)).await.unwrap_or_else(|_| Err("Something went wrong.".into()))
}

/// When Yaad starts, and once an hour after that: is it time to look again?
pub fn watch(ui: &Rc<Ui>) {
    let due = |ui: &Rc<Ui>| {
        let s = ui.settings.borrow();
        s.internet && s.updates && (glib::real_time() / 1_000_000 - s.checked).abs() > DAY
    };
    let ask = move |ui: Rc<Ui>| {
        if due(&ui) {
            glib::spawn_future_local(async move {
                // Without a connection it says nothing, and tries tomorrow.
                if let Ok(Some(new)) = look(&ui).await {
                    let text = format!("Yaad {} is ready", new.version);
                    ui.tell(&text, "Show", 10, move |ui| {
                        let d = Updates::open(ui);
                        d.newer(&new);
                        d.show();
                    });
                }
            });
        }
    };
    ask(ui.clone());
    let me = Rc::downgrade(ui);
    glib::timeout_add_seconds_local(60 * 60, move || match me.upgrade() {
        Some(ui) => {
            ask(ui);
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
}

/// The dialog: a person asked.
pub fn check(ui: &Rc<Ui>) {
    let d = Updates::open(ui);
    if ui.settings.borrow().internet && ui.settings.borrow().updates {
        d.look();
    } else {
        d.ask();
    }
    d.show();
}

#[derive(Clone)]
struct Updates {
    ui: Rc<Ui>,
    dialog: adw::Dialog,
    page: gtk::Box,
    acts: gtk::Box,
}

impl Updates {
    fn open(ui: &Rc<Ui>) -> Updates {
        let width = if ui.room.get() == Room::Phone { 300 } else { 480 };
        let vertical = gtk::Orientation::Vertical;
        let page =
            gtk::Box::builder().orientation(vertical).spacing(20).margin_start(24).margin_end(24).margin_top(4).margin_bottom(24).build();
        let acts = gtk::Box::builder().spacing(8).halign(gtk::Align::End).margin_start(24).margin_end(24).margin_top(16).margin_bottom(16).build();
        let foot = gtk::Box::builder().orientation(vertical).css_classes(["foot"]).build();
        foot.append(&acts);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .width_request(width)
            .child(&adw::Clamp::builder().maximum_size(480).tightening_threshold(480).child(&page).build())
            .build();
        let bar = adw::ToolbarView::builder().content(&scroll).build();
        bar.add_top_bar(&adw::HeaderBar::new());
        bar.add_bottom_bar(&foot);
        let dialog = adw::Dialog::builder().title("Check for Updates").follows_content_size(true).child(&bar).build();
        Updates { ui: ui.clone(), dialog, page, acts }
    }

    fn head(&self, icon: &str, title: &str, sub: &str) {
        clear(&self.page);
        clear(&self.acts);
        let b = gtk::Box::builder().spacing(16).build();
        b.append(&gtk::Image::builder().icon_name(icon).pixel_size(24).css_classes(["plate"]).build());
        let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
        t.append(&words(title, "section"));
        t.append(&words(sub, "sub"));
        b.append(&t);
        self.page.append(&b);
    }

    /// After the first page is there, so that the dialog has its size.
    fn show(&self) {
        self.dialog.present(Some(&self.ui.window));
    }

    fn act(&self, name: &str, main: bool, f: impl Fn(&Updates) + 'static) {
        let b = gtk::Button::builder().label(name).build();
        if main {
            b.add_css_class("suggested-action");
        }
        let me = self.clone();
        b.connect_clicked(move |_| f(&me));
        self.acts.append(&b);
        if main {
            self.dialog.set_default_widget(Some(&b));
            self.dialog.set_focus(Some(&b));
        }
    }

    fn close(&self) {
        self.dialog.close();
    }

    fn ask(&self) {
        self.head("yaad-online-symbolic", "Check online for updates?", "Nothing is looked up until you say so");
        let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
        for (icon, text) in [
            ("yaad-web-symbolic", "Yaad connects to github.com once, to see what the newest version is."),
            ("yaad-lock-symbolic", "It sends nothing about you or your photos. Like any website, GitHub sees your IP address."),
            ("yaad-update-symbolic", "If there is a new version, Yaad tells you. You download and install it yourself."),
        ] {
            let b = gtk::Box::builder().spacing(12).build();
            b.append(&gtk::Image::builder().icon_name(icon).valign(gtk::Align::Start).css_classes(["dot"]).build());
            b.append(&words(text, "body"));
            list.append(&b);
        }
        self.page.append(&list);
        let auto = gtk::CheckButton::with_label("Check automatically from now on, once a day");
        self.page.append(&auto);
        self.act("Cancel", false, |d| d.close());
        self.act("Check Now", true, move |d| {
            if auto.is_active() {
                d.ui.settings.borrow_mut().updates = true;
                d.ui.settings.borrow_mut().internet = true;
                d.ui.settings.borrow().save();
            }
            if crate::web::may(&d.ui, "check for updates") {
                d.look();
            }
        });
    }

    fn look(&self) {
        self.head("yaad-web-symbolic", "Checking for updates…", "Asking github.com");
        let spin = gtk::Spinner::builder().spinning(true).height_request(24).build();
        self.page.append(&spin);
        self.act("Cancel", false, |d| d.close());
        let me = self.clone();
        glib::spawn_future_local(async move {
            let found = look(&me.ui).await;
            // Closed in the meantime.
            if me.dialog.parent().is_some() {
                match found {
                    Ok(Some(new)) => me.newer(&new),
                    Ok(None) => me.current(),
                    Err(why) => me.failed(&why),
                }
            }
        });
    }

    fn newer(&self, new: &Release) {
        let day = glib::DateTime::from_iso8601(&format!("{}T00:00:00Z", new.date), None);
        let day = day.and_then(|d| d.format("%-d %B %Y")).map_or(String::new(), |d| format!(" · Released {d}"));
        self.head("yaad-update-symbolic", &format!("Yaad {} is ready", new.version), &format!("You have {NOW}{day}"));
        if !new.news.is_empty() {
            let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
            list.append(&words("What’s New", "setting"));
            for line in &new.news {
                let b = gtk::Box::builder().spacing(8).build();
                b.append(&gtk::Image::builder().icon_name("yaad-check-symbolic").valign(gtk::Align::Start).build());
                b.append(&words(line, "body"));
                list.append(&b);
            }
            self.page.append(&list);
        }
        self.page.append(&words("The release page says how to update. Your photos stay as they are.", "sub"));
        self.act("Later", false, |d| d.close());
        self.act("Open Release Page", true, |d| {
            d.ui.open(yaad_update::PAGE);
            d.close();
        });
    }

    fn current(&self) {
        self.head("yaad-done-symbolic", "Yaad is up to date", &format!("You have {NOW}, the newest version"));
        let list = card();
        list.append(&auto_row(&self.ui));
        self.page.append(&list);
        self.act("Done", true, |d| d.close());
    }

    fn failed(&self, why: &str) {
        self.head("yaad-info-symbolic", "Couldn’t check for updates", &format!("You still have {NOW}"));
        self.page.append(&words(why, "body"));
        self.act("Close", false, |d| d.close());
        self.act("Try Again", true, |d| d.look());
    }
}

/// The same switch as in Preferences. Here it's the only one, so it says yes
/// to the internet, too.
fn auto_row(ui: &Rc<Ui>) -> gtk::ListBoxRow {
    let on = ui.settings.borrow().internet && ui.settings.borrow().updates;
    let me = ui.clone();
    let s = crate::dialogs::switch(AUTO, on, move |on| {
        let mut s = me.settings.borrow_mut();
        s.updates = on;
        s.internet |= on;
        s.save();
    });
    crate::dialogs::row(AUTO, AUTO_ABOUT, Some(&s))
}
