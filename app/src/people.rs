//! The people in the photos: their page, their names, and the questions about
//! them. `eyes.rs` finds them.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::dialogs::{named, row};
use crate::eyes::{self, JOB, PAIRS};
use crate::get;
use crate::grid::{Cover, Goal, Line, words};
use crate::state::{MONTHS, Page, Person, State, Who, best, counted};
use crate::thumbs::{Key, Slot};
use crate::ui::Ui;
use crate::wrap::Wrap;
use yaad_library::{Ask, Face};

const NOTHING: Option<fn(&Rc<Ui>)> = None;

// -------------------------------------------------------------- the page

/// The picture of a face.
pub fn key(state: &State, f: &Face) -> Option<Key> {
    let item = state.get(f.photo)?;
    let file = std::iter::once(item).chain(&item.others).find(|i| i.id() == f.photo)?;
    if f.place[2] == 0.0 {
        return Some(file.key.clone());
    }
    Some((eyes::face_of(&file.key.0, &f.place), file.key.1))
}

/// Everybody with a name, then those who are there more than once.
pub fn covers(state: &State) -> Vec<Cover> {
    let shown = state.people.iter().filter_map(|p| {
        let with = state.with(p);
        let face = p.best().filter(|_| with.len() > 1 || !p.name.is_empty())?;
        Some(Cover { key: key(state, face), title: p.name.clone(), sub: counted(with.iter().map(|i| &state.items[*i])), goal: Goal::Person(p.who) })
    });
    shown.collect()
}

/// The question for the top of the page.
pub fn ask(state: &State) -> Option<Line> {
    state.asks.iter().find_map(|a| {
        let (new, old) = (state.person(Who::New(a.group))?, state.person(Who::Named(a.person))?);
        let faces = [key(state, old.best()?)?, key(state, new.best()?)?];
        Some(Line::Ask { faces, name: old.name.clone(), ask: *a })
    })
}

/// The people with a name, side by side, for the page of the search.
pub fn faces_row(ui: &Rc<Ui>) -> Option<gtk::Widget> {
    let state = ui.state.borrow();
    let row = gtk::Box::builder().spacing(16).build();
    for p in state.people.iter().filter(|p| !p.name.is_empty()).take(30) {
        let Some(face) = p.best() else { continue };
        let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
        b.append(&round(ui, &state, face, 72));
        let name = gtk::Label::builder().label(&p.name).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(9).build();
        name.add_css_class("sub");
        b.append(&name);
        let button = gtk::Button::builder().child(&b).css_classes(["tile", "album"]).build();
        named(&button, &p.name);
        let (me, who) = (ui.clone(), p.who);
        button.connect_clicked(move |_| me.go(Page::Person(who)));
        row.append(&button);
    }
    row.first_child()?;
    let all = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    all.append(&words("People", "section"));
    let across = gtk::ScrolledWindow::builder()
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hscrollbar_policy(gtk::PolicyType::External)
        .child(&row)
        .build();
    all.append(&across);
    Some(all.upcast())
}

/// What the page says while it has nobody to show.
pub fn empty(ui: &Rc<Ui>) -> gtk::Box {
    let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
    let on = get::chosen(&ui.settings.borrow(), JOB);
    let set = on.unwrap_or(&PAIRS[0].set);
    let say = |title: &str, text: &str| {
        b.append(&words(title, "section"));
        b.append(&words(text, "dim"));
    };
    if ui.fetch.busy(JOB) {
        say("Getting Ready", "Yaad downloads what it needs to know faces apart. This happens once.");
        b.append(&get::progress(ui));
    } else if on.is_none() || !set.here() {
        say(
            "Find the People in Your Photos",
            "Yaad can put the photos of each person together, so that you can name them and search for them. \
             It does this on your computer. No photo or face leaves it.",
        );
        get::offer(ui, set).iter().for_each(|w| b.append(w));
    } else if ui.settings.borrow().plugged && !yaad_choose::plugged_in() {
        say("Waiting for the Charger", "Yaad looks for people when the charger is in.");
        let now = gtk::Button::builder().label("Look Now").halign(gtk::Align::Start).build();
        let me = ui.clone();
        now.connect_clicked(move |_| {
            me.settings.borrow_mut().plugged = false;
            me.settings.borrow().save();
            me.send_models();
            me.later();
        });
        b.append(&now);
        b.append(&words("Then all models also work on the battery. You can change this in Preferences.", "sub"));
    } else if !ui.learning.borrow().is_empty() {
        say("Looking for People", "The first ones show here soon. You can use Yaad meanwhile.");
        let now = words("", "sub");
        now.set_text(&ui.learning.borrow());
        b.append(&now);
    } else {
        say("No People Yet", "People show here when they are in more than one photo.");
    }
    b
}

// ------------------------------------------------------------- who is it

/// Somebody typed a name for these faces.
pub fn name(ui: &Rc<Ui>, faces: Vec<Face>, text: &str) {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || faces.is_empty() {
        return;
    }
    // The name of somebody who is there already is written as it was.
    let same = |p: &&Person| p.name.to_lowercase() == text.to_lowercase();
    let old = ui.state.borrow().people.iter().filter(|p| matches!(p.who, Who::Named(_))).find(same).map(|p| p.name.clone());
    let (known, text) = (old.is_some(), old.unwrap_or(text));
    let ids: Vec<i64> = faces.iter().map(|f| f.id).collect();
    let before = faces[0].person.and_then(|p| Some(ui.state.borrow().person(Who::Named(p))?.name.clone()));
    let done = ui.lib.borrow_mut().name(&ids, &text);
    match done {
        Err(e) => ui.say(&format!("That couldn't be saved: {e}"), NOTHING),
        Ok(person) => {
            ui.work.group(false);
            let (old, new) = (faces.first().and_then(Who::of), Some(Who::Named(person)));
            ui.instead(old, new);
            ui.reload();
            let undo = move |ui: &Rc<Ui>| {
                if let Some(before) = &before {
                    // Without faces, that name is gone from the library.
                    let done = ui.lib.borrow_mut().name(&ids, before);
                    if let Ok(p) = &done {
                        ui.instead(new, Some(Who::Named(*p)));
                    }
                    return after(ui, done.map(drop));
                }
                let mut faces = faces.clone();
                if !known {
                    // Those who joined since then go, too.
                    let state = ui.state.borrow();
                    let now = state.person(Who::Named(person)).map(|p| p.faces.clone()).unwrap_or_default();
                    faces.extend(now.into_iter().filter(|f| !ids.contains(&f.id)).map(|f| Face { person: None, ..f }));
                }
                let done = ui.lib.borrow_mut().put_back(&faces, person);
                if !known {
                    ui.instead(new, old);
                }
                after(ui, done);
            };
            ui.say(&if known { format!("Added to {text}") } else { format!("{text} added to People") }, Some(undo));
        }
    }
}

fn after(ui: &Rc<Ui>, done: Result<(), yaad_library::Error>) {
    match done {
        Ok(()) => ui.work.group(false),
        Err(e) => ui.say(&format!("That couldn't be saved: {e}"), NOTHING),
    }
    ui.reload();
}

/// These faces are not of this person.
pub fn not(ui: &Rc<Ui>, faces: Vec<Face>, person: i64) {
    let Some(name) = ui.state.borrow().person(Who::Named(person)).map(|p| p.name.clone()) else { return };
    let ids: Vec<i64> = faces.iter().map(|f| f.id).collect();
    let done = ui.lib.borrow_mut().not(&ids, person, true);
    let fine = done.is_ok();
    after(ui, done);
    if fine {
        let undo = move |ui: &Rc<Ui>| {
            // Without a face left, the name went too.
            let done = ui.lib.borrow_mut().name(&ids, &name).map(drop);
            after(ui, done);
        };
        ui.say("Yaad won’t make this mistake again", Some(undo));
    }
}

/// The same, for photos that somebody has selected.
pub fn not_in(ui: &Rc<Ui>, photos: Vec<i64>, person: i64) {
    let state = ui.state.borrow();
    let ids = state.whole(&photos);
    let all = state.person(Who::Named(person)).map(|p| p.faces.clone()).unwrap_or_default();
    drop(state);
    not(ui, all.into_iter().filter(|f| ids.contains(&f.photo)).collect(), person);
}

/// "Is this also …?" Yes, no, or not sure.
pub fn answer(ui: &Rc<Ui>, ask: Ask, said: Option<bool>) {
    let state = ui.state.borrow();
    let faces = state.person(Who::New(ask.group)).map(|p| p.faces.clone()).unwrap_or_default();
    let text = state.person(Who::Named(ask.person)).map(|p| p.name.clone()).unwrap_or_default();
    drop(state);
    if said == Some(true) {
        return name(ui, faces, &text);
    }
    let ids: Vec<i64> = faces.iter().map(|f| f.id).collect();
    let done = ui.lib.borrow_mut().not(&ids, ask.person, said.is_some());
    let fine = done.is_ok();
    after(ui, done);
    if fine {
        let undo = move |ui: &Rc<Ui>| {
            let done = ui.lib.borrow_mut().put_back(&faces, ask.person);
            after(ui, done);
        };
        let how = if said.is_some() { format!("Yaad keeps them apart from {text}") } else { "Yaad won’t ask this again".into() };
        ui.say(&how, Some(undo));
    }
}

/// What the button on a person's page says.
pub fn birthday(state: &State, person: i64) -> String {
    let day = state.birthdays.iter().find(|b| b.0 == person).and_then(|b| crate::places::moment(&b.1, "00:00"));
    day.map_or_else(|| "Add Birthday".into(), |d| format!("Birthday, {} {}", d.day_of_month(), MONTHS[d.month() as usize - 1]))
}

/// When is it? Yaad makes a memory on that day.
pub fn ask_birthday(ui: &Rc<Ui>, person: i64) {
    let (name, was) = {
        let state = ui.state.borrow();
        let Some(p) = state.person(Who::Named(person)) else { return };
        (p.name.clone(), state.birthdays.iter().find(|b| b.0 == person).map(|b| b.1.clone()))
    };
    let day = gtk::Entry::builder().text(was.as_deref().unwrap_or("")).placeholder_text("1990-08-31").hexpand(true).activates_default(true).build();
    named(&day, "Birthday");
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
    body.append(&crate::places::with_calendar(&day));
    let wrong = words("Type it like 1990-08-31, or leave it empty.", "danger-text");
    wrong.set_visible(false);
    body.append(&wrong);
    let ask = adw::AlertDialog::builder()
        .heading(format!("{name}’s Birthday"))
        .body("Yaad makes a memory each year on this day.")
        .extra_child(&body)
        .default_response("save")
        .close_response("cancel")
        .build();
    ask.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
    ask.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    let check = glib::clone!(#[weak] ask, #[weak] wrong, move |d: &gtk::Entry| {
        let fine = d.text().trim().is_empty() || crate::places::moment(&d.text(), "00:00").is_some();
        wrong.set_visible(!fine && d.text().trim().len() >= 10);
        ask.set_response_enabled("save", fine);
    });
    day.connect_changed(check);
    let me = ui.clone();
    let field = day.clone();
    ask.connect_response(Some("save"), move |_, _| {
        let new = crate::places::moment(&field.text(), "00:00").and_then(|d| d.format("%Y-%m-%d").ok()).map(String::from);
        if new == was {
            return;
        }
        let put = move |ui: &Rc<Ui>, day: Option<&str>| {
            let done = ui.lib.borrow_mut().set_birthday(person, day);
            match done {
                Ok(()) => ui.reload(),
                Err(e) => ui.say(&format!("That couldn't be saved: {e}"), NOTHING),
            }
        };
        put(&me, new.as_deref());
        let said = if new.is_some() { "Yaad makes a memory each year on this day" } else { "Birthday removed" };
        let was = was.clone();
        me.say(said, Some(move |ui: &Rc<Ui>| put(ui, was.as_deref())));
    });
    ask.present(Some(&ui.window));
    day.grab_focus();
}

/// Choose who somebody is, among those with a name, or type a new one.
pub fn ask_who(ui: &Rc<Ui>, faces: Vec<Face>) {
    let vertical = gtk::Orientation::Vertical;
    let state = ui.state.borrow();
    let Some(first) = faces.first().cloned() else { return };
    let now = first.person.and_then(|p| state.person(Who::Named(p))).map(|p| (p.who, p.name.clone()));
    let body = gtk::Box::builder().orientation(vertical).spacing(16).margin_start(24).margin_end(24).margin_bottom(8).margin_top(4).build();
    let picture = round(ui, &state, best(&faces).unwrap_or(&first), 96);
    picture.set_halign(gtk::Align::Center);
    body.append(&picture);

    let entry = gtk::Entry::builder().placeholder_text("Name").activates_default(true).max_length(80).build();
    named(&entry, "Name");
    let names: Vec<String> = state.people.iter().filter(|p| matches!(p.who, Who::Named(_))).map(|p| p.name.clone()).collect();
    drop(state);
    if let Some((_, n)) = &now {
        entry.set_text(n);
    }
    let others: Vec<_> = names.into_iter().filter(|n| now.as_ref().is_none_or(|x| x.1 != *n)).collect();
    let field = gtk::Box::builder().orientation(vertical).spacing(6).build();
    if !others.is_empty() {
        let flow = Wrap::new(0);
        for n in others.iter().take(24) {
            let b = gtk::Button::builder().label(n).css_classes(["pickone"]).build();
            let (e, n) = (entry.clone(), n.clone());
            b.connect_clicked(move |_| {
                e.set_text(&n);
                e.activate();
            });
            flow.add(&b);
        }
        body.append(&flow);
    }
    field.append(&words(if now.is_some() { "Name" } else { "Someone New" }, "name"));
    field.append(&entry);
    body.append(&field);

    let d = adw::AlertDialog::builder().heading(if now.is_some() { "Edit Name" } else { "Who Is This?" }).extra_child(&body).build();
    d.add_response("cancel", "Cancel");
    if let Some((Who::Named(p), n)) = &now {
        d.add_response("not", &format!("Not {n}"));
        d.set_response_appearance("not", adw::ResponseAppearance::Destructive);
        let (me, faces, p) = (ui.clone(), faces.clone(), *p);
        d.connect_response(Some("not"), move |_, _| not(&me, faces.clone(), p));
    }
    d.add_response("save", "Save");
    d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("save"));
    d.set_close_response("cancel");
    d.set_response_enabled("save", false);
    let was = now.map(|n| n.1);
    entry.connect_changed(glib::clone!(#[weak] d, #[strong] was, move |e| {
        let text = e.text();
        d.set_response_enabled("save", !text.trim().is_empty() && was.as_deref() != Some(text.trim()));
    }));
    let (me, e) = (ui.clone(), entry.clone());
    d.connect_response(Some("save"), move |_, _| match (&was, first.person) {
        (Some(_), Some(p)) if faces.len() > 1 || me.state.borrow().person(Who::Named(p)).is_some_and(|x| x.faces.len() == 1) => rename(&me, p, &e.text()),
        _ => name(&me, faces.clone(), &e.text()),
    });
    d.present(Some(&ui.window));
    entry.grab_focus();
}

/// Another name for a person. If somebody has it already, they are one.
fn rename(ui: &Rc<Ui>, person: i64, text: &str) {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return;
    }
    let state = ui.state.borrow();
    let taken = state.people.iter().any(|p| p.who != Who::Named(person) && !p.name.is_empty() && p.name.to_lowercase() == text.to_lowercase());
    let old = state.person(Who::Named(person)).map(|p| (p.name.clone(), p.faces.clone()));
    drop(state);
    let Some((old, faces)) = old else { return };
    if taken {
        return name(ui, faces, &text);
    }
    let done = ui.lib.borrow_mut().rename(person, &text);
    let fine = done.is_ok();
    after(ui, done);
    if fine {
        ui.say(&format!("{old} is {text} now"), Some(move |ui: &Rc<Ui>| {
            let done = ui.lib.borrow_mut().rename(person, &old);
            after(ui, done);
        }));
    }
}

/// A round picture of a face.
fn round(ui: &Ui, state: &State, f: &Face, side: i32) -> gtk::Overlay {
    let slot = Slot::new(gtk::ContentFit::Cover);
    if let Some(k) = key(state, f) {
        let pixels = (f64::from(side) * crate::look::scale(&ui.window)) as u32;
        ui.thumbs.show(&slot, &k, (pixels, pixels));
    }
    let size = gtk::Box::builder().width_request(side).height_request(side).build();
    let o = gtk::Overlay::builder()
        .child(&size)
        .overflow(gtk::Overflow::Hidden)
        .valign(gtk::Align::Center)
        .css_classes(["person"])
        .build();
    o.add_overlay(&slot.picture);
    o
}

/// The people in one photo, for its details.
pub fn chips(ui: &Rc<Ui>, faces: &[Face]) -> Wrap {
    let flow = Wrap::new(0);
    let state = ui.state.borrow();
    for f in faces {
        let who = Who::of(f);
        let known = f.person.and_then(|p| state.person(Who::Named(p)));
        let b = gtk::Box::builder().spacing(8).build();
        b.append(&round(ui, &state, f, 28));
        let text = known.map_or("Add Name", |p| p.name.as_str());
        b.append(&gtk::Label::builder().label(text).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(24).build());
        let class = if known.is_some() { "who" } else { "outline" };
        let chip = gtk::Button::builder().child(&b).css_classes(["tag", "flat", "chip", class]).build();
        let me = ui.clone();
        if let Some(p) = known {
            let (who, f) = (p.who, f.clone());
            chip.connect_clicked(move |_| me.go(Page::Person(who)));
            // The other button, or a long press: it isn't them.
            let click = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_SECONDARY).build();
            let (me, g) = (ui.clone(), f.clone());
            click.connect_pressed(move |_, _, _, _| ask_who(&me, vec![g.clone()]));
            chip.add_controller(click);
            let long = gtk::GestureLongPress::new();
            let me = ui.clone();
            long.connect_pressed(move |g, _, _| {
                g.set_state(gtk::EventSequenceState::Claimed);
                ask_who(&me, vec![f.clone()]);
            });
            chip.add_controller(long);
        } else {
            // All the faces like this one get the name.
            let all = who.and_then(|w| state.person(w)).map_or_else(|| vec![f.clone()], |p| p.faces.clone());
            named(&chip, "Add a name for this person");
            chip.connect_clicked(move |_| ask_who(&me, all.clone()));
        }
        flow.add(&chip);
    }
    flow
}

/// "Who Is in This Photo?" Also for people whose face can't be seen.
pub fn in_photo(ui: &Rc<Ui>, photo: i64) {
    let state = ui.state.borrow();
    let Some(item) = state.get(photo).cloned() else { return };
    let ids: Vec<i64> = item.ids().collect();
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(16).build();
    let list = crate::ui::card();
    let mut ticks = Vec::new();
    for p in state.people.iter().filter(|p| !p.name.is_empty()) {
        let Some(face) = p.best() else { continue };
        let there: Vec<Face> = p.faces.iter().filter(|f| ids.contains(&f.photo)).cloned().collect();
        let tick = gtk::CheckButton::builder().active(!there.is_empty()).valign(gtk::Align::Center).build();
        named(&tick, &p.name);
        let b = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).build();
        b.append(&round(ui, &state, face, 36));
        let name = words(&p.name, "body");
        name.set_hexpand(true);
        b.append(&name);
        b.append(&tick);
        let row = gtk::ListBoxRow::builder().child(&b).focusable(false).build();
        list.append(&row);
        ticks.push((tick, p.who, p.name.clone(), there));
    }
    drop(state);
    let boxes: Vec<_> = ticks.iter().map(|t| t.0.clone()).collect();
    list.connect_row_activated(move |_, r| boxes[r.index() as usize].set_active(!boxes[r.index() as usize].is_active()));
    if !ticks.is_empty() {
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(280)
            .child(&list)
            .build();
        body.append(&scroll);
    }
    let field = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    let entry = gtk::Entry::builder().placeholder_text("Name").activates_default(true).max_length(80).build();
    named(&entry, "Someone New");
    field.append(&words("Someone New", "name"));
    field.append(&entry);
    body.append(&field);
    let d = adw::AlertDialog::builder().heading("Who Is in This Photo?").extra_child(&body).build();
    d.add_responses(&[("cancel", "Cancel"), ("save", "Save")]);
    d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("save"));
    d.set_close_response("cancel");
    let (me, e) = (ui.clone(), entry.clone());
    d.connect_response(Some("save"), move |_, _| {
        let mut add: Vec<String> = ticks.iter().filter(|t| t.0.is_active() && t.3.is_empty()).map(|t| t.2.clone()).collect();
        let gone: Vec<_> = ticks.iter().filter(|t| !t.0.is_active() && !t.3.is_empty()).map(|t| (t.1, t.2.clone(), t.3.clone())).collect();
        let text = e.text().split_whitespace().collect::<Vec<_>>().join(" ");
        // Somebody who is there already isn't new.
        match ticks.iter().find(|t| t.2.to_lowercase() == text.to_lowercase()) {
            Some(t) if !t.3.is_empty() || add.contains(&t.2) => {}
            Some(t) => add.push(t.2.clone()),
            None if !text.is_empty() => add.push(text),
            None => {}
        }
        if add.is_empty() && gone.is_empty() {
            return;
        }
        let done = (|| {
            let mut lib = me.lib.borrow_mut();
            for (who, _, faces) in &gone {
                if let Who::Named(p) = who {
                    lib.not(&faces.iter().map(|f| f.id).collect::<Vec<_>>(), *p, true)?;
                }
            }
            add.iter().map(|n| lib.tag(photo, n)).collect::<Result<Vec<_>, _>>()
        })();
        match done {
            Err(e) => after(&me, Err(e)),
            Ok(new) => {
                after(&me, Ok(()));
                me.say("Names saved", Some(move |ui: &Rc<Ui>| {
                    let done = (|| {
                        let mut lib = ui.lib.borrow_mut();
                        let tags: Vec<Face> = lib.faces()?.into_iter().filter(|f| new.contains(&f.id)).collect();
                        for t in tags {
                            lib.not(&[t.id], t.person.unwrap_or_default(), true)?;
                        }
                        for (_, name, faces) in &gone {
                            let (real, said): (Vec<&Face>, Vec<_>) = faces.iter().partition(|f| f.place[2] > 0.0);
                            lib.name(&real.iter().map(|f| f.id).collect::<Vec<_>>(), name)?;
                            for f in said {
                                lib.tag(f.photo, name)?;
                            }
                        }
                        Ok(())
                    })();
                    after(ui, done);
                }));
            }
        }
    });
    d.present(Some(&ui.window));
}

// ----------------------------------------------------------- preferences

/// The choices, and how they are tuned. `again` fills the page anew.
pub fn fill(ui: &Rc<Ui>, page: &gtk::Box, again: impl Fn() + Clone + 'static) {
    get::choices(ui, page, "People", JOB, "Yaad doesn’t look for people. Names that you gave stay.", again.clone());

    let tune = crate::dialogs::group(page, "Tuning");
    let now = ui.settings.borrow().alike;
    let alike = crate::dialogs::slider(ui, "Same Person", now, |s, v| s.alike = v, |ui| {
        ui.send_models();
        ui.work.group(true);
    });
    tune.append(&row("Same Person", "How alike two faces must be. Left: bigger groups. Right: fewer mistakes.", Some(&alike)));
    let sizes = gtk::Box::builder().css_classes(["segments"]).build();
    let mut first: Option<gtk::ToggleButton> = None;
    for (id, name, _) in eyes::SIZES {
        let b = gtk::ToggleButton::builder().label(name).active(ui.settings.borrow().face == id).build();
        b.set_group(first.as_ref());
        first.get_or_insert(b.clone());
        let me = ui.clone();
        b.connect_toggled(move |b| {
            if b.is_active() {
                me.settings.borrow_mut().face = id.into();
                me.settings.borrow().save();
                me.send_models();
                me.work.group(false);
            }
        });
        sizes.append(&b);
    }
    tune.append(&row("Smallest Face", "Skips strangers far away", Some(sizes.upcast_ref())));

    get::on_disk(ui, page, JOB, "Removes the download. People and their names stay.", again);
}

/// The question at the top of the page.
pub fn question(faces: [gtk::Overlay; 2], name: &str, narrow: bool, said: impl Fn(Option<bool>) + Clone + 'static) -> gtk::Widget {
    let b = gtk::Box::builder().spacing(16).css_classes(["card", "question"]).build();
    if narrow {
        b.set_orientation(gtk::Orientation::Vertical);
    }
    let both = gtk::Box::builder().spacing(4).build();
    faces.iter().for_each(|f| both.append(f));
    b.append(&both);
    let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
    text.append(&words(&format!("Is this also {name}?"), "section"));
    text.append(&words("Your answer helps Yaad sort new photos.", "dim"));
    b.append(&text);
    let answers = [("Not Sure", "flat", None), ("Different Person", "fill", Some(false)), ("Same Person", "suggested-action", Some(true))];
    let buttons = answers.map(|(label, class, is)| {
        let a = gtk::Button::builder().label(label).css_classes([class]).valign(gtk::Align::Center).build();
        let said = said.clone();
        a.connect_clicked(move |_| said(is));
        a
    });
    if narrow {
        let flow = Wrap::new(0);
        buttons.iter().rev().for_each(|a| flow.add(a));
        b.append(&flow);
    } else {
        b.set_spacing(8);
        text.set_margin_start(8);
        buttons.iter().for_each(|a| b.append(a));
    }
    b.upcast()
}
