//! Copies to give to others: without the place, with hidden faces, or smaller.
//! The original stays as it is.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::dialogs::{named, row, switch};
use crate::eyes::{BLUR, Spotter};
use crate::settings::Settings;
use crate::state::photos;
use crate::ui::{Ui, card, clear};

const NOTHING: Option<fn(&Rc<Ui>)> = None;
/// The long side of a smaller copy.
const SMALL: u32 = 2048;

/// What is copied, and what Yaad knows about it.
#[derive(Clone)]
struct One {
    path: PathBuf,
    taken: String,
    place: Option<(f64, f64)>,
    video: bool,
    raw: bool,
    /// Faces that are known already, as parts of the photo's sides.
    faces: Vec<[f64; 4]>,
}

#[derive(Clone, Copy, Default)]
struct Want {
    no_place: bool,
    no_faces: bool,
    small: bool,
}

impl Want {
    fn of(s: &Settings) -> Want {
        Want { no_place: s.share_no_place, no_faces: hides(s), small: s.share_small }
    }
}

/// Yaad hides faces only when it can find them.
fn hides(s: &Settings) -> bool {
    s.jobs.contains_key(BLUR.job) && BLUR.here()
}

/// The two lines about privacy, here and in Preferences.
pub fn rows(ui: &Rc<Ui>, list: &gtk::ListBox) {
    let me = ui.clone();
    let place = switch("Remove Location", ui.settings.borrow().share_no_place, move |on| {
        me.settings.borrow_mut().share_no_place = on;
        me.settings.borrow().save();
    });
    list.append(&row("Remove Location", "The copy does not say where you were", Some(&place)));
    let me = ui.clone();
    let faces = if BLUR.here() {
        switch("Blur Faces", hides(&ui.settings.borrow()), move |on| crate::get::choose(&me, BLUR.job, on.then_some(&BLUR)))
    } else {
        let busy = ui.fetch.busy(BLUR.job);
        let label = if busy { "Downloading…".into() } else { format!("Download, {}", glib::format_size(BLUR.size())) };
        let get = gtk::Button::builder().label(label).sensitive(ui.fetch.free()).build();
        named(&get, "Download what finds faces");
        get.connect_clicked(move |_| crate::get::choose(&me, BLUR.job, Some(&BLUR)));
        get.upcast()
    };
    list.append(&row("Blur Faces", "Hides the faces in the copy", Some(&faces)));
}

/// Asks what the copies may show, and where they go.
pub fn ask(ui: &Rc<Ui>, ids: &[i64]) {
    let mut all: Vec<(i64, One)> = Vec::new();
    let state = ui.state.borrow();
    for id in ids {
        let Some(i) = state.get(*id).filter(|i| all.iter().all(|a| a.0 != i.id())) else { continue };
        let faces = state.faces(i).iter().map(|f| f.place).collect();
        let file = &i.photo.file;
        let path = PathBuf::from(&*i.key.0);
        all.push((i.id(), One { path, taken: file.taken.clone(), place: file.place, video: i.is_video(), raw: i.is_raw(), faces }));
    }
    drop(state);
    let all: Vec<One> = all.into_iter().map(|a| a.1).collect();
    if all.is_empty() {
        return;
    }
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(24).margin_end(24).margin_top(4).margin_bottom(24).build();
    let foot = gtk::Box::builder().spacing(8).css_classes(["foot", "pair"]).build();
    let copy = gtk::Button::with_label("Copy");
    let save = gtk::Button::builder().label("Save to Folder…").css_classes(["suggested-action"]).build();
    let how = gtk::Label::builder().hexpand(true).xalign(0.0).css_classes(["sub"]).build();
    foot.append(&how);
    foot.append(&copy);
    foot.append(&save);
    let bar = adw::ToolbarView::new();
    bar.add_top_bar(&adw::HeaderBar::new());
    bar.set_content(Some(&body));
    bar.add_bottom_bar(&foot);
    let title = if all.len() == 1 { "Share a Safe Copy".into() } else { format!("Share {} Safe Copies", all.len()) };
    let d = adw::Dialog::builder().title(title).content_width(440).child(&bar).build();

    let fill = {
        let (ui, body) = (Rc::downgrade(ui), body.downgrade());
        let films = all.iter().filter(|o| o.video).count();
        move || {
            let (Some(ui), Some(body)) = (ui.upgrade(), body.upgrade()) else { return };
            clear(&body);
            let list = card();
            rows(&ui, &list);
            let me = ui.clone();
            let small = switch("Make It Smaller", ui.settings.borrow().share_small, move |on| {
                me.settings.borrow_mut().share_small = on;
                me.settings.borrow().save();
            });
            list.append(&row("Make It Smaller", if films > 0 { "Good for messages. Videos keep their size" } else { "Good for messages" }, Some(&small)));
            body.append(&list);
        }
    };
    fill();
    ui.fetching.replace(Some(Box::new(fill)));

    let stop = Arc::new(AtomicBool::new(false));
    let end = stop.clone();
    d.connect_closed(move |_| end.store(true, Ordering::Relaxed));
    let begin = {
        let (ui, d, body) = (ui.clone(), d.downgrade(), body.downgrade());
        let buttons = [copy.downgrade(), save.downgrade()];
        let how = how.downgrade();
        Rc::new(move |to: Option<PathBuf>| {
            let (Some(d), Some(body), Some(how)) = (d.upgrade(), body.upgrade(), how.upgrade()) else { return };
            body.set_sensitive(false);
            buttons.iter().filter_map(glib::WeakRef::upgrade).for_each(|b| b.set_sensitive(false));
            make(&ui, all.clone(), to, stop.clone(), &d, &how);
        })
    };
    let go = begin.clone();
    copy.connect_clicked(move |_| go(None));
    let (me, dialog) = (ui.clone(), d.downgrade());
    save.connect_clicked(move |_| {
        let ask = gtk::FileDialog::builder().title("Save to Folder").accept_label("Save Here").modal(true).build();
        let (go, dialog) = (begin.clone(), dialog.clone());
        ask.select_folder(Some(&me.window), gio::Cancellable::NONE, move |r| {
            if let (Some(to), Some(_)) = (r.ok().and_then(|f| f.path()), dialog.upgrade()) {
                go(Some(to));
            }
        });
    });
    d.present(Some(&ui.window));
}

/// The copies that are on the clipboard.
fn shelf() -> PathBuf {
    glib::user_cache_dir().join("yaad/share")
}

/// Nothing is on the clipboard any more.
pub fn tidy() {
    let _ = std::fs::remove_dir_all(shelf());
}

/// `to`: a folder, or the clipboard.
fn make(ui: &Rc<Ui>, all: Vec<One>, to: Option<PathBuf>, stop: Arc<AtomicBool>, d: &adw::Dialog, how: &gtk::Label) {
    let want = Want::of(&ui.settings.borrow());
    let threads = ui.settings.borrow().threads();
    let (tell, told) = async_channel::unbounded();
    let (clip, many) = (to.is_none(), all.len());
    let work = gio::spawn_blocking(move || {
        if clip {
            tidy();
        }
        let dir = to.unwrap_or_else(shelf);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut spot = if want.no_faces && all.iter().any(|o| !o.video) { Some(Spotter::new(threads)?) } else { None };
        let (mut done, mut wrong, mut faces) = (Vec::new(), Vec::new(), 0);
        for (n, one) in all.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let _ = tell.try_send(n + 1);
            match safe(one, want, &dir, &mut spot) {
                Ok((file, hidden)) => {
                    faces += hidden;
                    // Some files say only this way when they were taken.
                    let old = std::fs::metadata(&one.path).and_then(|m| m.modified());
                    let _ = old.and_then(|t| std::fs::File::options().append(true).open(&file)?.set_modified(t));
                    done.push(file);
                }
                Err(e) => wrong.push(e),
            }
        }
        // For apps that take a picture and not a file.
        let look = match &done[..] {
            [file] if clip && !all[0].video => crate::photo::make(file, SMALL).ok(),
            _ => None,
        };
        Ok::<_, String>((dir, done, wrong, faces, look, stop.load(Ordering::Relaxed)))
    });
    let (ui, d, how) = (ui.clone(), d.clone(), how.downgrade());
    how.upgrade().inspect(|h| h.set_label("Copying…"));
    glib::spawn_future_local(async move {
        while let Ok(n) = told.recv().await {
            if let Some(h) = how.upgrade().filter(|_| many > 1) {
                h.set_label(&format!("Copying {n} of {many}"));
            }
        }
        let made = work.await.unwrap_or_else(|_| Err("Something went wrong.".into()));
        let (dir, done, wrong, faces, look, stopped) = match made {
            Ok(m) => m,
            Err(e) => {
                d.close();
                return ui.say(&format!("The copy can’t be made. {e}"), NOTHING);
            }
        };
        if stopped {
            return;
        }
        d.close();
        ui.select(false);
        let mut text = match (done.len(), clip) {
            (0, _) => "Nothing was copied".to_owned(),
            (1, true) => "Safe copy is on the clipboard".into(),
            (1, false) => "Safe copy saved".into(),
            (n, true) => format!("{n} safe copies are on the clipboard"),
            (n, false) => format!("{n} safe copies saved"),
        };
        if want.no_faces && !done.is_empty() {
            text += &match faces {
                0 => ". No faces were found".into(),
                1 => ". 1 face is hidden".into(),
                n => format!(". {n} faces are hidden"),
            };
        }
        if let Some(why) = wrong.first() {
            text += &format!(". {} left out: {why}", photos(wrong.len()));
        }
        if done.is_empty() {
            return ui.say(&text, NOTHING);
        }
        if !clip {
            return ui.tell(&text, "Show", 8, move |ui| {
                gtk::FileLauncher::new(Some(&gio::File::for_path(&dir))).launch(Some(&ui.window), gio::Cancellable::NONE, |_| ());
            });
        }
        let files: Vec<_> = done.iter().map(gio::File::for_path).collect();
        let mut offer = vec![gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value())];
        // GDK knows how to write a texture only when it is called just that.
        offer.extend(look.map(|p| {
            let t: gdk::Texture = crate::thumbs::to_texture(p).upcast();
            gdk::ContentProvider::for_value(&t.to_value())
        }));
        let put = ui.window.clipboard().set_content(Some(&gdk::ContentProvider::new_union(&offer)));
        ui.say(if put.is_ok() { &text } else { "The clipboard can’t be used" }, NOTHING);
    });
}

/// Makes one copy in `dir`. Says where it is, and how many faces it hides.
fn safe(one: &One, want: Want, dir: &Path, spot: &mut Option<Spotter>) -> Result<(PathBuf, usize), String> {
    let ending = one.path.extension().unwrap_or_default().to_string_lossy().into_owned();
    let as_it_is = |to: PathBuf| std::fs::read(&one.path).map_err(|e| e.to_string()).and_then(|b| put(&to, &b)).map(|()| (to, 0));
    if one.video {
        if want.no_faces {
            return Err("Yaad can’t hide faces in a video".into());
        }
        let to = free(dir, &one.path, &ending);
        if want.no_place {
            yaad_copy::film::without_place(&one.path, &to).map_err(|e| format!("the place can’t be taken out, {e}"))?;
        } else {
            let copy = || {
                let mut new = std::fs::File::create_new(&to)?;
                std::io::copy(&mut std::fs::File::open(&one.path)?, &mut new)
            };
            copy().map_err(|e: std::io::Error| e.to_string())?;
        }
        return Ok((to, 0));
    }
    // Not everybody can open a RAW.
    if !want.no_faces && !want.small && !one.raw {
        // These have no words in them.
        if !want.no_place || ["gif", "bmp"].iter().any(|e| ending.eq_ignore_ascii_case(e)) {
            return as_it_is(free(dir, &one.path, &ending));
        }
        if let Some(bytes) = yaad_copy::without_place(&one.path) {
            let to = free(dir, &one.path, &ending);
            return put(&to, &bytes).map(|()| (to, 0));
        }
    }
    let mut img = crate::photo::make(&one.path, if want.small { SMALL } else { u32::MAX })?;
    let mut faces = Vec::new();
    if let Some(spot) = spot {
        faces = spot.find(&img)?;
        // One that is known, and that the network missed this time.
        let new = one.faces.iter().filter(|f| f[2] > 0.0 && !faces.iter().any(|o| share(f, o) > 0.3)).copied().collect::<Vec<_>>();
        faces.extend(new);
        yaad_edit::blur(&mut img, &faces);
    }
    let jpeg = yaad_copy::dress(yaad_thumb::jpeg(&img)?, &one.path, &one.taken, one.place.filter(|_| !want.no_place));
    let to = free(dir, &one.path, "jpg");
    put(&to, &jpeg).map(|()| (to, faces.len()))
}

/// How much of the smaller of two places is in the other.
fn share(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let along = |i: usize| ((a[i] + a[i + 2]).min(b[i] + b[i + 2]) - a[i].max(b[i])).max(0.0);
    along(0) * along(1) / (a[2] * a[3]).min(b[2] * b[3]).max(f64::MIN_POSITIVE)
}

/// The photo's own name, with a number if there is one like it.
fn free(dir: &Path, path: &Path, ending: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = |n: u32| dir.join(if n < 2 { format!("{stem}.{ending}") } else { format!("{stem} ({n}).{ending}") });
    (1..).map(name).find(|to| !to.exists()).unwrap_or_else(|| name(1))
}

/// Write a file that isn't there yet, whole or not at all.
pub fn put(to: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut f = std::fs::File::create_new(to).map_err(|e| e.to_string())?;
    f.write_all(bytes).and_then(|()| f.sync_all()).map_err(|e| {
        let _ = std::fs::remove_file(to);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_copy_has_its_own_name() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.png");
        std::fs::write(&photo, "x").unwrap();
        assert_eq!(free(dir.path(), &photo, "png").file_name().unwrap(), "a (2).png");
        assert_eq!(free(dir.path(), &photo, "jpg").file_name().unwrap(), "a.jpg");
        assert!(put(&photo, b"y").is_err() && std::fs::read(&photo).unwrap() == b"x");
    }

    #[test]
    fn the_same_face_is_counted_once() {
        assert!(share(&[0.1, 0.1, 0.2, 0.2], &[0.12, 0.1, 0.2, 0.2]) > 0.8);
        assert!(share(&[0.1, 0.1, 0.2, 0.2], &[0.5, 0.1, 0.2, 0.2]) == 0.0);
    }
}
