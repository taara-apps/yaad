//! The library as the window sees it: every photo with what is known of it,
//! and the pages it can be seen through.

use std::collections::{HashMap, HashSet};

use gtk::glib;
use yaad_library::{Album, Photo};
use yaad_query::{Chip, Facts, Names};

use crate::settings::Settings;
use crate::thumbs::Key;

pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];

/// A photo, with its labels sorted out.
#[derive(Clone)]
pub struct Item {
    pub photo: Photo,
    pub key: Key,
    pub shape: f64,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub people: Vec<String>,
    pub places: Vec<String>,
    pub things: Vec<String>,
    pub colours: Vec<String>,
    pub caption: String,
    pub text: String,
    words: String,
}

/// Which model does which job.
pub type Jobs = std::collections::BTreeMap<String, String>;

impl Item {
    pub fn new(photo: Photo, jobs: &Jobs) -> Item {
        let part = |r: std::ops::Range<usize>| photo.file.taken.get(r).and_then(|s| s.parse().ok());
        let year = part(0..4).unwrap_or(1970) as i32;
        let (month, day) = (part(5..7).unwrap_or(1u32).clamp(1, 12), part(8..10).unwrap_or(1));
        let all = |kind: &str| {
            let mut seen: Vec<String> = Vec::new();
            for l in photo.labels.iter().filter(|l| l.kind == kind) {
                // Models may say more than they were asked for.
                let job = match kind {
                    "thing" => "things",
                    "text" => "text",
                    "caption" => "captions",
                    _ => "",
                };
                if !l.source.is_empty() && jobs.get(job) != Some(&l.source) {
                    continue;
                }
                if !seen.iter().any(|s| s.eq_ignore_ascii_case(&l.value)) {
                    seen.push(l.value.clone());
                }
            }
            seen
        };
        let (caption, text) = (all("caption").into_iter().next(), all("text").join("\n\n"));
        let caption = caption.unwrap_or_default();
        let name = std::path::Path::new(&photo.file.path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Item {
            key: (photo.file.path.clone(), photo.file.modified),
            shape: f64::from(photo.file.width.max(1)) / f64::from(photo.file.height.max(1)),
            year,
            month,
            day,
            people: all("person"),
            places: all("place"),
            things: all("thing"),
            colours: all("colour"),
            words: format!("{caption}\n{text}\n{name}"),
            caption,
            text,
            photo,
        }
    }

    pub fn id(&self) -> i64 {
        self.photo.id
    }

    /// `18 July 2026`
    pub fn date(&self) -> String {
        format!("{} {} {}", self.day, MONTHS[self.month as usize - 1], self.year)
    }

    /// `20:31`
    pub fn time(&self) -> &str {
        self.photo.file.taken.get(11..16).unwrap_or_default()
    }

    /// What it is, for people who can't see it.
    pub fn says(&self) -> String {
        let name = std::path::Path::new(&self.photo.file.path).file_stem().unwrap_or_default().to_string_lossy();
        let what = if self.caption.is_empty() { &name } else { self.caption.trim_end_matches('.') };
        let loved = if self.photo.favourite { ", favourite" } else { "" };
        format!("{what}, {}{loved}", self.date())
    }

    pub fn has(&self, chips: &[Chip]) -> bool {
        let facts = Facts {
            year: self.year,
            month: self.month,
            people: &self.people,
            places: &self.places,
            things: &self.things,
            colours: &self.colours,
            words: &self.words,
        };
        !chips.is_empty() && chips.iter().all(|c| yaad_query::matches(c, &facts))
    }

    fn seconds(&self) -> i64 {
        let t = &self.photo.file.taken;
        glib::DateTime::from_iso8601(&t.replace(' ', "T"), Some(&glib::TimeZone::utc()))
            .map_or(0, |t| t.to_unix())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Photos,
    Search,
    Favourites,
    Things,
    Thing(String),
    /// Folders in the photo folder, from the top.
    Folder(Vec<String>),
    Albums,
    Album(i64),
    Trash,
    /// On phones: the way to everything else.
    Library,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    Years,
    Months,
    All,
}

/// Everything the library holds, in memory.
#[derive(Default)]
pub struct State {
    /// Newest first, Trash included.
    pub items: Vec<std::rc::Rc<Item>>,
    pub at: HashMap<i64, usize>,
    pub albums: Vec<Album>,
    pub groups: Vec<String>,
    pub names: Names,
    /// Every word that captions, texts and file names use.
    pub words: HashSet<String>,
    /// Show one photo of each moment.
    stack: bool,
    /// Where the photos are.
    folder: std::path::PathBuf,
    /// The best photo of a moment → how many there are.
    pub stacks: HashMap<i64, usize>,
    /// The others.
    pub behind: HashSet<i64>,
}

impl State {
    pub fn new(photos: Vec<Photo>, albums: Vec<Album>, groups: Vec<String>, s: &Settings) -> State {
        let items: Vec<_> = photos.into_iter().map(|p| std::rc::Rc::new(Item::new(p, &s.jobs))).collect();
        let at = items.iter().enumerate().map(|(i, p)| (p.id(), i)).collect();
        let unique = |f: fn(&Item) -> &Vec<String>| {
            let mut seen = HashSet::new();
            items
                .iter()
                .flat_map(|i| f(i))
                .filter(|n| seen.insert(n.to_lowercase()))
                .cloned()
                .collect()
        };
        let names = Names { people: unique(|i| &i.people), places: unique(|i| &i.places), things: unique(|i| &i.things) };
        let words = items
            .iter()
            .flat_map(|i| yaad_query::words(&i.words))
            .filter(|w| w.chars().count() > 2 && w.chars().all(char::is_alphabetic))
            .collect();
        let mut me = State { items, at, albums, groups, names, words, folder: s.folder.clone(), stack: s.stack, ..State::default() };
        me.pile();
        me
    }

    /// Change what a person says about photos, without reading all again.
    pub fn touch(&mut self, ids: &[i64], f: impl Fn(&mut Photo)) {
        for id in ids {
            if let Some(&i) = self.at.get(id) {
                f(&mut std::rc::Rc::make_mut(&mut self.items[i]).photo);
            }
        }
        self.pile();
    }

    /// Find the photos of the same moment.
    fn pile(&mut self) {
        self.stacks.clear();
        self.behind.clear();
        if self.stack {
            let shots: Vec<_> = self
                .items
                .iter()
                .filter(|i| i.photo.trashed.is_none())
                .filter_map(|i| {
                    Some(yaad_tidy::Shot {
                        id: i.id(),
                        time: i.seconds(),
                        hash: i.photo.hash?,
                        sharpness: i.photo.sharpness,
                        favourite: i.photo.favourite,
                    })
                })
                .collect();
            for g in yaad_tidy::similar(&shots) {
                self.stacks.insert(g[0], g.len());
                self.behind.extend(&g[1..]);
            }
        }
    }

    pub fn get(&self, id: i64) -> Option<&std::rc::Rc<Item>> {
        self.at.get(&id).map(|&i| &self.items[i])
    }

    pub fn live(&self) -> impl Iterator<Item = &std::rc::Rc<Item>> {
        self.items.iter().filter(|i| i.photo.trashed.is_none())
    }

    pub fn album(&self, id: i64) -> Option<&Album> {
        self.albums.iter().find(|a| a.id == id)
    }

    pub fn in_album(&self, a: &Album) -> Vec<std::rc::Rc<Item>> {
        let chips = a.query.as_ref().map(|q| yaad_query::read(q, &self.names));
        self.live()
            .filter(|i| chips.as_ref().map_or_else(|| a.photos.contains(&i.id()), |c| i.has(c)))
            .cloned()
            .collect()
    }

    /// The folders a photo is in, from the photo folder down.
    pub fn folders(&self, i: &Item) -> Vec<String> {
        let path = std::path::Path::new(&i.photo.file.path);
        let dir = path.parent().unwrap_or(path);
        dir.strip_prefix(&self.folder)
            .unwrap_or(dir)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect()
    }

    /// The folders in a folder, and all the photos below each.
    pub fn below(&self, at: &[String]) -> Vec<(String, Vec<std::rc::Rc<Item>>)> {
        let mut all: std::collections::BTreeMap<String, Vec<_>> = Default::default();
        for i in self.live() {
            let f = self.folders(i);
            if f.len() > at.len() && f.starts_with(at) {
                all.entry(f[at.len()].clone()).or_default().push(i.clone());
            }
        }
        all.into_iter().collect()
    }

    /// The photos on a page, in order.
    pub fn on(&self, page: &Page, search: &str) -> Vec<std::rc::Rc<Item>> {
        let pick = |f: &dyn Fn(&Item) -> bool| self.live().filter(|i| f(i)).cloned().collect();
        match page {
            Page::Photos => pick(&|_| true),
            Page::Favourites => pick(&|i| i.photo.favourite),
            Page::Thing(t) => pick(&|i| i.things.iter().any(|x| x.eq_ignore_ascii_case(t))),
            Page::Album(a) => self.album(*a).map(|a| self.in_album(a)).unwrap_or_default(),
            Page::Trash => self.items.iter().filter(|i| i.photo.trashed.is_some()).cloned().collect(),
            Page::Search => {
                let chips = yaad_query::read(search, &self.names);
                pick(&|i| i.has(&chips))
            }
            Page::Folder(at) => pick(&|i| self.folders(i) == *at),
            Page::Things | Page::Library | Page::Albums => Vec::new(),
        }
    }
}

/// `1 photo`, `25 photos`
pub fn photos(n: usize) -> String {
    format!("{n} {}", if n == 1 { "photo" } else { "photos" })
}
