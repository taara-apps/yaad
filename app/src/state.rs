//! The library as the window sees it: every photo with what is known of it,
//! and the pages it can be seen through.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use gtk::glib;
use yaad_library::{Album, Ask, Face, Library, Photo};
use yaad_query::{Chip, Facts, Names};

use crate::sense::Sense;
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
    /// Taken south of the equator.
    south: bool,
    pub people: Vec<String>,
    /// Where it was taken, if that has a name.
    pub spot: Option<yaad_place::Spot>,
    /// Its name, and what it is in: "Agra", "Uttar Pradesh", "India".
    pub places: Vec<String>,
    pub things: Vec<String>,
    pub colours: Vec<String>,
    pub caption: String,
    pub text: String,
    words: String,
    /// The other files of this shot: a RAW and its JPEG are one photo.
    pub others: Vec<std::rc::Rc<Item>>,
}

/// Which model does which job.
pub type Jobs = std::collections::BTreeMap<String, String>;

impl Item {
    /// `folder` is where all the photos are.
    pub fn new(photo: Photo, jobs: &Jobs, folder: &std::path::Path, places: bool) -> Item {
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
        // The folders it's in are names that somebody gave it, too.
        let path = std::path::Path::new(&photo.file.path);
        let name = path.strip_prefix(folder).unwrap_or(path).to_string_lossy();
        let spot = places.then(|| crate::places::read(&photo.spot)).flatten();
        let within = spot.iter().flat_map(|s| [&s.name, &s.region, &s.country]).filter(|n| !n.is_empty()).cloned();
        let mut places: Vec<String> = Vec::new();
        for n in within {
            if !places.contains(&n) {
                places.push(n);
            }
        }
        Item {
            key: (photo.file.path.clone(), photo.file.modified),
            shape: f64::from(photo.file.width.max(1)) / f64::from(photo.file.height.max(1)),
            year,
            month,
            day,
            south: photo.file.place.is_some_and(|p| p.0 < 0.0),
            people: all("person"),
            spot,
            places,
            things: all("thing"),
            colours: all("colour"),
            words: format!("{caption}\n{text}\n{name}"),
            caption,
            text,
            photo,
            others: Vec::new(),
        }
    }

    pub fn id(&self) -> i64 {
        self.photo.id
    }

    /// The numbers of all its files.
    /// All files of the shot, together.
    pub fn bytes(&self) -> u64 {
        self.photo.file.size + self.others.iter().map(|o| o.photo.file.size).sum::<u64>()
    }

    pub fn is_screenshot(&self) -> bool {
        let path = self.photo.file.path.to_lowercase();
        path.contains("screenshot") || path.contains("screen shot") || self.photo.labels.iter().any(|l| l.value == "Screenshot")
    }

    pub fn ids(&self) -> impl Iterator<Item = i64> {
        std::iter::once(self.id()).chain(self.others.iter().map(|o| o.id()))
    }

    pub fn is_raw(&self) -> bool {
        yaad_scan::raw::is(self.key.0.as_ref())
    }

    /// Is there a RAW in it?
    pub fn has_raw(&self) -> bool {
        self.is_raw() || self.others.iter().any(|o| o.is_raw())
    }

    pub fn is_video(&self) -> bool {
        self.photo.file.length.is_some()
    }

    /// The video of a Live Photo.
    pub fn live(&self) -> Option<&Item> {
        self.others.iter().find(|o| o.is_video()).map(|o| &**o)
    }

    /// `JPEG`, `PNG`, `RAW`
    pub fn kind(&self) -> String {
        if self.is_raw() {
            return "RAW".into();
        }
        let ext = std::path::Path::new(&self.key.0).extension().unwrap_or_default().to_string_lossy().to_uppercase();
        match ext.as_str() {
            "JPG" => "JPEG".into(),
            "HIF" | "HEIF" => "HEIC".into(),
            "TIF" => "TIFF".into(),
            _ => ext,
        }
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
        let raw = if self.has_raw() { ", RAW" } else { "" };
        let moves = match self.photo.file.length {
            Some(l) => format!(", video, {}", crate::player::clock(l)),
            None if self.live().is_some() => ", Live Photo".into(),
            None => String::new(),
        };
        format!("{what}, {}{moves}{raw}{loved}", self.date())
    }

    fn facts(&self) -> Facts<'_> {
        Facts {
            year: self.year,
            month: self.month,
            south: self.south,
            people: &self.people,
            places: &self.places,
            things: &self.things,
            colours: &self.colours,
            types: match (self.is_video(), self.live().is_some(), self.has_raw()) {
                (true, ..) => &["Videos"],
                (_, true, true) => &["Live Photos", "RAW"],
                (_, true, _) => &["Live Photos"],
                (_, _, true) => &["RAW"],
                _ => &[],
            },
            words: &self.words,
        }
    }

    pub fn has(&self, chips: &[Chip]) -> bool {
        !chips.is_empty() && chips.iter().all(|c| yaad_query::matches(c, &self.facts()))
    }

    fn seconds(&self) -> i64 {
        on_clock(&self.photo.file.taken).unwrap_or(0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Photos,
    Videos,
    Search,
    Favourites,
    Things,
    Thing(String),
    Memories,
    CleanUp,
    /// The locked album, or one of the albums in it.
    Locked(Option<String>),
    /// The one with this name: see `Tale`.
    Memory(String),
    People,
    Person(Who),
    Places,
    /// One place, or some that are next to each other.
    Place(Vec<yaad_place::Spot>),
    /// Folders in the photo folder, from the top.
    Folder(Vec<String>),
    Albums,
    Album(i64),
    Trash,
    /// On phones: the way to everything else.
    Library,
}

/// So many in one heap: when these are gone, the next ones come.
const MOST: usize = 60;

/// Photos that could go, for one reason.
#[derive(Clone)]
pub struct Heap {
    pub title: &'static str,
    pub sub: String,
    pub scraps: Vec<Scrap>,
}

#[derive(Clone)]
pub struct Scrap {
    pub item: std::rc::Rc<Item>,
    pub note: &'static str,
    /// It goes, unless a person says no.
    pub go: bool,
}

/// Looks the same.
impl PartialEq for Scrap {
    fn eq(&self, b: &Scrap) -> bool {
        (self.item.id(), &self.item.key, self.note, self.go) == (b.item.id(), &b.item.key, b.note, b.go)
    }
}

/// A memory, with its photos in the order of time.
#[derive(Clone)]
pub struct Tale {
    pub id: String,
    pub birthday: bool,
    pub title: String,
    pub sub: String,
    pub items: Vec<std::rc::Rc<Item>>,
}

/// A person with a name, or a group of faces that nobody has named.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    Named(i64),
    New(i64),
}

impl Who {
    pub fn of(f: &Face) -> Option<Who> {
        f.person.map(Who::Named).or(f.group.map(Who::New))
    }
}

pub struct Person {
    pub who: Who,
    /// Empty if nobody said it yet.
    pub name: String,
    /// In photos that are there and not in Trash.
    pub faces: Vec<Face>,
}

impl Person {
    /// The face to show for them: sharp and large, from a photo that is there.
    pub fn best(&self) -> Option<&Face> {
        best(&self.faces)
    }
}

pub fn best(faces: &[Face]) -> Option<&Face> {
    let worth = |f: &Face| f.sure + 2.0 * crate::eyes::size(&f.place).min(0.3);
    faces.iter().max_by(|a, b| worth(a).total_cmp(&worth(b)))
}

/// All that the library says, read at one time.
pub struct Read {
    pub photos: Vec<Photo>,
    pub albums: Vec<Album>,
    pub groups: Vec<String>,
    faces: Vec<Face>,
    people: Vec<(i64, String)>,
    asks: Vec<Ask>,
    birthdays: Vec<(i64, String)>,
}

impl Read {
    pub fn all(l: &Library) -> Result<Read, yaad_library::Error> {
        Ok(Read {
            photos: l.photos()?,
            albums: l.albums()?,
            groups: l.groups()?,
            faces: l.faces()?,
            people: l.people()?,
            asks: l.asks()?,
            birthdays: l.birthdays()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    Years,
    Months,
    All,
}

/// Why a search found a photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Why {
    /// 2: something says so. 1: it looks like it. 0: a part of a word.
    pub rank: u8,
    score: f32,
}

/// Everything the library holds, in memory.
#[derive(Default)]
pub struct State {
    /// Newest first, Trash included.
    pub items: Vec<std::rc::Rc<Item>>,
    pub at: HashMap<i64, usize>,
    /// What the locked album shows while it is open, and the album each photo
    /// was locked with. Nothing else knows of these.
    pub locked: Vec<(std::rc::Rc<Item>, Option<String>)>,
    pub albums: Vec<Album>,
    pub groups: Vec<String>,
    pub names: Names,
    /// Those with a name first, and those with many faces.
    pub people: Vec<Person>,
    pub asks: Vec<Ask>,
    /// Of whom, and when: `1990-12-23`.
    pub birthdays: Vec<(i64, String)>,
    /// Photos of one moment that look nearly the same, the best one first.
    alike: Vec<Vec<i64>>,
    heaps: RefCell<Option<std::rc::Rc<Vec<Heap>>>>,
    /// The memories of a day, once somebody has asked for them.
    tales: RefCell<Option<(yaad_memory::Date, std::rc::Rc<Vec<Tale>>)>>,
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
    /// Knows what photos look like.
    pub sense: std::rc::Rc<Sense>,
}

impl State {
    pub fn new(read: Read, s: &Settings) -> State {
        let Read { photos, albums, groups, faces, people, asks, birthdays } = read;
        let people = persons(faces, people);
        // A photo that doesn't say where it's from is from where most are.
        let count = |south: bool| photos.iter().filter_map(|p| p.file.place).filter(|p| (p.0 < 0.0) == south).count();
        let south = count(true) > count(false);
        let item = |p: Photo| {
            let lost = p.file.place.is_none();
            let mut i = Item::new(p, &s.jobs, &s.folder, s.places);
            i.south |= lost && south;
            std::rc::Rc::new(i)
        };
        let items = one_each(photos.into_iter().map(item).collect());
        let at = items.iter().enumerate().flat_map(|(i, p)| p.ids().map(move |id| (id, i))).collect();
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
        let mut me = State { items, at, albums, groups, names, words, people, asks, birthdays, folder: s.folder.clone(), stack: s.stack, ..State::default() };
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

    /// These photos with all their files.
    pub fn whole(&self, ids: &[i64]) -> Vec<i64> {
        ids.iter().flat_map(|id| self.get(*id).map_or(vec![*id], |i| i.ids().collect())).collect()
    }

    /// The short stories for today.
    pub fn memories(&self) -> std::rc::Rc<Vec<Tale>> {
        let now = glib::DateTime::now_local().map_or((1970, 1, 1), |d| (d.year(), d.month() as u32, d.day_of_month() as u32));
        if let Some((day, tales)) = &*self.tales.borrow()
            && *day == now
        {
            return tales.clone();
        }
        let items: Vec<&std::rc::Rc<Item>> = self.live().filter(|i| !i.is_video() && !self.behind.contains(&i.id())).collect();
        let moments: Vec<yaad_memory::Moment> = items
            .iter()
            .map(|i| {
                let clock = |r: std::ops::Range<usize>| i.photo.file.taken.get(r).and_then(|t| t.parse::<u32>().ok()).unwrap_or(0);
                let albums = self.albums.iter().filter(|a| a.photos.contains(&i.id())).map(|a| a.name.as_str());
                yaad_memory::Moment {
                    // A date that is only that of the file says nothing.
                    date: if dated(&i.photo) { (i.year, i.month, i.day) } else { (0, 0, 0) },
                    time: clock(11..13) * 3600 + clock(14..16) * 60 + clock(17..19),
                    place: i.spot.as_ref().map(|s| [s.name.as_str(), s.region.as_str(), s.country.as_str()]),
                    at: i.photo.file.place,
                    people: &i.people,
                    favourite: i.photo.favourite,
                    sharpness: i.photo.sharpness,
                    words: albums.chain([i.words.as_str()]).collect(),
                }
            })
            .collect();
        let days = |(id, day): &(i64, String)| {
            let mut p = day.split('-').map(|p| p.parse::<u32>().ok());
            let day = (p.next()?? as i32, p.next()??, p.next()??);
            Some((self.person(Who::Named(*id))?.name.clone(), day))
        };
        let birthdays: Vec<_> = self.birthdays.iter().filter_map(days).collect();
        let tales = yaad_memory::memories(&moments, now, &birthdays).into_iter();
        let tales = tales.map(|m| Tale { items: m.photos.iter().map(|i| items[*i].clone()).collect(), id: m.id, birthday: m.kind == yaad_memory::Kind::Birthday, title: m.title, sub: m.sub });
        let tales = std::rc::Rc::new(tales.collect::<Vec<_>>());
        self.tales.replace(Some((now, tales.clone())));
        tales
    }

    pub fn memory(&self, id: &str) -> Option<Tale> {
        self.memories().iter().find(|t| t.id == id).cloned()
    }

    /// Find the photos of the same moment.
    fn pile(&mut self) {
        self.tales.take();
        self.heaps.take();
        self.stacks.clear();
        self.behind.clear();
        {
            let shots: Vec<_> = self
                .items
                .iter()
                .filter(|i| i.photo.trashed.is_none() && !i.is_video())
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
            self.alike = yaad_tidy::similar(&shots);
            for g in self.alike.iter().filter(|_| self.stack) {
                self.stacks.insert(g[0], g.len());
                self.behind.extend(&g[1..]);
            }
        }
    }

    /// What could go: each heap with the reason.
    pub fn heaps(&self) -> std::rc::Rc<Vec<Heap>> {
        self.heaps.borrow_mut().get_or_insert_with(|| self.find_heaps().into()).clone()
    }

    /// Of the shots that look nearly the same: which one this is, the best
    /// first, and how many there are. None when there is nothing to compare.
    pub fn takes(&self, id: i64) -> Option<(usize, usize)> {
        let group = self.alike.iter().find(|g| g.contains(&id))?;
        let here: Vec<_> = group.iter().filter_map(|i| self.get(*i)).filter(|i| i.photo.trashed.is_none()).collect();
        let done = here.iter().skip(1).all(|i| i.photo.kept);
        here.iter().position(|i| i.id() == id).filter(|_| here.len() > 1 && !done).map(|at| (at, here.len()))
    }

    fn find_heaps(&self) -> Vec<Heap> {
        /// Blurrier than this is out of focus for everybody.
        const BLURRY: f64 = 0.42;
        const WEEKS: i64 = 14 * 24 * 3600;
        let now = glib::DateTime::now_utc().map_or(0, |t| t.to_unix());
        let safe: HashSet<i64> = self.albums.iter().filter(|a| a.query.is_none()).flat_map(|a| a.photos.iter().copied()).collect();
        let scrap = |i: &std::rc::Rc<Item>, note: &'static str, go: bool| Scrap { item: i.clone(), note, go: go && !i.photo.favourite && !i.photo.kept && !safe.contains(&i.id()) };
        let mut out = Vec::new();
        let mut told = HashSet::new();
        for g in &self.alike {
            let items: Vec<_> = g.iter().filter_map(|i| self.get(*i)).collect();
            if items.len() < 2 || items[1..].iter().all(|i| i.photo.kept) {
                continue;
            }
            told.extend(g.iter().copied());
            let copies = items[1..].iter().all(|i| i.photo.file.size == items[0].photo.file.size && i.photo.hash == items[0].photo.hash);
            let apart = items.iter().map(|i| i.seconds()).max().unwrap_or(0) - items.iter().map(|i| i.seconds()).min().unwrap_or(0);
            let (title, sub) = match (copies, items.len(), apart) {
                (true, ..) => ("The Same Photo Again", "These files are copies of each other.".to_owned()),
                (_, 2, 0) => ("Almost the Same Shot", "These were taken at the same moment.".into()),
                (_, 2, 1) => ("Almost the Same Shot", "These were taken 1 second apart.".into()),
                (_, 2, s) if s < 60 => ("Almost the Same Shot", format!("These were taken {s} seconds apart.")),
                (_, 2, _) => ("Almost the Same Shot", "These were taken a minute apart.".into()),
                _ => ("Similar Photos", "Yaad keeps the best one. You can choose another.".into()),
            };
            let best = if copies { "Best: the first one" } else if items[0].photo.favourite { "Best: a favourite" } else { "Best: the sharpest" };
            let rest = if copies { "A copy" } else { "Almost the same" };
            let scraps = items.iter().enumerate().map(|(n, i)| scrap(i, if n == 0 { best } else { rest }, n > 0)).collect();
            out.push(Heap { title, sub, scraps });
        }
        // The newest first, like everywhere.
        out.sort_by_key(|h| std::cmp::Reverse(h.scraps[0].item.seconds()));
        let still = || self.live().filter(|i| !i.is_video() && !i.photo.kept && !i.photo.favourite && !told.contains(&i.id()));
        let mut more = |title, sub: &str, all: Vec<Scrap>| {
            let n = all.len();
            if n > 0 {
                let sub = if n > MOST { format!("{sub} The first {MOST} of {n}.") } else { sub.to_owned() };
                out.push(Heap { title, sub, scraps: all.into_iter().take(MOST).collect() });
            }
        };
        more("Blurry Photos", "Nothing in them is sharp.", still().filter(|i| i.photo.blur.is_some_and(|b| b > BLURRY) && !i.is_screenshot()).map(|i| scrap(i, "Out of focus", true)).collect());
        let old = |i: &&std::rc::Rc<Item>| i.is_screenshot() && now - i.photo.opened.unwrap_or(0).max(i.photo.added) > WEEKS;
        // Nobody can tell from the picture whether it's still needed.
        more("Old Screenshots", "You have not opened these for 2 weeks.", still().filter(old).map(|i| scrap(i, "Not opened", false)).collect());
        out
    }

    pub fn get(&self, id: i64) -> Option<&std::rc::Rc<Item>> {
        if id < 0 {
            return self.locked.iter().map(|l| &l.0).find(|i| i.id() == id);
        }
        self.at.get(&id).map(|&i| &self.items[i])
    }

    /// `2 photos, 1 video`
    pub fn count(&self, ids: &[i64]) -> String {
        counted(ids.iter().filter_map(|i| self.get(*i)))
    }

    pub fn live(&self) -> impl Iterator<Item = &std::rc::Rc<Item>> {
        self.items.iter().filter(|i| i.photo.trashed.is_none())
    }

    pub fn album(&self, id: i64) -> Option<&Album> {
        self.albums.iter().find(|a| a.id == id)
    }

    pub fn in_album(&self, a: &Album) -> Vec<std::rc::Rc<Item>> {
        match &a.query {
            // The newest first, as in other albums.
            Some(q) => self.look_for(q, true).into_iter().map(|f| f.1).collect(),
            None => self.live().filter(|i| i.ids().any(|id| a.photos.contains(&id))).cloned().collect(),
        }
    }

    /// What a search finds, and why: because somebody or something says so, or
    /// because of what it looks like. In the order of the library.
    fn look_for(&self, text: &str, album: bool) -> Vec<(Why, std::rc::Rc<Item>)> {
        let chips = yaad_query::read(text, &self.names);
        let near = yaad_query::scene(text, &chips).and_then(|s| self.sense.near(&s, album));
        let Some(near) = near else {
            let why = Why { rank: 2, score: 0.0 };
            return self.live().filter(|i| i.has(&chips)).map(|i| (why, i.clone())).collect();
        };
        let why = |i: &Item| {
            let facts = i.facts();
            let score = i.ids().filter_map(|id| near.get(&id)).copied().max_by(f32::total_cmp);
            if i.has(&chips) {
                let sure = chips.iter().all(|c| yaad_query::sure(c, &facts));
                return Some(Why { rank: if sure { 2 } else { 0 }, score: score.unwrap_or(0.0) });
            }
            // A date or a person has to be right all the same.
            let fits = || chips.iter().filter(|c| !yaad_query::looks(c)).all(|c| yaad_query::matches(c, &facts));
            score.filter(|_| fits()).map(|score| Why { rank: 1, score })
        };
        self.live().filter_map(|i| Some((why(i)?, i.clone()))).collect()
    }

    /// Does somebody or something say this of a photo? Asks no network.
    pub fn says(&self, text: &str) -> bool {
        let chips = yaad_query::read(text, &self.names);
        self.live().any(|i| i.has(&chips))
    }

    /// The best first. Those that are as good stay in the order of the library.
    pub fn find(&self, text: &str) -> Vec<(Why, std::rc::Rc<Item>)> {
        let mut all = self.look_for(text, false);
        all.sort_by(|(a, _), (b, _)| b.rank.cmp(&a.rank).then(b.score.total_cmp(&a.score)));
        all
    }

    pub fn person(&self, who: Who) -> Option<&Person> {
        self.people.iter().find(|p| p.who == who)
    }

    /// The photos somebody is in.
    pub fn with(&self, p: &Person) -> HashSet<usize> {
        p.faces.iter().filter_map(|f| self.at.get(&f.photo).copied()).collect()
    }

    /// The faces in a photo that are worth a name: those that are no
    /// strangers far away.
    pub fn faces(&self, i: &Item) -> Vec<Face> {
        let ids: Vec<i64> = i.ids().collect();
        let mut all: Vec<Face> = self.people.iter().flat_map(|p| &p.faces).filter(|f| ids.contains(&f.photo)).cloned().collect();
        // The RAW and its JPEG show the same people.
        all.sort_by_key(|f| (ids.iter().position(|id| *id == f.photo), (f.place[0] * 1e6) as i64));
        let first = all.iter().find(|f| f.place[2] > 0.0).map(|f| f.photo);
        let mut seen = HashSet::new();
        all.retain(|f| f.place[2] == 0.0 || Some(f.photo) == first);
        all.retain(|f| f.person.is_none_or(|p| seen.insert(p)));
        all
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
            Page::Videos => pick(&Item::is_video),
            Page::Favourites => pick(&|i| i.photo.favourite),
            Page::Thing(t) => pick(&|i| i.things.iter().any(|x| x.eq_ignore_ascii_case(t))),
            Page::Person(who) => {
                let mut at: Vec<usize> = self.person(*who).map(|p| self.with(p).into_iter().collect()).unwrap_or_default();
                at.sort_unstable();
                at.into_iter().map(|i| self.items[i].clone()).filter(|i| i.photo.trashed.is_none()).collect()
            }
            Page::Album(a) => self.album(*a).map(|a| self.in_album(a)).unwrap_or_default(),
            Page::Trash => self.items.iter().filter(|i| i.photo.trashed.is_some()).cloned().collect(),
            Page::Search => self.find(search).into_iter().map(|f| f.1).collect(),
            Page::Folder(at) => pick(&|i| self.folders(i) == *at),
            Page::Place(at) => pick(&|i| i.spot.as_ref().is_some_and(|s| at.contains(s))),
            Page::Memory(id) => self.memory(id).map(|t| t.items).unwrap_or_default(),
            Page::Locked(a) => self.locked.iter().filter(|l| a.is_none() || l.1 == *a).map(|l| l.0.clone()).collect(),
            Page::Things | Page::CleanUp | Page::Memories | Page::People | Page::Places | Page::Library | Page::Albums => Vec::new(),
        }
    }
}

/// Sort the faces by who they are of.
fn persons(faces: Vec<Face>, names: Vec<(i64, String)>) -> Vec<Person> {
    let mut names: HashMap<i64, String> = names.into_iter().collect();
    let mut all: HashMap<Who, Vec<Face>> = HashMap::new();
    for f in faces {
        if let Some(who) = Who::of(&f) {
            all.entry(who).or_default().push(f);
        }
    }
    let mut people: Vec<Person> = all
        .into_iter()
        .map(|(who, faces)| {
            let name = if let Who::Named(p) = who { names.remove(&p).unwrap_or_default() } else { String::new() };
            Person { who, name, faces }
        })
        .collect();
    people.sort_by_cached_key(|p| {
        let (new, id) = match p.who {
            Who::Named(id) => (false, id),
            Who::New(id) => (true, id),
        };
        (new, std::cmp::Reverse(p.faces.len()), id)
    });
    people
}

/// Is the date from the photo itself, or only when the file last changed?
fn dated(p: &Photo) -> bool {
    let Some(taken) = on_clock(&p.file.taken) else { return true };
    let apart = taken - p.file.modified;
    // No place on Earth has a clock like that: there is no need to ask.
    if apart.abs() > 15 * 3600 || apart % 900 != 0 {
        return true;
    }
    glib::DateTime::from_unix_local(p.file.modified).map_or(true, |t| t.utc_offset().as_seconds() != apart)
}

/// Seconds since 1970 of `2026-08-14 18:42:10`, as if clocks were the same
/// everywhere. Asked for every photo after each change, so it must be quick.
fn on_clock(t: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Years begin in March here: a leap day is the last one.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 719_469;
    Some(days * 86400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?)
}

/// One item for each shot. A RAW hides behind the picture that was made of
/// it, unless only one of them is in Trash.
fn one_each(mut items: Vec<std::rc::Rc<Item>>) -> Vec<std::rc::Rc<Item>> {
    let files: Vec<_> = items.iter().map(|i| (i.key.0.as_str(), i.photo.file.length)).collect();
    let shots = yaad_scan::shots(&files);
    let mut hidden = HashSet::new();
    for shot in shots {
        for bin in [false, true] {
            let mut files = shot.iter().copied().filter(|i| items[*i].photo.trashed.is_some() == bin);
            let Some(first) = files.next() else { continue };
            let others: Vec<_> = files.collect();
            let behind: Vec<_> = others.iter().map(|i| items[*i].clone()).collect();
            let item = std::rc::Rc::make_mut(&mut items[first]);
            item.photo.favourite |= behind.iter().any(|o| o.photo.favourite);
            // A picture that lost the camera's facts gets them back.
            let to = &mut item.photo.file;
            if let Some(o) = behind.iter().find(|o| !o.photo.file.camera.is_empty()).filter(|_| to.camera.is_empty()) {
                to.camera.clone_from(&o.photo.file.camera);
                to.exposure.clone_from(&o.photo.file.exposure);
            }
            if let Some(o) = behind.iter().find(|o| dated(&o.photo)).filter(|_| !dated(&item.photo)) {
                item.photo.file.taken.clone_from(&o.photo.file.taken);
                (item.year, item.month, item.day) = (o.year, o.month, o.day);
            }
            item.others = behind;
            hidden.extend(others);
        }
    }
    if hidden.is_empty() {
        return items;
    }
    let mut left: Vec<_> = items.into_iter().enumerate().filter(|(i, _)| !hidden.contains(i)).map(|(_, item)| item).collect();
    left.sort_by(|a, b| b.photo.file.taken.cmp(&a.photo.file.taken).then(b.id().cmp(&a.id())));
    left
}

/// `1 photo`, `25 photos`
pub fn photos(n: usize) -> String {
    format!("{n} {}", if n == 1 { "photo" } else { "photos" })
}

/// `12 photos`, `1 video` or `12 photos, 1 video`
pub fn counted<'a>(all: impl IntoIterator<Item = &'a std::rc::Rc<Item>>) -> String {
    let (mut stills, mut films) = (0, 0);
    for i in all {
        *(if i.is_video() { &mut films } else { &mut stills }) += 1;
    }
    let videos = format!("{films} {}", if films == 1 { "video" } else { "videos" });
    match (stills, films) {
        (n, 0) => photos(n),
        (0, _) => videos,
        (n, _) => format!("{}, {videos}", photos(n)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(id: i64, path: &str, camera: &str, taken: &str) -> Photo {
        let mut p = Photo { id, ..Photo::default() };
        (p.file.path, p.file.camera, p.file.taken) = (path.into(), camera.into(), taken.into());
        p
    }

    #[test]
    fn a_folder_has_a_name_to_search_for() {
        let p = photo(1, "/home/kabir/Pictures/Trips/Goa 2019/1.jpg", "", "2026-01-01 10:00:00");
        let item = Item::new(p, &Default::default(), "/home/kabir/Pictures".as_ref(), true);
        let finds = |q: &str| item.has(&yaad_query::read(q, &Names::default()));
        assert!(finds("goa") && finds("trips goa"));
        assert!(!finds("kabir") && !finds("pictures"), "that is where all of them are");
    }

    #[test]
    fn a_raw_and_its_jpeg_are_one_photo() {
        let mut photos = vec![
            photo(1, "/a/1.JPG", "", "2026-01-01 10:00:00"),
            photo(2, "/a/2.jpg", "", "2025-01-01 10:00:00"),
            photo(3, "/a/1.NEF", "Nikon", "2024-01-01 10:00:00"),
        ];
        photos[2].favourite = true;
        // The JPEG has only the date of the file.
        let day = gtk::glib::DateTime::from_local(2026, 1, 1, 10, 0, 0.0).unwrap();
        photos[0].file.modified = day.to_unix();
        let make = |photos: &[Photo]| {
            one_each(photos.iter().map(|p| std::rc::Rc::new(Item::new(p.clone(), &Default::default(), "/p".as_ref(), true))).collect())
        };
        let items = make(&photos);
        assert_eq!(items.iter().map(|i| i.id()).collect::<Vec<_>>(), [2, 1], "by the date in the RAW");
        assert_eq!(items[1].ids().collect::<Vec<_>>(), [1, 3]);
        assert!(items[1].photo.favourite && items[1].has_raw() && !items[1].is_raw());
        assert_eq!((items[1].year, items[1].kind(), items[1].others[0].kind()), (2024, "JPEG".into(), "RAW".into()));
        let mut own = photos.clone();
        own[0].file.modified += 60;
        assert_eq!(make(&own)[0].year, 2026, "its own date is better");
        // One of them in Trash: two photos again.
        photos[0].trashed = Some(5);
        assert_eq!(make(&photos).len(), 3);
        photos[2].trashed = Some(5);
        assert_eq!(make(&photos).len(), 2);
    }

    #[test]
    fn what_is_said_comes_before_what_it_looks_like() {
        let mut s = State::default();
        let paths = ["/p/card.jpg", "/p/1.jpg", "/p/car.jpg", "/p/2.jpg", "/p/3.jpg"];
        for (id, path) in (1..).zip(paths) {
            let p = photo(id, path, "", if id == 4 { "2025-05-01 10:00:00" } else { "2026-01-01 10:00:00" });
            s.items.push(std::rc::Rc::new(Item::new(p, &Default::default(), "/p".as_ref(), true)));
        }
        let ids = |s: &State, q: &str| s.find(q).iter().map(|f| f.1.id()).collect::<Vec<_>>();
        assert_eq!(ids(&s, "car"), [1, 3]);
        s.sense.set(Some(&crate::sense::SETS[0]), 50.0);
        assert_eq!(ids(&s, "car"), [1, 3], "no answer yet");
        s.sense.heard(crate::sense::Said::Found("car".into(), Some(vec![(2, 0.1), (4, 0.12)])));
        assert_eq!(ids(&s, "car"), [3, 4, 2, 1]);
        assert_eq!(ids(&s, "car 2026"), [3, 2, 1], "a year is a fact");
        let album = Album { id: 1, name: String::new(), query: Some("car".into()), group: String::new(), photos: HashSet::new() };
        assert_eq!(s.in_album(&album).iter().map(|i| i.id()).collect::<Vec<_>>(), [1, 2, 3, 4]);
    }

    #[test]
    fn the_clock_counts_like_glib() {
        for n in (-2_000_000_000i64..4_000_000_000).step_by(86_399 * 97) {
            let text = glib::DateTime::from_unix_utc(n).unwrap().format("%Y-%m-%d %H:%M:%S").unwrap();
            assert_eq!(on_clock(&text), Some(n), "{text}");
        }
        assert_eq!((on_clock(""), on_clock("0000-00-00 00:00:00"), on_clock("words, words, words")), (None, None, None));
    }

    #[test]
    fn videos_and_live_photos() {
        let film = |id, path, long| {
            let mut p = photo(id, path, "", "2026-01-01 10:00:00");
            p.file.length = Some(long);
            p
        };
        let all = [photo(1, "/p/a.heic", "", "2026-01-01 10:00:00"), film(2, "/p/a.mov", 2.5), film(3, "/p/b.mp4", 90.0)];
        let items = one_each(all.map(|p| std::rc::Rc::new(Item::new(p, &Default::default(), "/p".as_ref(), true))).to_vec());
        assert_eq!(counted(items.iter()), "1 photo, 1 video");
        let ids = |q: &str| items.iter().filter(|i| i.has(&yaad_query::read(q, &Names::default()))).map(|i| i.id()).collect::<Vec<_>>();
        assert_eq!((ids("videos"), ids("live photos")), (vec![3], vec![1]));
        assert!(items.iter().any(|i| i.says().ends_with(", video, 1:30")));
    }
}
