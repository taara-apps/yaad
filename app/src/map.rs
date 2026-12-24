//! The world, with pins on it. It is drawn from outlines that come with Yaad.
//! If a person wants streets, those come from OpenStreetMap.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{cairo, gdk, gio, glib, graphene, gsk};
use yaad_place::{Pin, World};
use yaad_streets::Piece;

/// Width of a pin. Those that would cover each other are one pin.
const PIN: i32 = 52;
/// The widest view: the whole world. Then what shows without streets, 6
/// degrees, and with them.
const WORLD: View = View { x: 0.5, y: 0.44, wide: 1.0 };
const NEAREST: f64 = 6.0 / 360.0;
/// The streets begin at 30 degrees: before that, the outlines say more.
const STREETS: f64 = 30.0 / 360.0;
/// From here on, each photo stands where it was taken.
const FINE: f64 = 0.4 / 360.0;
/// Pieces of the map to keep in memory: about 20 MB.
const PIECES: usize = 80;
/// And on the disk, in bytes.
const DISK: u64 = 100 << 20;

/// The middle, and how much of the world is seen from left to right.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub wide: f64,
}

/// Something on the map: where, and how much weight it has.
pub type Thing = (f64, f64, usize);
/// If they are photos, and which are in it → the pin.
type Pins = HashMap<(bool, Vec<usize>), (gtk::Widget, Pin)>;
type Make = Box<dyn Fn(&[usize], bool) -> gtk::Widget>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Map {
        pub world: RefCell<Option<Rc<World>>>,
        pub view: Cell<View>,
        /// What to look at when the size is known.
        pub wish: RefCell<Option<Vec<(f64, f64)>>>,
        pub places: RefCell<Vec<Thing>>,
        pub photos: RefCell<Vec<Thing>>,
        pub pins: RefCell<Pins>,
        pub make: RefCell<Option<Make>>,
        pub moved: RefCell<Option<Box<dyn Fn()>>>,
        pub moving: RefCell<Option<adw::TimedAnimation>>,
        pub streets: Cell<bool>,
        pub pieces: RefCell<HashMap<Piece, (Option<gdk::Texture>, u64)>>,
        pub asked: RefCell<HashSet<Piece>>,
        pub wanted: RefCell<Vec<Piece>>,
        pub clock: Cell<u64>,
        /// Pieces couldn't be had: don't ask for more until then.
        pub pause: Cell<i64>,
        pub failed: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Map {
        const NAME: &'static str = "YaadMap";
        type Type = super::Map;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Map {
        fn constructed(&self) {
            self.parent_constructed();
            self.view.set(WORLD);
            self.obj().listen();
        }

        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Map {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Horizontal {
                return (0, 600, -1, -1);
            }
            // On a phone it would be too low to touch anything.
            let h = ((f64::from(for_size) / 2.3) as i32).max(260);
            (h, h, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let map = self.obj();
            if let Some(points) = self.wish.take() {
                self.view.set(map.around(&points));
            }
            self.view.set(map.held(self.view.get()));
            for (w, pin) in self.pins.borrow().values() {
                let (x, y) = map.on_screen(pin.x, pin.y);
                let size = |o| w.measure(o, -1).1;
                let (wide, tall) = (size(gtk::Orientation::Horizontal), size(gtk::Orientation::Vertical));
                let near = |p: f64, most: i32| p > -f64::from(PIN) && p < f64::from(most + PIN);
                let seen = near(x, width) && near(y, height);
                // Nobody can move the world to see the rest of a pin.
                let whole = |p: f64, most: i32| {
                    let (half, most) = (f64::from(PIN) / 2.0, f64::from(most));
                    if (0.0..=most).contains(&p) && most > 2.0 * half { p.clamp(half, most - half) } else { p }
                };
                let all = map.is_world();
                let (x, y) = if all { (whole(x, width), whole(y, height)) } else { (x, y) };
                w.set_child_visible(seen);
                if seen {
                    let to = gdk::Rectangle::new(x.round() as i32 - wide / 2, y.round() as i32 - tall / 2, wide, tall);
                    w.size_allocate(&to, -1);
                }
            }
        }

        fn snapshot(&self, s: &gtk::Snapshot) {
            self.obj().draw(s);
            self.parent_snapshot(s);
        }
    }
}

glib::wrapper! {
    pub struct Map(ObjectSubclass<imp::Map>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

struct Colours {
    sea: u32,
    land: u32,
    line: u32,
}

const LIGHT: Colours = Colours { sea: 0xdf_e4e9, land: 0xff_ffff, line: 0xc5_ccd3 };
const DARK: Colours = Colours { sea: 0x24_2426, land: 0x3a_3a3c, line: 0x56_565a };

fn colour(c: &cairo::Context, rgb: u32, alpha: f64) {
    let part = |n: u32| f64::from(rgb >> n & 255) / 255.0;
    c.set_source_rgba(part(16), part(8), part(0), alpha);
}

impl Map {
    /// `make` builds a pin for some things; it hears if they are photos.
    pub fn new(make: impl Fn(&[usize], bool) -> gtk::Widget + 'static) -> Map {
        let map: Map = glib::Object::builder().property("focusable", true).property("overflow", gtk::Overflow::Hidden).build();
        map.imp().make.replace(Some(Box::new(make)));
        map.add_css_class("map");
        map.update_property(&[gtk::accessible::Property::Label("Map. Plus and minus zoom, the arrow keys move it.")]);
        map
    }

    fn listen(&self) {
        adw::StyleManager::default().connect_dark_notify(glib::clone!(#[weak(rename_to = me)] self, move |_| me.queue_draw()));
        // Drag it.
        let from = Rc::new(Cell::new(View::default()));
        let drag = gtk::GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(#[weak(rename_to = me)] self, #[strong] from, move |_, _, _| {
            me.halt();
            from.set(me.imp().view.get());
        }));
        drag.connect_drag_update(glib::clone!(#[weak(rename_to = me)] self, #[strong] from, move |g, x, y| {
            // A finger that shakes is not a drag.
            if x.hypot(y) < 6.0 && me.imp().view.get() == from.get() {
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            let (v, by) = (from.get(), me.per_pixel());
            me.see(View { x: v.x - x * by, y: v.y - y * by, ..v });
        }));
        self.add_controller(drag);
        // Two fingers.
        let zoom = gtk::GestureZoom::new();
        zoom.connect_begin(glib::clone!(#[weak(rename_to = me)] self, #[strong] from, move |g, _| {
            g.set_state(gtk::EventSequenceState::Claimed);
            me.halt();
            from.set(me.imp().view.get());
        }));
        zoom.connect_scale_changed(glib::clone!(#[weak(rename_to = me)] self, move |g, by| {
            let at = g.bounding_box_center().unwrap_or_else(|| me.centre());
            me.imp().view.set(from.get());
            me.see(me.closer(by, at));
        }));
        self.add_controller(zoom);
        // The wheel moves the page. With Ctrl, it is for the map.
        let mouse = Rc::new(Cell::new(None));
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(#[strong] mouse, move |_, x, y| mouse.set(Some((x, y)))));
        self.add_controller(motion);
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.connect_scroll(glib::clone!(#[weak(rename_to = me)] self, #[upgrade_or] glib::Propagation::Proceed, move |w, _, y| {
            if !w.current_event_state().contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            me.halt();
            let step = if w.unit() == gdk::ScrollUnit::Surface { y / 50.0 } else { y };
            me.see(me.closer((-step * 0.35).exp(), mouse.get().unwrap_or_else(|| me.centre())));
            glib::Propagation::Stop
        }));
        self.add_controller(wheel);
        let twice = gtk::GestureClick::new();
        twice.connect_pressed(glib::clone!(#[weak(rename_to = me)] self, move |_, n, x, y| {
            me.grab_focus();
            if n == 2 {
                me.glide(me.closer(2.0, (x, y)));
            }
        }));
        self.add_controller(twice);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(#[weak(rename_to = me)] self, #[upgrade_or] glib::Propagation::Proceed, move |_, key, _, held| {
            if held.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let (v, step) = (me.imp().view.get(), 80.0 * me.per_pixel());
            match key {
                gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => me.zoom(2.0),
                gdk::Key::minus | gdk::Key::KP_Subtract => me.zoom(0.5),
                // Pins have the arrow keys for the focus.
                _ if !me.is_focus() => return glib::Propagation::Proceed,
                gdk::Key::Left => me.see(View { x: v.x - step, ..v }),
                gdk::Key::Right => me.see(View { x: v.x + step, ..v }),
                gdk::Key::Up => me.see(View { y: v.y - step, ..v }),
                gdk::Key::Down => me.see(View { y: v.y + step, ..v }),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }));
        self.add_controller(keys);
    }

    // ---------------------------------------------------------- the view

    fn centre(&self) -> (f64, f64) {
        (f64::from(self.width()) / 2.0, f64::from(self.height()) / 2.0)
    }

    /// How much of the world one pixel is.
    fn per_pixel(&self) -> f64 {
        self.imp().view.get().wide / f64::from(self.width().max(1))
    }

    fn on_screen(&self, x: f64, y: f64) -> (f64, f64) {
        let (v, by, (cx, cy)) = (self.imp().view.get(), self.per_pixel(), self.centre());
        ((x - v.x) / by + cx, (y - v.y) / by + cy)
    }

    /// The view after zooming in `by` times, with this point staying where it is.
    fn closer(&self, by: f64, at: (f64, f64)) -> View {
        let (v, one, (cx, cy)) = (self.imp().view.get(), self.per_pixel(), self.centre());
        let wide = (v.wide / by).clamp(self.least(), 1.0);
        let still = 1.0 - wide / v.wide;
        View { x: v.x + (at.0 - cx) * one * still, y: v.y + (at.1 - cy) * one * still, wide }
    }

    /// The closest view: a piece of the map for each 256 pixels.
    fn least(&self) -> f64 {
        match self.imp().streets.get() {
            true => f64::from(self.width().max(1)) / 256.0 / f64::from(1u32 << (yaad_streets::MOST - 1)),
            false => NEAREST,
        }
    }

    /// Keeps the world in the window.
    fn held(&self, v: View) -> View {
        let wide = v.wide.clamp(self.least(), 1.0);
        let high = wide * f64::from(self.height()) / f64::from(self.width().max(1));
        // Nobody takes photos much further north or south than this.
        let (top, bottom) = (0.03, 0.78);
        let y = if high >= bottom - top { WORLD.y } else { v.y.clamp(top + high / 2.0, bottom - high / 2.0) };
        View { x: v.x.clamp(wide / 2.0, 1.0 - wide / 2.0), y, wide }
    }

    /// A view with all these points in it.
    fn around(&self, points: &[(f64, f64)]) -> View {
        let ends = |f: fn(&(f64, f64)) -> f64| {
            points.iter().map(f).fold((f64::MAX, f64::MIN), |e, p| (e.0.min(p), e.1.max(p)))
        };
        let ((left, right), (top, bottom)) = (ends(|p| p.0), ends(|p| p.1));
        if left > right {
            return WORLD;
        }
        let (w, h) = (f64::from(self.width().max(200)), f64::from(self.height().max(200)));
        let room = |size: f64| size / (size - f64::from(PIN) * 1.8).max(40.0);
        let least = if self.imp().streets.get() { self.least() * 16.0 } else { 14.0 / 360.0 };
        let wide = ((right - left) * room(w)).max((bottom - top) * room(h) * w / h).max(least);
        if wide > 0.6 {
            return WORLD;
        }
        View { x: f64::midpoint(left, right), y: f64::midpoint(top, bottom), wide }
    }

    fn halt(&self) {
        if let Some(a) = self.imp().moving.take() {
            a.pause();
        }
    }

    fn see(&self, v: View) {
        let v = self.held(v);
        if v == self.imp().view.get() {
            return;
        }
        let turned = v.wide != self.imp().view.replace(v).wide;
        if turned {
            self.pin();
        }
        self.queue_allocate();
        self.queue_draw();
        if let Some(f) = &*self.imp().moved.borrow() {
            f();
        }
    }

    fn glide(&self, to: View) {
        self.halt();
        let (from, to) = (self.imp().view.get(), self.held(to));
        let weak = self.downgrade();
        let step = adw::CallbackAnimationTarget::new(move |t| {
            let Some(me) = weak.upgrade() else { return };
            // Each step is as many times closer as the one before it.
            let wide = from.wide * (to.wide / from.wide).powf(t);
            let share = if (to.wide - from.wide).abs() < 1e-12 { t } else { (wide - from.wide) / (to.wide - from.wide) };
            me.see(View { x: from.x + (to.x - from.x) * share, y: from.y + (to.y - from.y) * share, wide });
        });
        let a = adw::TimedAnimation::new(self, 0.0, 1.0, 350, step);
        a.play();
        self.imp().moving.replace(Some(a));
    }

    pub fn zoom(&self, by: f64) {
        self.glide(self.closer(by, self.centre()));
    }

    /// Show all of these, or the world if there are none.
    pub fn show(&self, points: &[(f64, f64)]) {
        self.glide(self.around(points));
    }

    /// The same, without moving there, as soon as there is a size.
    pub fn start(&self, points: Vec<(f64, f64)>) {
        self.imp().wish.replace(Some(points));
        self.queue_allocate();
    }

    pub fn is_world(&self) -> bool {
        self.imp().view.get().wide > 0.95
    }

    /// Can it go closer, and further away?
    pub fn can(&self) -> (bool, bool) {
        let w = self.imp().view.get().wide;
        (w > self.least() * 1.01, w < 0.99)
    }

    /// Would these be apart from each other from close by?
    pub fn apart(&self, points: &[(f64, f64)]) -> bool {
        let one = self.least() / f64::from(self.width().max(1));
        points.iter().any(|p| (p.0 - points[0].0).hypot(p.1 - points[0].1) / one > f64::from(PIN))
    }

    pub fn connect_moved(&self, f: impl Fn() + 'static) {
        self.imp().moved.replace(Some(Box::new(f)));
    }

    // ---------------------------------------------------------- the pins

    /// Places for the outlines, and photos for the streets.
    pub fn set_things(&self, places: Vec<Thing>, photos: Vec<Thing>) {
        self.imp().places.replace(places);
        self.imp().photos.replace(photos);
        for (_, (w, _)) in self.imp().pins.borrow_mut().drain() {
            w.unparent();
        }
        self.pin();
        self.queue_allocate();
    }

    pub fn set_streets(&self, on: bool) {
        if self.imp().streets.replace(on) != on {
            self.imp().pause.set(0);
            if on {
                trim(DISK);
            }
            self.imp().pieces.borrow_mut().clear();
            self.imp().view.set(self.held(self.imp().view.get()));
            self.pin();
            self.queue_allocate();
            self.queue_draw();
        }
    }

    /// Shows streets right now, so it has to say whose they are.
    pub fn has_streets(&self) -> bool {
        self.imp().streets.get() && self.imp().view.get().wide < STREETS
    }

    /// Streets were asked for, and didn't come.
    pub fn failed(&self) -> bool {
        self.has_streets() && self.imp().failed.get()
    }

    fn pin(&self) {
        let i = self.imp();
        if self.width() == 0 && i.wish.borrow().is_none() {
            return;
        }
        let wide = i.view.get().wide;
        let fine = i.streets.get() && wide < FINE;
        let all = if fine { i.photos.borrow() } else { i.places.borrow() };
        let gap = f64::from(PIN) * wide / f64::from(self.width().max(300));
        let mut old = i.pins.take();
        let mut new = HashMap::new();
        for pin in yaad_place::pins(&all, gap) {
            let key = (fine, pin.of.clone());
            let w = match old.remove(&key) {
                Some((w, _)) => w,
                None => {
                    let make = i.make.borrow();
                    let Some(make) = &*make else { return };
                    let w = make(&pin.of, fine);
                    w.set_parent(self);
                    w
                }
            };
            new.insert(key, (w, pin));
        }
        for (_, (w, _)) in old {
            w.unparent();
        }
        i.pins.replace(new);
    }

    // ---------------------------------------------------------- drawing

    fn draw(&self, s: &gtk::Snapshot) {
        let i = self.imp();
        let world = i.world.borrow_mut().get_or_insert_with(|| Rc::new(yaad_place::world())).clone();
        let dark = adw::StyleManager::default().is_dark();
        let (w, h) = (self.width() as f32, self.height() as f32);
        let all = graphene::Rect::new(0.0, 0.0, w, h);
        let c = s.append_cairo(&all);
        self.outlines(&c, &world, if dark { &DARK } else { &LIGHT });
        drop(c);
        if self.has_streets() {
            self.streets(s, dark);
        }
    }

    fn outlines(&self, c: &cairo::Context, world: &World, how: &Colours) {
        let (w, h) = (f64::from(self.width()), f64::from(self.height()));
        let wide = self.imp().view.get().wide;
        colour(c, how.sea, 1.0);
        let _ = c.paint();
        // Only the lines that are in the window, and no points closer to each
        // other than the eye can see.
        let trace = |lines: &[yaad_place::Line], area: bool| {
            for l in lines {
                let (mut left, mut top, mut right, mut bottom) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
                let points = l.iter().map(|p| self.on_screen(f64::from(p.0), f64::from(p.1)));
                for (x, y) in points.clone() {
                    (left, right, top, bottom) = (left.min(x), right.max(x), top.min(y), bottom.max(y));
                }
                if right < 0.0 || bottom < 0.0 || left > w || top > h || area && right - left < 0.7 && bottom - top < 0.7 {
                    continue;
                }
                let mut last = (f64::MIN, f64::MIN);
                let end = l.len() - 1;
                for (n, (x, y)) in points.enumerate() {
                    if n == 0 {
                        c.move_to(x, y);
                    } else if n == end || (x - last.0).abs() + (y - last.1).abs() > 0.8 {
                        c.line_to(x, y);
                    } else {
                        continue;
                    }
                    last = (x, y);
                }
                if area {
                    c.close_path();
                }
            }
        };
        c.set_line_join(cairo::LineJoin::Round);
        c.set_line_width(1.0);
        trace(&world.land, true);
        colour(c, how.land, 1.0);
        let _ = c.fill_preserve();
        colour(c, how.line, 1.0);
        let _ = c.stroke();
        if wide < 0.25 {
            trace(&world.lakes, true);
            colour(c, how.sea, 1.0);
            let _ = c.fill_preserve();
            colour(c, how.line, 1.0);
            let _ = c.stroke();
            trace(&world.regions, false);
            colour(c, how.line, 0.5);
            let _ = c.stroke();
        }
        trace(&world.borders, false);
        colour(c, how.line, 1.0);
        let _ = c.stroke();
        // Where people don't agree, the map doesn't say who is right.
        trace(&world.disputed, false);
        c.set_dash(&[3.0, 3.0], 0.0);
        let _ = c.stroke();
    }

    fn streets(&self, s: &gtk::Snapshot, dark: bool) {
        let i = self.imp();
        let (v, by, (cx, cy)) = (i.view.get(), self.per_pixel(), self.centre());
        let sharp = crate::look::scale(self);
        let zoom = (1.0 / (256.0 * by) * sharp.min(1.5)).log2().round().clamp(0.0, f64::from(yaad_streets::MOST)) as u8;
        let part = [v.x - cx * by, v.y - cy * by, v.x + cx * by, v.y + cy * by];
        let now = yaad_streets::cover(zoom, part);
        i.clock.set(i.clock.get() + 1);
        if dark {
            // The same map with light and dark the other way round, and its
            // colours as they were.
            let mut m = [
                0.574, -0.426, -0.426, 0.0,
                -1.430, -0.430, -1.430, 0.0,
                -0.144, -0.144, 0.856, 0.0,
                0.0, 0.0, 0.0, 1.0,
            ].map(|x: f32| x * 0.86);
            m[15] = 1.0;
            s.push_color_matrix(&graphene::Matrix::from_float(m), &graphene::Vec4::new(0.92, 0.92, 0.92, 0.0));
        }
        let mut pieces = i.pieces.borrow_mut();
        // Larger pieces stay below until the finer ones are there.
        let mut have: Vec<Piece> = pieces.iter().filter(|p| p.1.0.is_some() && p.0.zoom <= zoom).map(|p| *p.0).collect();
        have.sort_unstable();
        for p in have {
            let many = f64::from(1u32 << p.zoom);
            let (x, y) = self.on_screen(f64::from(p.x) / many, f64::from(p.y) / many);
            let side = 1.0 / many / by;
            if x > cx * 2.0 || y > cy * 2.0 || x + side < 0.0 || y + side < 0.0 {
                continue;
            }
            let Some((Some(t), used)) = pieces.get_mut(&p) else { continue };
            *used = i.clock.get();
            // Whole pixels, or there would be thin lines between them.
            let edge = |p: f64| ((p * sharp).round() / sharp) as f32;
            let to = graphene::Rect::new(edge(x), edge(y), edge(x + side) - edge(x), edge(y + side) - edge(y));
            s.append_scaled_texture(t, gsk::ScalingFilter::Linear, &to);
        }
        if dark {
            s.pop();
        }
        // The middle comes first.
        let mid = f64::from(1u32 << zoom);
        let far = |p: &Piece| (f64::from(p.x) + 0.5 - v.x * mid).hypot(f64::from(p.y) + 0.5 - v.y * mid);
        let mut wanted: Vec<Piece> = now.into_iter().filter(|p| !pieces.contains_key(p)).collect();
        wanted.sort_by(|a, b| far(b).total_cmp(&far(a)));
        while pieces.len() > PIECES {
            let Some(old) = pieces.iter().min_by_key(|p| p.1.1).filter(|p| p.1.1 < i.clock.get()).map(|p| *p.0) else { break };
            pieces.remove(&old);
        }
        drop(pieces);
        i.wanted.replace(wanted);
        glib::idle_add_local_once(glib::clone!(#[weak(rename_to = me)] self, move || me.ask()));
    }

    /// Two pieces at a time: the server asks for that.
    fn ask(&self) {
        let i = self.imp();
        while i.asked.borrow().len() < 2 && i.streets.get() && glib::monotonic_time() >= i.pause.get() {
            let Some(p) = i.wanted.borrow_mut().pop() else { return };
            if !i.asked.borrow_mut().insert(p) {
                continue;
            }
            let weak = self.downgrade();
            glib::spawn_future_local(async move {
                let dir = cache();
                let got = gio::spawn_blocking(move || {
                    let b = yaad_streets::piece(yaad_streets::FROM, p, &dir)?;
                    gdk::Texture::from_bytes(&glib::Bytes::from_owned(b)).map_err(|e| e.to_string())
                });
                let got = got.await.unwrap_or_else(|_| Err("Something went wrong.".into()));
                let Some(me) = weak.upgrade() else { return };
                let i = me.imp();
                i.asked.borrow_mut().remove(&p);
                match got {
                    Ok(t) => {
                        i.pieces.borrow_mut().insert(p, (Some(t), i.clock.get()));
                        i.failed.set(false);
                    }
                    Err(e) => {
                        if !i.failed.replace(true) {
                            eprintln!("yaad: no street map: {e}");
                        }
                        i.pause.set(glib::monotonic_time() + 30_000_000);
                        // Then try again, if somebody still looks at it.
                        glib::timeout_add_seconds_local_once(31, glib::clone!(#[weak] me, move || me.queue_draw()));
                    }
                }
                me.queue_draw();
                if let Some(f) = &*i.moved.borrow() {
                    f();
                }
                me.ask();
            });
        }
    }
}

/// Throws old pieces of the street map away, until this many bytes are left.
pub fn trim(most: u64) {
    std::thread::spawn(move || yaad_streets::tidy(&cache(), most));
}

/// Where the pieces of the street map are kept.
fn cache() -> std::path::PathBuf {
    glib::user_cache_dir().join("yaad/streets")
}
