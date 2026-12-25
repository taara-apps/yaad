//! What the person chose, in one small JSON file.

use std::collections::BTreeMap;
use std::path::PathBuf;

use gtk::glib;
use serde::{Deserialize, Serialize};
use yaad_choose::{Computer, Level};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub folder: PathBuf,
    /// Where the locked album is, if there is one.
    pub locked: Option<PathBuf>,
    /// `system`, `light` or `dark`.
    pub style: String,
    pub stack: bool,
    pub watch: bool,
    /// Write names, tags and places to files beside the photos. Off until
    /// somebody asks for it: nobody expects new files in their folder.
    pub labels: bool,
    pub plugged: bool,
    /// Pause the models while the processor is hot.
    pub cool: bool,
    /// How much the models may ask of the computer: `auto`, `light`,
    /// `standard` or `best`.
    pub power: String,
    /// Which model does which job: `things`, `text`, `captions` → its id.
    pub jobs: BTreeMap<String, String>,
    /// How alike two faces of one person must be, 0 to 100.
    pub alike: f64,
    /// The smallest face to show: `tiny`, `medium` or `large`.
    pub face: String,
    /// How close a photo must be to the words of a search, 0 to 100.
    pub close: f64,
    /// Another app on this computer that has a model.
    pub server: String,
    pub server_model: String,
    pub fuzzy: bool,
    /// Newest in the library first, instead of newest photo.
    pub by_added: bool,
    pub recent: Vec<String>,
    pub row: f64,
    pub sidebar: bool,
    /// The window as it was: width, height, and if it filled the screen.
    pub window: Option<(i32, i32, bool)>,
    /// Say where photos were taken, and show them on a map.
    pub places: bool,
    /// Make short stories of the photos.
    pub memories: bool,
    /// Find similar, blurry and old photos.
    pub clean: bool,
    /// Cards above the photos.
    pub highlights: bool,
    /// May Yaad use the internet for what is below?
    pub internet: bool,
    /// Get the map with streets from OpenStreetMap.
    pub streets: bool,
    /// Copies for others don't say where a photo was taken.
    pub share_no_place: bool,
    /// And they are smaller.
    pub share_small: bool,
    /// Look for a newer Yaad once a day. Off until somebody asks for it.
    pub updates: bool,
    /// When it last looked, in seconds since 1970.
    pub checked: i64,
    /// The way in which the faces were put together: see `eyes::WAY`.
    pub way: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            folder: glib::user_special_dir(glib::UserDirectory::Pictures)
                .unwrap_or_else(|| glib::home_dir().join("Pictures")),
            locked: None,
            style: "system".into(),
            stack: true,
            watch: true,
            labels: false,
            plugged: true,
            cool: true,
            power: "auto".into(),
            jobs: BTreeMap::new(),
            alike: 60.0,
            face: "medium".into(),
            close: 50.0,
            server: "http://localhost:11434".into(),
            server_model: String::new(),
            fuzzy: true,
            by_added: false,
            recent: Vec::new(),
            row: 172.0,
            sidebar: true,
            window: None,
            places: true,
            memories: true,
            clean: true,
            highlights: true,
            internet: false,
            streets: false,
            share_no_place: true,
            share_small: false,
            updates: false,
            checked: 0,
            way: 0,
        }
    }
}

fn file() -> PathBuf {
    glib::user_config_dir().join("yaad/settings.json")
}

impl Settings {
    /// How many parts of the processor a model may use.
    pub fn threads(&self) -> usize {
        self.level().threads(&Computer::here())
    }

    /// What was chosen for this computer, by Yaad or by a person.
    pub fn level(&self) -> Level {
        match self.power.as_str() {
            "light" => Level::Light,
            "standard" => Level::Standard,
            "best" => Level::Best,
            _ => Level::of(&Computer::here()),
        }
    }

    pub fn load() -> Settings {
        let s = Settings::read();
        crate::web::set(s.internet);
        s
    }

    fn read() -> Settings {
        let Ok(text) = std::fs::read_to_string(file()) else {
            return Settings::default();
        };
        let read = serde_json::from_str::<Settings>(&text).map(|mut s| {
            // Who asked for updates before there was one switch for all of it
            // has said yes to the internet.
            s.internet |= s.updates && !text.contains("\"internet\"");
            s
        });
        read.unwrap_or_else(|e| {
            // Kept, so a slip while editing by hand costs nothing.
            let kept = file().with_extension("json.broken");
            eprintln!("yaad: settings can't be read ({e}); kept as {}", kept.display());
            let _ = std::fs::rename(file(), kept);
            Settings::default()
        })
    }

    pub fn save(&self) {
        crate::web::set(self.internet);
        let write = || -> std::io::Result<()> {
            let to = file();
            std::fs::create_dir_all(to.parent().expect("in a folder"))?;
            let part = to.with_extension("json.part");
            std::fs::write(&part, serde_json::to_string_pretty(self)?)?;
            std::fs::rename(part, to)
        };
        if let Err(e) = write() {
            eprintln!("yaad: couldn't save the settings: {e}");
        }
    }
}
