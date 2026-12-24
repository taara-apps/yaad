//! How long things take, for scripts/bench.py. Says nothing unless
//! `YAAD_TIMES` is set.

use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Instant;

use adw::prelude::*;

static ON: OnceLock<bool> = OnceLock::new();

pub fn say(what: &str, since: Instant) {
    if *ON.get_or_init(|| std::env::var_os("YAAD_TIMES").is_some()) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |t| t.as_secs_f64());
        eprintln!("time {now:.3} {what} {:.1}", since.elapsed().as_secs_f64() * 1000.0);
    }
}

/// The work for each picture on the screen: layout and drawing.
pub fn frames(w: &impl IsA<gtk::Widget>) {
    w.connect_realize(|w| {
        let Some(clock) = w.frame_clock() else { return };
        let start = Rc::new(std::cell::Cell::new(Instant::now()));
        let s = start.clone();
        clock.connect_before_paint(move |_| s.set(Instant::now()));
        clock.connect_after_paint(move |_| say("frame", start.get()));
    });
}
