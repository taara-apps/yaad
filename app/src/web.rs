//! The one way from Yaad to the web. All that downloads or asks something goes
//! through here, and nothing gets out while "Use the Internet" is off.
//! `scripts/check.sh` fails if another file goes around it.

use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use adw::prelude::*;
use yaad_fetch::{Failed, Wanted};
use yaad_streets::Piece;
use yaad_update::Release;

use crate::ui::Ui;

/// Threads can't read the settings: those say it here when they are read or
/// saved.
static ON: AtomicBool = AtomicBool::new(false);

const OFF: &str = "“Use the Internet” is off in Preferences, under Privacy.";

pub fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Somebody wants something from the web: "download SFace". If it's off, they
/// hear why it doesn't happen.
pub fn may(ui: &Rc<Ui>, what: &str) -> bool {
    if on() {
        return true;
    }
    let text = says(what);
    // A message at the bottom of the window would be behind the dialog.
    if ui.window.visible_dialog().is_some() {
        let d = adw::AlertDialog::builder().heading(text).body(OFF).build();
        d.add_response("ok", "Close");
        d.present(Some(&ui.window));
    } else {
        ui.tell(&text, "Open Privacy", 10, crate::dialogs::privacy);
    }
    false
}

fn says(what: &str) -> String {
    format!("Can’t connect to the web to {what}")
}

/// A file that is known beforehand. Stops when the internet is turned off.
pub fn fetch(w: &Wanted, to: &Path, stop: &AtomicBool, mut tell: impl FnMut(u64)) -> Result<(), Failed> {
    if !on() && !yaad_fetch::there(w, to) {
        return Err(Failed::Because(OFF.into()));
    }
    yaad_fetch::fetch(w, to, stop, |n| {
        if !on() {
            stop.store(true, Ordering::Relaxed);
        }
        tell(n);
    })
}

/// Is there a newer Yaad?
pub fn newer(from: &str, now: &str) -> Result<Option<Release>, String> {
    if on() { yaad_update::newer(from, now) } else { Err(OFF.into()) }
}

/// A piece of the street map.
pub fn street(p: Piece, kept: &Path) -> Result<Vec<u8>, String> {
    if on() { yaad_streets::piece(yaad_streets::FROM, p, kept) } else { Err(OFF.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test for all: there is one switch.
    #[test]
    fn nothing_gets_out_while_it_is_off() {
        let web = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        web.set_nonblocking(true).unwrap();
        let from = format!("http://{}/", web.local_addr().unwrap());
        let d = tempfile::tempdir().unwrap();
        let (to, stop) = (d.path().join("a"), AtomicBool::new(false));
        let w = Wanted { from: &from, size: 5, sum: "" };
        set(false);
        assert_eq!(fetch(&w, &to, &stop, |_| ()), Err(Failed::Because(OFF.into())));
        assert_eq!(newer(&from, "0.1.0").unwrap_err(), OFF);
        assert_eq!(street(Piece { zoom: 1, x: 0, y: 0 }, d.path()).unwrap_err(), OFF);
        assert!(web.accept().is_err(), "nobody was asked");
        // What is here already needs no web.
        std::fs::write(&to, "hello").unwrap();
        assert!(fetch(&w, &to, &stop, |_| ()).is_ok());
        assert_eq!(says("download SFace"), "Can’t connect to the web to download SFace");
    }
}
