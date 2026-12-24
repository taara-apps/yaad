//! Things side by side that go on to the next line when they don't fit.
//! (libadwaita has a WrapBox from 1.7 on.)

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};

const GAP: i32 = 8;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Wrap;

    #[glib::object_subclass]
    impl ObjectSubclass for Wrap {
        const NAME: &'static str = "YaadWrap";
        type Type = super::Wrap;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Wrap {
        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Wrap {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let sizes = self.sizes();
            if orientation == gtk::Orientation::Horizontal {
                let least = sizes.iter().map(|s| s.0).max().unwrap_or(0);
                let all = sizes.iter().map(|s| s.1 + GAP).sum::<i32>() - GAP;
                (least, all.max(least), -1, -1)
            } else {
                let height = self.lay(if for_size < 0 { i32::MAX } else { for_size }, |_, _| {});
                (height, height, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let right = self.obj().direction() == gtk::TextDirection::Rtl;
            self.lay(width, |child, mut r| {
                if right {
                    r = gdk::Rectangle::new(width - r.x() - r.width(), r.y(), r.width(), r.height());
                }
                child.size_allocate(&r, -1);
            });
        }
    }

    impl Wrap {
        fn children(&self) -> impl Iterator<Item = gtk::Widget> {
            std::iter::successors(self.obj().first_child(), |c| c.next_sibling())
                .filter(|c| c.should_layout())
        }

        /// The least and the natural width of each child.
        fn sizes(&self) -> Vec<(i32, i32)> {
            self.children()
                .map(|c| {
                    let m = c.measure(gtk::Orientation::Horizontal, -1);
                    (m.0, m.1)
                })
                .collect()
        }

        /// Give each child its place; the height of them all.
        fn lay(&self, width: i32, mut put: impl FnMut(&gtk::Widget, gdk::Rectangle)) -> i32 {
            let mut line: Vec<(gtk::Widget, i32, i32)> = Vec::new();
            let (mut x, mut y) = (0, 0);
            let mut end = |line: &mut Vec<(gtk::Widget, i32, i32)>, y: i32| {
                let tall = line.iter().map(|c| c.2).max().unwrap_or(0);
                let mut x = 0;
                for (c, w, h) in line.drain(..) {
                    put(&c, gdk::Rectangle::new(x, y + (tall - h) / 2, w, h));
                    x += w + GAP;
                }
                tall
            };
            for c in self.children() {
                let (least, natural, ..) = c.measure(gtk::Orientation::Horizontal, -1);
                let w = natural.min(width).max(least);
                let h = c.measure(gtk::Orientation::Vertical, w).1;
                if !line.is_empty() && x + w > width {
                    y += end(&mut line, y) + GAP;
                    x = 0;
                }
                x += w + GAP;
                line.push((c, w, h));
            }
            y + end(&mut line, y)
        }
    }
}

glib::wrapper! {
    pub struct Wrap(ObjectSubclass<imp::Wrap>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Wrap {
    pub fn new(side: i32) -> Wrap {
        glib::Object::builder().property("margin-start", side).property("margin-end", side).build()
    }

    pub fn add(&self, w: &impl IsA<gtk::Widget>) {
        w.set_parent(self);
    }
}
