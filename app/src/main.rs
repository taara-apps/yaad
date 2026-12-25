//! Yaad: keep your photos close. The app is the frame that holds the bricks
//! (bricks/) together; docs/bricks.md says which does what.

mod dialogs;
mod editor;
mod erase;
mod eyes;
mod gentle;
mod get;
mod grid;
mod import;
mod labels;
mod locked;
mod look;
mod map;
mod people;
mod photo;
mod places;
mod player;
mod sense;
mod settings;
mod share;
mod state;
mod story;
mod thumbs;
mod times;
mod turned;
mod ui;
mod updates;
mod viewer;
mod web;
mod work;
mod wrap;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

pub const APP_ID: &str = "io.github.taara_apps.Yaad";

fn main() -> glib::ExitCode {
    // SAFETY: nothing has started yet.
    unsafe { yaad_models::no_reports() };
    gentle::start();
    if let Some(done) = photo::only_one() {
        return if done { glib::ExitCode::SUCCESS } else { glib::ExitCode::FAILURE };
    }
    glib::set_application_name("Yaad");
    let app = adw::Application::builder().application_id(APP_ID).build();
    let ui: Rc<RefCell<Option<Rc<ui::Ui>>>> = Rc::default();
    app.connect_startup(|_| {
        if let Some(d) = gtk::gdk::Display::default() {
            look::dress(&d);
        }
    });
    let open = ui.clone();
    app.connect_activate(move |app| {
        if let Some(w) = app.active_window() {
            return w.present();
        }
        match ui::Ui::new(app) {
            Ok(ui) => {
                times::frames(&ui.window);
                ui.window.present();
                updates::watch(&ui);
                open.replace(Some(ui));
            }
            Err(e) => dialogs::cannot_start(app, &e),
        }
    });
    app.connect_shutdown(move |_| {
        if let Some(ui) = ui.take() {
            ui.work.quit();
        }
    });
    app.run()
}
