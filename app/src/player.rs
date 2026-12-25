//! Plays a video where its picture is, with the buttons for it. GTK does the
//! work, with GStreamer. Nothing is loaded before somebody wants to see it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::dialogs::named;

/// The picture is needed again. It may say what went wrong.
type Over = Box<dyn Fn(Option<&str>)>;

pub struct Player {
    pub bar: gtk::Box,
    picture: gtk::Picture,
    button: gtk::Button,
    now: gtk::Label,
    line: gtk::Scale,
    long: gtk::Label,
    mute: gtk::Button,
    /// The file, if a video is shown, and its length as the library knows it.
    file: RefCell<Option<(String, f64)>>,
    film: RefCell<Option<gtk::MediaFile>>,
    /// Without buttons, once, and then the photo is there again.
    live: Cell<bool>,
    /// For all videos, until Yaad is closed.
    quiet: Cell<bool>,
    /// Where to go next. A long jump takes a moment, and somebody who slides
    /// along the line makes many.
    want: Cell<Option<f64>>,
    second: Cell<i64>,
    /// How far this one has to be turned.
    quarters: Cell<u8>,
    /// Keeps the screen on.
    awake: Cell<u32>,
    over: RefCell<Over>,
}

/// `0:07`, `12:30`, `1:02:03`
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

impl Player {
    pub fn new(picture: &gtk::Picture) -> Rc<Player> {
        let button = |icon: &str| gtk::Button::builder().icon_name(icon).focus_on_click(false).valign(gtk::Align::Center).css_classes(["flat", "image-button"]).build();
        let (play, mute) = (button("yaad-play-symbolic"), button("yaad-sound-symbolic"));
        let (now, long) = (gtk::Label::new(None), gtk::Label::new(None));
        let line = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 1.0);
        line.set_draw_value(false);
        line.set_hexpand(true);
        named(&line, "Video position");
        let bar = gtk::Box::builder()
            .css_classes(["player"])
            .spacing(8)
            .valign(gtk::Align::End)
            .margin_start(16)
            .margin_end(16)
            .margin_bottom(12)
            .accessible_role(gtk::AccessibleRole::Group)
            .visible(false)
            .build();
        named(&bar, "Video controls");
        for w in [play.upcast_ref::<gtk::Widget>(), now.upcast_ref(), line.upcast_ref(), long.upcast_ref(), mute.upcast_ref()] {
            bar.append(w);
        }
        let me = Rc::new(Player {
            bar, picture: picture.clone(), button: play, now, line, long, mute,
            file: RefCell::default(),
            film: RefCell::default(),
            live: Cell::default(),
            quiet: Cell::default(),
            want: Cell::default(),
            second: Cell::new(-1),
            quarters: Cell::default(),
            awake: Cell::default(),
            over: RefCell::new(Box::new(|_| {})),
        });
        let weak = Rc::downgrade(&me);
        me.button.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.flip();
            }
        });
        let weak = Rc::downgrade(&me);
        me.mute.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.hush();
            }
        });
        let weak = Rc::downgrade(&me);
        me.line.connect_change_value(move |_, _, to| {
            if let Some(p) = weak.upgrade() {
                p.go_to(to);
            }
            glib::Propagation::Proceed
        });
        me
    }

    pub fn when_over(&self, f: impl Fn(Option<&str>) + 'static) {
        *self.over.borrow_mut() = Box::new(f);
    }

    /// A video is shown: its buttons, and nothing more yet.
    pub fn open(&self, file: &str, seconds: f64) {
        self.close();
        self.file.replace(Some((file.to_owned(), seconds)));
        self.line.set_range(0.0, seconds.max(0.1));
        self.line.set_increments(1.0, 5.0);
        self.line.set_value(0.0);
        self.long.set_text(&clock(seconds));
        self.second.set(-1);
        self.tick(0.0);
        self.faces();
        self.bar.set_visible(true);
    }

    pub fn close(&self) {
        self.stop();
        self.file.replace(None);
        self.bar.set_visible(false);
    }

    /// The memory goes back at once.
    fn stop(&self) {
        self.live.set(false);
        self.want.set(None);
        let film = self.film.take();
        if let Some(f) = film {
            f.set_playing(false);
            f.clear();
        }
        self.wake(false);
    }

    /// Is a video in the place of the picture?
    pub fn is_on(&self) -> bool {
        self.film.borrow().is_some()
    }

    pub fn has_film(&self) -> bool {
        self.file.borrow().is_some()
    }

    pub fn on_line(&self) -> bool {
        self.line.has_focus()
    }

    /// The video of a Live Photo, once.
    pub fn once(self: &Rc<Self>, file: &str) {
        self.stop();
        self.live.set(true);
        self.load(file).play();
    }

    pub fn flip(self: &Rc<Self>) {
        let Some((file, _)) = self.file.borrow().clone() else { return };
        let film = self.film.borrow().clone();
        let film = film.unwrap_or_else(|| self.load(&file));
        if film.is_playing() {
            return film.pause();
        }
        if film.is_ended() {
            film.seek(0);
        }
        film.play();
    }

    pub fn hush(&self) {
        self.quiet.set(!self.quiet.get());
        if let Some(f) = &*self.film.borrow() {
            f.set_muted(self.quiet.get());
        }
        self.faces();
    }

    fn go_to(self: &Rc<Self>, to: f64) {
        let Some((file, long)) = self.file.borrow().clone() else { return };
        let film = self.film.borrow().clone();
        let film = film.unwrap_or_else(|| self.load(&file));
        let to = to.clamp(0.0, long);
        self.want.set(Some(to));
        self.tick(to);
        self.jump(&film);
    }

    /// Go where somebody wants to be, if it can already.
    fn jump(&self, film: &gtk::MediaFile) {
        if film.is_prepared()
            && !film.is_seeking()
            && let Some(to) = self.want.take()
        {
            film.seek((to * 1e6) as i64);
        }
    }

    fn load(self: &Rc<Self>, file: &str) -> gtk::MediaFile {
        // GTK plays with the same GStreamer: it can't reach the web either.
        if let Err(e) = yaad_film::ready() {
            eprintln!("yaad: videos: {e}");
        }
        let film = gtk::MediaFile::for_filename(file);
        film.set_muted(self.quiet.get());
        self.quarters.set(yaad_scan::film::quarters(file.as_ref()));
        let on = |name: &str, f: fn(&Rc<Player>, &gtk::MediaFile)| {
            let weak = Rc::downgrade(self);
            film.connect_notify_local(Some(name), move |film, _| {
                // One that was left may still have something to say.
                if let Some(p) = weak.upgrade().filter(|p| p.film.borrow().as_ref() == Some(film)) {
                    f(&p, film);
                }
            });
        };
        on("prepared", |p, film| {
            if film.is_prepared() {
                p.show(film);
                p.jump(film);
            }
        });
        on("seeking", |p, film| p.jump(film));
        on("timestamp", |p, film| {
            // GStreamer plays the sound alone if it can't read the pictures.
            if film.intrinsic_width() == 0 && film.is_playing() && film.timestamp() > 700_000 {
                return p.fail("The codec for it may be missing.");
            }
            if p.want.get().is_none() && !film.is_seeking() {
                p.tick(film.timestamp() as f64 / 1e6);
            }
        });
        on("playing", |p, film| {
            p.faces();
            p.wake(film.is_playing());
        });
        on("ended", |p, film| {
            if film.is_ended() {
                p.wake(false);
                if p.live.get() {
                    p.stop();
                    (p.over.borrow())(None);
                } else {
                    p.faces();
                }
            }
        });
        on("error", |p, film| {
            if let Some(e) = film.error() {
                eprintln!("yaad: {e}");
                p.fail(e.message());
            }
        });
        let weak = Rc::downgrade(self);
        film.connect_invalidate_size(move |film| {
            if let Some(p) = weak.upgrade().filter(|p| p.film.borrow().as_ref() == Some(film)) {
                p.show(film);
            }
        });
        self.film.replace(Some(film.clone()));
        film
    }

    /// In the place of the picture, as soon as there is something to see.
    fn show(&self, film: &gtk::MediaFile) {
        if film.intrinsic_width() > 0 {
            self.picture.set_paintable(Some(&crate::turned::upright(film, self.quarters.get())));
        }
    }

    fn fail(&self, why: &str) {
        self.stop();
        self.tick(0.0);
        self.faces();
        (self.over.borrow())(Some(why));
    }

    /// The words change once a second, the line as often as it can be seen.
    fn tick(&self, at: f64) {
        self.line.set_value(at);
        if self.second.replace(at.round() as i64) != at.round() as i64 {
            self.now.set_text(&clock(at));
        }
    }

    /// Each button says what it will do.
    fn faces(&self) {
        let on = self.film.borrow().as_ref().is_some_and(|f| f.is_playing() && !f.is_ended());
        self.button.set_icon_name(if on { "yaad-pause-symbolic" } else { "yaad-play-symbolic" });
        self.button.set_tooltip_text(Some(if on { "Pause Video (Space)" } else { "Play Video (Space)" }));
        let quiet = self.quiet.get();
        self.mute.set_icon_name(if quiet { "yaad-mute-symbolic" } else { "yaad-sound-symbolic" });
        self.mute.set_tooltip_text(Some(if quiet { "Sound On (M)" } else { "Mute (M)" }));
    }

    fn wake(&self, on: bool) {
        let Some(app) = gtk::gio::Application::default().and_downcast::<gtk::Application>() else { return };
        let old = self.awake.replace(0);
        if old != 0 {
            app.uninhibit(old);
        }
        if on {
            self.awake.set(app.inhibit(app.active_window().as_ref(), gtk::ApplicationInhibitFlags::IDLE, Some("A video plays")));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn says_how_long() {
        assert_eq!([0.0, 6.6, 750.0, 3723.0].map(super::clock), ["0:00", "0:07", "12:30", "1:02:03"]);
    }
}
