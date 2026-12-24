//! A picture that moves, turned upright. GTK does that itself from 4.18 on.

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene};

mod imp {
    use super::*;
    use std::cell::OnceCell;

    #[derive(Default)]
    pub struct Turned {
        /// What it shows, and by how many quarters to the right.
        pub of: OnceCell<(gdk::Paintable, u8)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Turned {
        const NAME: &'static str = "YaadTurned";
        type Type = super::Turned;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for Turned {}

    impl Turned {
        fn sides<T>(&self, of: impl Fn(&gdk::Paintable) -> (T, T)) -> Option<(T, T)> {
            let (p, quarters) = self.of.get()?;
            let (w, h) = of(p);
            Some(if quarters % 2 == 1 { (h, w) } else { (w, h) })
        }
    }

    impl PaintableImpl for Turned {
        fn intrinsic_width(&self) -> i32 {
            self.sides(|p| (p.intrinsic_width(), p.intrinsic_height())).map_or(0, |s| s.0)
        }

        fn intrinsic_height(&self) -> i32 {
            self.sides(|p| (p.intrinsic_width(), p.intrinsic_height())).map_or(0, |s| s.1)
        }

        fn intrinsic_aspect_ratio(&self) -> f64 {
            let Some((p, quarters)) = self.of.get() else { return 0.0 };
            let shape = p.intrinsic_aspect_ratio();
            if quarters % 2 == 1 && shape > 0.0 { 1.0 / shape } else { shape }
        }

        fn snapshot(&self, to: &gdk::Snapshot, w: f64, h: f64) {
            let Some((p, quarters)) = self.of.get() else { return };
            let Some(to) = to.downcast_ref::<gtk::Snapshot>() else { return };
            // The corner that is the first one after the turn.
            let (x, y, wide, tall) = match quarters {
                1 => (w, 0.0, h, w),
                2 => (w, h, w, h),
                3 => (0.0, h, h, w),
                _ => (0.0, 0.0, w, h),
            };
            to.save();
            to.translate(&graphene::Point::new(x as f32, y as f32));
            to.rotate(f32::from(*quarters) * 90.0);
            p.snapshot(to, wide, tall);
            to.restore();
        }
    }
}

glib::wrapper! {
    pub struct Turned(ObjectSubclass<imp::Turned>) @implements gdk::Paintable;
}

/// As it is, if it needs no turn.
pub fn upright(p: &impl IsA<gdk::Paintable>, quarters: u8) -> gdk::Paintable {
    if quarters == 0 || gtk::minor_version() >= 18 {
        return p.clone().upcast();
    }
    let me: Turned = glib::Object::new();
    let _ = me.imp().of.set((p.clone().upcast(), quarters));
    let weak = me.downgrade();
    p.connect_invalidate_contents(move |_| {
        if let Some(me) = weak.upgrade() {
            me.invalidate_contents();
        }
    });
    let weak = me.downgrade();
    p.connect_invalidate_size(move |_| {
        if let Some(me) = weak.upgrade() {
            me.invalidate_size();
        }
    });
    me.upcast()
}
