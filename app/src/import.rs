//! Photos from a folder, a card, a camera or a phone, copied into the library.
//! GIO knows what is plugged in, and shows a phone as a folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use gtk::{gio, glib};

use crate::dialogs::{named, short};
use crate::grid::words;
use crate::state::photos;
use crate::ui::{Ui, card, clear};

const NOTHING: Option<fn(&Rc<Ui>)> = None;

/// Something with photos that is plugged in.
#[derive(Clone)]
struct Source {
    name: String,
    phone: bool,
    at: At,
}

#[derive(Clone)]
enum At {
    /// The folders to look in.
    Here(Vec<PathBuf>),
    /// The computer knows it, and hasn't opened it.
    Shut(gio::Volume),
}

fn sources() -> Vec<Source> {
    let monitor = gio::VolumeMonitor::get();
    let kind = |f: &gio::File| f.uri_scheme().unwrap_or_default().to_string();
    let mut all = Vec::new();
    for m in monitor.mounts() {
        let root = m.root();
        let (phone, gadget) = match &*kind(&root) {
            "mtp" | "afc" => (true, true),
            "gphoto2" => (false, true),
            _ => (false, false),
        };
        let Some(path) = root.path() else { continue };
        let at = if gadget { photo_folders(&path) } else { Vec::new() };
        // Every camera makes this folder on its card.
        let at = if !at.is_empty() { at } else if path.join("DCIM").is_dir() || gadget && !phone { vec![path] } else { Vec::new() };
        if !at.is_empty() || phone {
            all.push(Source { name: m.name().into(), phone, at: At::Here(at) });
        }
    }
    for v in monitor.volumes() {
        let Some(root) = v.activation_root().filter(|_| v.get_mount().is_none() && v.can_mount()) else { continue };
        if ["mtp", "afc", "gphoto2"].contains(&&*kind(&root)) {
            all.push(Source { name: v.name().into(), phone: kind(&root) != "gphoto2", at: At::Shut(v) });
        }
    }
    all
}

/// A phone has a folder for each of its storages, and in it one for photos.
/// The rest of a phone belongs to other apps.
fn photo_folders(root: &Path) -> Vec<PathBuf> {
    let inside = |d: &Path| ["DCIM", "Pictures"].iter().map(|n| d.join(n)).filter(|p| p.is_dir()).collect::<Vec<_>>();
    let mut all = inside(root);
    for d in std::fs::read_dir(root).into_iter().flatten().flatten() {
        all.extend(inside(&d.path()));
    }
    all
}

/// Asks where the photos are.
pub fn ask(ui: &Rc<Ui>) {
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(24).margin_end(24).margin_top(4).margin_bottom(24).build();
    let bar = adw::ToolbarView::new();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.set_content(Some(&body));
    let d = adw::Dialog::builder().title("Import Photos").content_width(440).child(&bar).build();
    let fill = {
        let (ui, body, d) = (Rc::downgrade(ui), body.downgrade(), d.downgrade());
        Rc::new(move || {
            let (Some(ui), Some(body), Some(d)) = (ui.upgrade(), body.upgrade(), d.upgrade()) else { return };
            clear(&body);
            body.append(&list(&ui, &d));
            let to = short(&ui.settings.borrow().folder);
            let text = format!("Yaad skips photos that you already have. The others are copied to {to}, in a folder for each month.");
            body.append(&gtk::Label::builder().label(text).wrap(true).xalign(0.0).margin_start(16).margin_end(16).css_classes(["sub"]).build());
        })
    };
    fill();
    // Something may be plugged in while people look at this.
    let monitor = gio::VolumeMonitor::get();
    let again = |f: &Rc<dyn Fn()>| f.clone();
    let fill: Rc<dyn Fn()> = fill;
    let (a, b, c, e) = (again(&fill), again(&fill), again(&fill), again(&fill));
    let ids = [
        monitor.connect_mount_added(move |_, _| a()),
        monitor.connect_mount_removed(move |_, _| b()),
        monitor.connect_volume_added(move |_, _| c()),
        monitor.connect_volume_removed(move |_, _| e()),
    ];
    let ids = std::cell::Cell::new(Some(ids));
    d.connect_closed(move |_| ids.take().into_iter().flatten().for_each(|id| monitor.disconnect(id)));
    d.present(Some(&ui.window));
}

fn list(ui: &Rc<Ui>, d: &adw::Dialog) -> gtk::ListBox {
    let list = card();
    let add = |name: &str, about: &str, icon: &str| {
        let (row, about) = line(name, about, icon);
        list.append(&row);
        (row, about)
    };
    let mut acts: Vec<Rc<dyn Fn()>> = Vec::new();
    add("Folder…", "Choose any folder on this computer", "yaad-album-symbolic");
    let (me, dialog) = (ui.clone(), d.downgrade());
    acts.push(Rc::new(move || {
        let ask = gtk::FileDialog::builder().title("Import From Folder").accept_label("Import").modal(true).build();
        let (me, dialog) = (me.clone(), dialog.clone());
        let window = me.window.clone();
        ask.select_folder(Some(&window), gio::Cancellable::NONE, move |r| {
            let Some(from) = r.ok().and_then(|f| f.path()) else { return };
            dialog.upgrade().inspect(|d| _ = d.close());
            if from.starts_with(&me.settings.borrow().folder) {
                return me.say("Those photos are in your library already", NOTHING);
            }
            begin(&me, vec![from]);
        });
    }));
    let all = sources();
    for s in &all {
        let icon = if s.phone { "yaad-phone-symbolic" } else { "yaad-camera-symbolic" };
        let (_, about) = add(&s.name, "", icon);
        match s.at.clone() {
            At::Here(at) if at.is_empty() => {
                about.set_label("Unlock the phone and allow it to share files");
                acts.push(Rc::new(|| ()));
            }
            At::Here(at) => {
                about.set_label("Looking for photos…");
                count(ui, at.clone(), &about);
                let (me, dialog) = (ui.clone(), d.downgrade());
                acts.push(Rc::new(move || {
                    dialog.upgrade().inspect(|d| _ = d.close());
                    begin(&me, at.clone());
                }));
            }
            At::Shut(v) => {
                about.set_label("Open it to see its photos");
                let me = ui.clone();
                acts.push(Rc::new(move || {
                    let ask = gtk::MountOperation::new(Some(&me.window));
                    let me = me.clone();
                    v.mount(gio::MountMountFlags::NONE, Some(&ask), gio::Cancellable::NONE, move |r| {
                        // When it worked, the list shows it.
                        if let Err(e) = r.as_ref().map_err(|e| e.message()) {
                            me.say(&format!("It can’t be opened. {e}"), NOTHING);
                        }
                    });
                }));
            }
        }
    }
    for (name, about, icon, there) in [
        ("Camera or Card", "Put in a card, or connect a camera", "yaad-camera-symbolic", all.iter().any(|s| !s.phone)),
        ("Phone", "Connect a phone with a cable", "yaad-phone-symbolic", all.iter().any(|s| s.phone)),
    ] {
        if !there {
            let (row, _) = add(name, about, icon);
            row.set_sensitive(false);
            acts.push(Rc::new(|| ()));
        }
    }
    list.connect_row_activated(move |_, row| {
        if let Some(f) = usize::try_from(row.index()).ok().and_then(|i| acts.get(i)) {
            f();
        }
    });
    list
}

fn line(name: &str, about: &str, icon: &str) -> (gtk::ListBoxRow, gtk::Label) {
    let b = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).build();
    b.append(&gtk::Image::from_icon_name(icon));
    let t = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
    let about = words(about, "sub");
    t.append(&words(name, "setting"));
    t.append(&about);
    b.append(&t);
    b.append(&gtk::Image::builder().icon_name("yaad-next-symbolic").css_classes(["dim"]).build());
    let row = gtk::ListBoxRow::builder().child(&b).activatable(true).build();
    named(&row, name);
    (row, about)
}

fn files(at: &[PathBuf]) -> Vec<PathBuf> {
    at.iter().flat_map(|d| yaad_scan::walk(d).0).collect()
}

/// The files of the library, by size.
fn have(ui: &Ui) -> HashMap<u64, Vec<PathBuf>> {
    let mut all: HashMap<_, Vec<_>> = HashMap::new();
    for (path, (size, _)) in ui.lib.borrow().known().unwrap_or_default() {
        all.entry(size).or_default().push(path.into());
    }
    all
}

/// How many photos somebody would get from there.
fn count(ui: &Rc<Ui>, at: Vec<PathBuf>, say: &gtk::Label) {
    let have = have(ui);
    let work = gio::spawn_blocking(move || {
        let all = files(&at);
        (yaad_import::new_ones(&all, &have).len(), all.len())
    });
    let say = say.downgrade();
    glib::spawn_future_local(async move {
        let (Ok((new, all)), Some(say)) = (work.await, say.upgrade()) else { return };
        say.set_label(&match (new, all) {
            (_, 0) => "No photos".into(),
            (0, _) => "No new photos".into(),
            (1, _) => "1 new photo".into(),
            (n, _) => format!("{n} new photos"),
        });
    });
}

/// Copies the photos, and says how far it is.
pub fn begin(ui: &Rc<Ui>, from: Vec<PathBuf>) {
    if ui.importing.replace(true) {
        return ui.say("Yaad is importing already", NOTHING);
    }
    let to = ui.settings.borrow().folder.clone();
    let have = have(ui);
    let stop = Arc::new(AtomicBool::new(false));
    let toast = adw::Toast::builder().title("Looking for photos…").button_label("Stop").timeout(0).priority(adw::ToastPriority::High).build();
    let end = stop.clone();
    toast.connect_button_clicked(move |_| end.store(true, Ordering::Relaxed));
    ui.toasts.add_toast(toast.clone());
    let (tell, told) = async_channel::unbounded();
    let halt = stop.clone();
    let work = gio::spawn_blocking(move || {
        let all = files(&from);
        let many = all.len();
        let month = |f: &Path| {
            let taken = yaad_scan::read(f).map(|f| f.taken).unwrap_or_default();
            match taken.get(..7) {
                Some(m) => Path::new(&m[..4]).join(m),
                None => PathBuf::from("Imported"),
            }
        };
        let _ = tell.try_send((0, many));
        (yaad_import::bring(&all, &to, have, month, &halt, |n| _ = tell.try_send((n, many))), many)
    });
    let me = ui.clone();
    glib::spawn_future_local(async move {
        while let Ok(mut now) = told.recv().await {
            while let Ok(later) = told.try_recv() {
                now = later;
            }
            toast.set_title(&format!("Importing {} of {}", (now.0 + 1).min(now.1), now.1));
            glib::timeout_future(std::time::Duration::from_millis(100)).await;
        }
        let done = work.await;
        toast.dismiss();
        me.importing.set(false);
        let Ok((r, many)) = done else { return me.say("The import stopped. Something went wrong.", NOTHING) };
        for (file, why) in &r.failed {
            eprintln!("import: {}: {why}", file.display());
        }
        if !r.new.is_empty() {
            me.send_folder();
        }
        let mut text = match (many, r.new.len()) {
            (0, _) => "There are no photos in it".to_owned(),
            (_, 0) if r.had == many => "You already have all of these photos".into(),
            (_, n) => format!("{} imported", photos(n)),
        };
        if r.had > 0 && !r.new.is_empty() {
            text += &format!(". You already had {}", r.had);
        }
        if r.full {
            text += ". The drive is full";
        } else if let Some((_, why)) = r.failed.first() {
            text += &format!(". {} failed: {why}", r.failed.len());
        } else if stop.load(Ordering::Relaxed) {
            text += ". You stopped it";
        }
        me.say(&text, NOTHING);
    });
}
