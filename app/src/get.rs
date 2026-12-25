//! Networks that Yaad knows but doesn't have: people download them with a
//! button. Three jobs need them: people, search, and taking things out of a
//! photo.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use gtk::{gio, glib};
use yaad_fetch::Wanted;

use crate::dialogs::{group, named, row};
use crate::grid::words;
use crate::settings::Settings;
use crate::ui::Ui;

/// Networks that work together, and what they are for.
pub struct Set {
    /// The job in the settings, and the folder.
    pub job: &'static str,
    /// What the settings and the library call it. No folder of a model can
    /// have this name.
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// Who made it, and what it allows.
    pub terms: &'static str,
    /// Fixed versions, so that their sums are known. Some are in more sets.
    pub files: &'static [(&'static str, Wanted<'static>)],
}

/// Every set for a job, the one for most computers first.
pub fn sets(job: &str) -> Vec<&'static Set> {
    let all = crate::eyes::PAIRS.iter().map(|p| &p.set).chain(&crate::sense::SETS).chain([&crate::erase::SET, &crate::eyes::BLUR]);
    all.filter(|s| s.job == job).collect()
}

/// The one that is chosen for a job, even if it isn't here any more.
pub fn chosen(s: &Settings, job: &str) -> Option<&'static Set> {
    let id = s.jobs.get(job)?;
    sets(job).into_iter().find(|s| s.id == id)
}

impl Set {
    /// What has to be downloaded, and where it goes.
    pub fn parts(&self) -> Vec<(Wanted<'static>, PathBuf)> {
        self.files.iter().map(|(name, w)| (*w, self.at(name))).collect()
    }

    fn at(&self, name: &str) -> PathBuf {
        // The first version of Yaad put those for people here.
        let folder = if [crate::eyes::JOB, crate::eyes::BLUR.job].contains(&self.job) { "faces" } else { self.job };
        glib::user_data_dir().join("yaad").join(folder).join(name)
    }

    /// Where its files are, in their order.
    pub fn paths<const N: usize>(&self) -> [PathBuf; N] {
        std::array::from_fn(|i| self.at(self.files[i].0))
    }

    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.1.size).sum()
    }

    pub fn here(&self) -> bool {
        self.parts().iter().all(|(w, at)| yaad_fetch::there(w, at))
    }

    /// Take its files off the disk, but not those that another set needs.
    fn remove(&self) {
        let others: Vec<_> = sets(self.job).into_iter().filter(|s| s.id != self.id && s.here()).collect();
        for (name, _) in self.files {
            if !others.iter().any(|s| s.files.iter().any(|f| f.0 == *name)) {
                let _ = std::fs::remove_file(self.at(name));
            }
        }
    }
}

type Bar = (glib::WeakRef<gtk::ProgressBar>, glib::WeakRef<gtk::Label>);

/// What is being downloaded now.
#[derive(Default)]
pub struct Fetch {
    now: Cell<Option<&'static Set>>,
    /// Bytes: there, and all.
    done: Cell<(u64, u64)>,
    stop: RefCell<Arc<AtomicBool>>,
    bars: RefCell<Vec<Bar>>,
}

impl Fetch {
    /// Is it for this job?
    pub fn busy(&self, job: &str) -> bool {
        self.now.get().is_some_and(|s| s.job == job)
    }

    /// One download at a time.
    pub fn free(&self) -> bool {
        self.now.get().is_none()
    }

    fn show(&self) {
        let (done, all) = self.done.get();
        self.bars.borrow_mut().retain(|(bar, text)| {
            let Some((bar, text)) = bar.upgrade().zip(text.upgrade()) else { return false };
            bar.set_fraction(done as f64 / all.max(1) as f64);
            text.set_text(&format!("{} of {}", glib::format_size(done), glib::format_size(all)));
            true
        });
    }
}

/// How far the download is, and a way to stop it.
pub fn progress(ui: &Rc<Ui>) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    let (bar, text) = (gtk::ProgressBar::new(), words("", "sub"));
    named(&bar, "Download");
    let stop = gtk::Button::builder().label("Cancel").halign(gtk::Align::Start).build();
    let me = ui.clone();
    stop.connect_clicked(move |_| me.fetch.stop.borrow().store(true, Ordering::Relaxed));
    ui.fetch.bars.borrow_mut().push((bar.downgrade(), text.downgrade()));
    b.append(&bar);
    b.append(&text);
    b.append(&stop);
    ui.fetch.show();
    b
}

/// The button that begins it, and what will be downloaded.
pub fn offer(ui: &Rc<Ui>, set: &'static Set) -> [gtk::Widget; 2] {
    let size = glib::format_size(set.size());
    let get = gtk::Button::builder()
        .label(if set.here() { "Turn On".to_owned() } else { format!("Download, {size}") })
        .halign(gtk::Align::Start)
        .css_classes(["suggested-action"])
        .build();
    get.set_sensitive(ui.fetch.free());
    let me = ui.clone();
    get.connect_clicked(move |_| choose(&me, set.job, Some(set)));
    [get.upcast(), words(&format!("{}. {}", set.name, set.terms), "sub").upcast()]
}

/// Use this set for the job, or none. What isn't there is downloaded first.
pub fn choose(ui: &Rc<Ui>, job: &'static str, set: Option<&'static Set>) {
    let on = |id: Option<&str>| {
        let mut s = ui.settings.borrow_mut();
        match id {
            Some(id) => s.jobs.insert(job.into(), id.into()),
            None => s.jobs.remove(job),
        };
        s.save();
        drop(s);
        // The others work only when somebody asks them to.
        if job == crate::eyes::JOB || job == crate::sense::JOB {
            ui.send_models();
            ui.reload();
        }
    };
    let Some(set) = set else { return on(None) };
    if set.here() {
        return on(Some(set.id));
    }
    if ui.fetch.now.get().is_some() {
        return;
    }
    let what = format!("download {}", set.name);
    if !crate::web::may(ui, &what) {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    ui.fetch.stop.replace(stop.clone());
    ui.fetch.now.set(Some(set));
    ui.fetch.done.set((0, set.size()));
    let (tell, told) = async_channel::unbounded();
    let work = gio::spawn_blocking(move || {
        let mut before = 0;
        for (wanted, to) in set.parts() {
            let mut last = 0;
            crate::web::fetch(&wanted, &to, &stop, |n| {
                if n == wanted.size || n - last > 200_000 {
                    last = n;
                    let _ = tell.try_send(before + n);
                }
            })?;
            before += wanted.size;
        }
        Ok(())
    });
    let me = ui.clone();
    let nothing = None::<fn(&Rc<Ui>)>;
    glib::spawn_future_local(async move {
        while let Ok(n) = told.recv().await {
            me.fetch.done.set((n, set.size()));
            me.fetch.show();
        }
        let done = work.await;
        me.fetch.now.set(None);
        match done {
            Ok(Ok(())) => {
                let news = match job {
                    crate::eyes::JOB => "Yaad is looking for people now",
                    crate::erase::JOB => "Yaad can remove objects now",
                    "blur" => "Yaad can hide faces now",
                    _ => "Yaad is looking at your photos now",
                };
                me.say(news, nothing);
                choose(&me, job, Some(set));
            }
            // Says so if it's because the internet was turned off.
            Ok(Err(yaad_fetch::Failed::Stopped)) => {
                crate::web::may(&me, &what);
            }
            Ok(Err(yaad_fetch::Failed::Because(e))) => {
                let again = move |ui: &Rc<Ui>| choose(ui, job, Some(set));
                me.tell(&format!("The download failed. {e}"), "Try Again", 10, again);
            }
            Err(_) => me.say("The download failed", nothing),
        }
        me.later();
        me.fetched();
    });
    ui.later();
    ui.fetched();
}

/// The sets for a job, in Preferences. `off` says what happens without one.
pub fn choices(ui: &Rc<Ui>, page: &gtk::Box, title: &str, job: &'static str, off: &str, again: impl Fn() + Clone + 'static) {
    let list = group(page, title);
    let now = chosen(&ui.settings.borrow(), job).map(|p| p.id);
    let mut first: Option<gtk::CheckButton> = None;
    for set in sets(job).into_iter().map(Some).chain([None]) {
        let (name, about) = match set {
            Some(p) if p.here() => (p.name, format!("{}. {} on this computer.", p.about, glib::format_size(p.size()))),
            Some(p) => (p.name, format!("{}. A download of {}. {}", p.about, glib::format_size(p.size()), p.terms)),
            None => ("Off", off.to_owned()),
        };
        let radio = gtk::CheckButton::builder().active(now == set.map(|p| p.id)).css_classes(["choice"]).build();
        radio.set_group(first.as_ref());
        first.get_or_insert(radio.clone());
        named(&radio, name);
        radio.set_sensitive(ui.fetch.now.get().is_none());
        let (me, again) = (ui.clone(), again.clone());
        radio.connect_toggled(move |r| {
            if r.is_active() {
                choose(&me, job, set);
                again();
            }
        });
        list.append(&row(name, &about, Some(radio.upcast_ref())));
    }
    // Built again when the download begins or ends.
    ui.fetching.replace(Some(Box::new(again)));
    if ui.fetch.busy(job) {
        page.append(&progress(ui));
    }
}

/// The sets for a job that are here, each with a way to remove it.
pub fn on_disk(ui: &Rc<Ui>, page: &gtk::Box, job: &'static str, about: &str, again: impl Fn() + Clone + 'static) {
    let here: Vec<_> = sets(job).into_iter().filter(|p| p.here()).collect();
    if here.is_empty() || ui.fetch.now.get().is_some() {
        return;
    }
    let disk = group(page, "On This Computer");
    for p in here {
        let bin = gtk::Button::builder().label("Remove").build();
        named(&bin, &format!("Remove {}", p.name));
        let (me, again) = (ui.clone(), again.clone());
        bin.connect_clicked(move |_| {
            if me.settings.borrow().jobs.get(job).is_some_and(|id| id == p.id) {
                choose(&me, job, None);
            }
            p.remove();
            again();
        });
        disk.append(&row(p.name, about, Some(bin.upcast_ref())));
    }
}

/// The switch of a job in Smart Features, or the way to its page while there
/// is nothing to turn on.
pub fn switch(ui: &Rc<Ui>, name: &str, job: &'static str, set_up: impl Fn() + 'static) -> gtk::Widget {
    let now = ui.settings.borrow().jobs.contains_key(job);
    let set = chosen(&ui.settings.borrow(), job).filter(|p| p.here()).or_else(|| sets(job).into_iter().find(|p| p.here()));
    if let Some(set) = set {
        let me = ui.clone();
        return crate::dialogs::switch(name, now, move |on| choose(&me, job, on.then_some(set)));
    }
    let b = gtk::Button::builder().label("Set Up…").build();
    named(&b, &format!("Set up {name}"));
    b.connect_clicked(move |_| set_up());
    b.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_job_has_its_folder() {
        let at = |job| sets(job)[0].at("x").to_string_lossy().into_owned();
        assert!(at("people").ends_with("/yaad/faces/x"), "what is there already is not downloaded again");
        assert!(at("search").ends_with("/yaad/search/x"));
    }
}
