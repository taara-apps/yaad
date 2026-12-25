//! Remembers the photos, what the person said about them (favourites, albums,
//! Trash) and what was learned from them. One SQLite file. It never touches
//! the photos themselves.

use std::collections::{HashMap, HashSet};
use std::path::Path;

pub use rusqlite::Error;
use rusqlite::{Connection, OptionalExtension, params};

type Result<T> = std::result::Result<T, Error>;

/// What a file says about itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct New {
    pub path: String,
    pub size: u64,
    pub modified: i64,
    pub taken: String,
    pub width: u32,
    pub height: u32,
    pub place: Option<(f64, f64)>,
    pub camera: String,
    pub exposure: String,
    /// Seconds, for a video.
    pub length: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Photo {
    pub id: i64,
    pub file: New,
    /// When Yaad first saw it, in Unix seconds.
    pub added: i64,
    pub favourite: bool,
    /// Unix seconds.
    pub trashed: Option<i64>,
    pub hash: Option<u64>,
    pub sharpness: f64,
    pub labels: Vec<Label>,
    /// What the place is called, if somebody has looked: see `set_spots`.
    pub spot: String,
    /// How blurry it is, once somebody has measured it: see `set_blur`.
    pub blur: Option<f64>,
    /// When a person last opened it, in Unix seconds.
    pub opened: Option<i64>,
    /// A person said that it isn't one to clean up.
    pub kept: bool,
}

/// What a person says about a photo, in place of what the file does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Own {
    pub taken: Option<String>,
    pub place: Option<(f64, f64)>,
}

/// Something learned about a photo, and who said it.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// `thing`, `colour`, `caption`, `text`, `person` or `place`.
    pub kind: String,
    pub value: String,
    /// A model's id, or empty for Yaad itself.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Album {
    pub id: i64,
    pub name: String,
    /// A smart album is a search that is always up to date.
    pub query: Option<String>,
    /// The group it is in, or empty.
    pub group: String,
    pub photos: HashSet<i64>,
}

pub struct Library {
    db: Connection,
}

/// Each step brings the file from the version before it to the next.
const STEPS: [&str; 7] = ["
CREATE TABLE photos (
  id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, size INTEGER NOT NULL,
  modified INTEGER NOT NULL, taken TEXT NOT NULL, width INTEGER NOT NULL,
  height INTEGER NOT NULL, lat REAL, lon REAL, camera TEXT NOT NULL,
  exposure TEXT NOT NULL, added INTEGER NOT NULL, favourite INTEGER NOT NULL DEFAULT 0,
  trashed INTEGER, missing INTEGER NOT NULL DEFAULT 0, hash INTEGER,
  sharpness REAL NOT NULL DEFAULT 0);
CREATE TABLE albums (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE, query TEXT,
  grp TEXT NOT NULL DEFAULT '');
CREATE TABLE groups (name TEXT PRIMARY KEY);
CREATE TABLE album_photos (
  album INTEGER NOT NULL REFERENCES albums ON DELETE CASCADE,
  photo INTEGER NOT NULL REFERENCES photos ON DELETE CASCADE,
  PRIMARY KEY (album, photo)) WITHOUT ROWID;
CREATE TABLE labels (
  photo INTEGER NOT NULL REFERENCES photos ON DELETE CASCADE,
  source TEXT NOT NULL, kind TEXT NOT NULL, value TEXT NOT NULL);
CREATE INDEX labels_photo ON labels (photo, source);
CREATE TABLE seen (
  photo INTEGER NOT NULL REFERENCES photos ON DELETE CASCADE,
  source TEXT NOT NULL, PRIMARY KEY (photo, source)) WITHOUT ROWID;
", "
CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
CREATE TABLE faces (
  id INTEGER PRIMARY KEY, photo INTEGER NOT NULL REFERENCES photos ON DELETE CASCADE,
  source TEXT NOT NULL, x REAL NOT NULL, y REAL NOT NULL, width REAL NOT NULL,
  height REAL NOT NULL, sure REAL NOT NULL, numbers BLOB NOT NULL,
  person INTEGER REFERENCES people ON DELETE SET NULL,
  guess INTEGER NOT NULL DEFAULT 0, grp INTEGER);
CREATE INDEX faces_photo ON faces (photo);
CREATE INDEX faces_person ON faces (person);
CREATE TABLE apart (
  face INTEGER NOT NULL REFERENCES faces ON DELETE CASCADE,
  person INTEGER NOT NULL REFERENCES people ON DELETE CASCADE,
  sure INTEGER NOT NULL, PRIMARY KEY (face, person)) WITHOUT ROWID;
CREATE INDEX apart_person ON apart (person);
CREATE TABLE asks (
  grp INTEGER PRIMARY KEY, person INTEGER NOT NULL REFERENCES people ON DELETE CASCADE,
  likeness REAL NOT NULL);
", "
CREATE TABLE meanings (
  photo INTEGER NOT NULL REFERENCES photos ON DELETE CASCADE,
  source TEXT NOT NULL, numbers BLOB NOT NULL, PRIMARY KEY (source, photo)) WITHOUT ROWID;
CREATE INDEX meanings_photo ON meanings (photo);
CREATE TABLE phrases (
  words TEXT NOT NULL, source TEXT NOT NULL, numbers BLOB NOT NULL,
  PRIMARY KEY (source, words)) WITHOUT ROWID;
", "
ALTER TABLE photos ADD COLUMN length REAL;
", "
ALTER TABLE photos ADD COLUMN spot TEXT;
ALTER TABLE photos ADD COLUMN own_taken TEXT;
ALTER TABLE photos ADD COLUMN own_lat REAL;
ALTER TABLE photos ADD COLUMN own_lon REAL;
", "
ALTER TABLE people ADD COLUMN birthday TEXT;
", "
ALTER TABLE photos ADD COLUMN blur REAL;
ALTER TABLE photos ADD COLUMN opened INTEGER;
ALTER TABLE photos ADD COLUMN kept INTEGER NOT NULL DEFAULT 0;
"];

/// A face in a photo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face {
    pub id: i64,
    pub photo: i64,
    /// Left, top, width and height, as parts of the photo's.
    pub place: [f64; 4],
    pub sure: f64,
    /// Who it is, if somebody said so.
    pub person: Option<i64>,
    /// Which faces it belongs with, if nobody said who it is.
    pub group: Option<i64>,
}

/// A face that was just found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub place: [f64; 4],
    pub sure: f64,
    /// What a network says about it.
    pub numbers: Vec<f32>,
}

/// What is needed to say which faces are of one person.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Likeness {
    pub face: Face,
    /// Somebody said who it is. Otherwise its person is a guess.
    pub said: bool,
    pub numbers: Vec<f32>,
    /// People it isn't.
    pub not: Vec<i64>,
    /// People it was asked about, without an answer.
    pub unsure: Vec<i64>,
}

/// "Is this group also this person?"
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ask {
    pub group: i64,
    pub person: i64,
    pub likeness: f64,
}

impl Library {
    pub fn open(path: &Path) -> Result<Library> {
        Self::ready(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Library> {
        Self::ready(Connection::open_in_memory()?)
    }

    fn ready(mut db: Connection) -> Result<Library> {
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        // To read first and write then fails at once if somebody else has
        // written in between. One that says so from the start waits.
        db.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        // The time to wait doesn't count for this, in a new file.
        let mut left = 200;
        while let Err(e) = db.pragma_update(None, "journal_mode", "WAL") {
            if left == 0 || e.sqlite_error_code() != Some(rusqlite::ErrorCode::DatabaseBusy) {
                return Err(e);
            }
            left -= 1;
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        db.pragma_update(None, "foreign_keys", true)?;
        // What is taken out is written over: see `erase`.
        db.pragma_update(None, "secure_delete", true)?;
        let tx = db.transaction()?;
        let version: usize = tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
        if version > STEPS.len() {
            // Made by a newer Yaad: hands off.
            return Err(Error::InvalidParameterName(
                "this library was made by a newer version of Yaad".into(),
            ));
        }
        for step in &STEPS[version..] {
            tx.execute_batch(step)?;
        }
        tx.pragma_update(None, "user_version", STEPS.len() as i64)?;
        tx.commit()?;
        Ok(Library { db })
    }

    // ---------------------------------------------------------- photos

    /// Path → (size, modified) of what is known and still there.
    pub fn known(&self) -> Result<HashMap<String, (u64, i64)>> {
        self.db
            .prepare("SELECT path, size, modified FROM photos WHERE NOT missing")?
            .query_map([], |r| Ok((r.get(0)?, (r.get::<_, i64>(1)? as u64, r.get(2)?))))?
            .collect()
    }

    /// The files that are there, and how long the videos are.
    pub fn lengths(&self) -> Result<Vec<(String, Option<f64>)>> {
        self.db
            .prepare("SELECT path, length FROM photos WHERE NOT missing ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    }

    /// Add photos, or bring changed ones up to date. A changed picture has to
    /// be looked at again; favourites and albums stay.
    pub fn put(&mut self, photos: &[New]) -> Result<()> {
        let tx = self.db.transaction()?;
        for p in photos {
            let old: Option<(i64, i64, i64)> = tx
                .query_row("SELECT id, size, modified FROM photos WHERE path = ?", [&p.path], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            let changed = old.filter(|o| (o.1, o.2) != (p.size as i64, p.modified));
            if let Some((id, ..)) = changed {
                tx.execute("DELETE FROM labels WHERE photo = ?", [id])?;
                tx.execute("DELETE FROM seen WHERE photo = ?", [id])?;
                tx.execute("UPDATE photos SET hash = NULL, spot = NULL, blur = NULL, kept = 0 WHERE id = ?", [id])?;
            }
            tx.execute(
                "INSERT INTO photos (path, size, modified, taken, width, height, lat, lon, camera, exposure, length, added)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, CAST(strftime('%s', 'now') AS INTEGER))
                 ON CONFLICT (path) DO UPDATE SET size = ?2, modified = ?3, taken = ?4, width = ?5,
                 height = ?6, lat = ?7, lon = ?8, camera = ?9, exposure = ?10, length = ?11, missing = 0",
                params![
                    p.path, p.size as i64, p.modified, p.taken, p.width, p.height,
                    p.place.map(|x| x.0), p.place.map(|x| x.1), p.camera, p.exposure, p.length
                ],
            )?;
        }
        tx.commit()
    }

    /// What is remembered of every file, gone ones too: path, size, modified.
    pub fn files(&self) -> Result<Vec<(String, u64, i64)>> {
        self.db
            .prepare("SELECT path, size, modified FROM photos ORDER BY id")?
            .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?)))?
            .collect()
    }

    /// These files have a new name or place. All that is known of them stays.
    pub fn moved(&mut self, files: &[(String, String)]) -> Result<()> {
        let tx = self.db.transaction()?;
        for (from, to) in files {
            tx.execute("UPDATE OR IGNORE photos SET path = ?2, missing = 0 WHERE path = ?1", [from, to])?;
        }
        tx.commit()
    }

    /// Hide photos whose files are gone. They are kept in the library, so a
    /// file that comes back is still a favourite.
    pub fn gone(&mut self, paths: &[String]) -> Result<()> {
        let tx = self.db.transaction()?;
        for p in paths {
            tx.execute("UPDATE photos SET missing = 1 WHERE path = ?", [p])?;
        }
        tx.commit()
    }

    /// Forget these photos, as if they had never been here.
    pub fn erase(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.db.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM photos WHERE id = ?", [id])?;
        }
        alone(&tx)?;
        tx.commit()?;
        // The file beside the library still has what was written before.
        self.db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
    }

    /// Every photo that is there, Trash included, newest first.
    pub fn photos(&self) -> Result<Vec<Photo>> {
        let mut labels: HashMap<i64, Vec<Label>> = HashMap::new();
        let mut s = self.db.prepare("SELECT photo, kind, value, source FROM labels ORDER BY rowid")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let l = Label { kind: r.get(1)?, value: r.get(2)?, source: r.get(3)? };
            labels.entry(r.get(0)?).or_default().push(l);
        }
        let mut s = self.db.prepare(
            "SELECT DISTINCT photo, name FROM faces JOIN people ON people.id = person ORDER BY photo, x",
        )?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let l = Label { kind: "person".into(), value: r.get(1)?, source: String::new() };
            labels.entry(r.get(0)?).or_default().push(l);
        }
        self.db
            .prepare(
                "SELECT id, path, size, modified, coalesce(own_taken, taken) AS day, width, height,
                 coalesce(own_lat, lat), coalesce(own_lon, lon), camera, exposure,
                 favourite, trashed, hash, sharpness, added, length, spot, blur, opened, kept FROM photos WHERE NOT missing
                 ORDER BY day DESC, id DESC",
            )?
            .query_map([], |r| {
                let id = r.get(0)?;
                let (lat, lon): (Option<f64>, Option<f64>) = (r.get(7)?, r.get(8)?);
                Ok(Photo {
                    id,
                    file: New {
                        path: r.get(1)?,
                        size: r.get::<_, i64>(2)? as u64,
                        modified: r.get(3)?,
                        taken: r.get(4)?,
                        width: r.get(5)?,
                        height: r.get(6)?,
                        place: lat.zip(lon),
                        camera: r.get(9)?,
                        exposure: r.get(10)?,
                        length: r.get(16)?,
                    },
                    added: r.get(15)?,
                    favourite: r.get(11)?,
                    trashed: r.get(12)?,
                    hash: r.get::<_, Option<i64>>(13)?.map(|h| h as u64),
                    sharpness: r.get(14)?,
                    labels: labels.remove(&id).unwrap_or_default(),
                    spot: r.get::<_, Option<String>>(17)?.unwrap_or_default(),
                    blur: r.get(18)?,
                    opened: r.get(19)?,
                    kept: r.get(20)?,
                })
            })?
            .collect()
    }

    pub fn set_favourite(&mut self, ids: &[i64], on: bool) -> Result<()> {
        let tx = self.db.transaction()?;
        for id in ids {
            tx.execute("UPDATE photos SET favourite = ? WHERE id = ?", params![on, id])?;
        }
        tx.commit()
    }

    /// Put photos in Yaad's Trash (with the time), or take them out.
    pub fn set_trashed(&mut self, ids: &[i64], when: Option<i64>) -> Result<()> {
        let tx = self.db.transaction()?;
        for id in ids {
            tx.execute("UPDATE photos SET trashed = ? WHERE id = ?", params![when, id])?;
        }
        tx.commit()
    }

    // ---------------------------------------------------------- places

    /// Photos that say where they are from, but not what it's called.
    pub fn unnamed(&self) -> Result<Vec<(i64, (f64, f64))>> {
        self.db
            .prepare(
                "SELECT id, coalesce(own_lat, lat), coalesce(own_lon, lon) FROM photos
                 WHERE spot IS NULL AND coalesce(own_lat, lat) IS NOT NULL AND coalesce(own_lon, lon) IS NOT NULL",
            )?
            .query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?
            .collect()
    }

    /// The names of their places. An empty one says that there is none.
    pub fn set_spots(&mut self, spots: &[(i64, String)]) -> Result<()> {
        let tx = self.db.transaction()?;
        for (id, spot) in spots {
            tx.execute("UPDATE photos SET spot = ? WHERE id = ?", params![spot, id])?;
        }
        tx.commit()
    }

    /// What people have said about the day and the place of these.
    pub fn own(&self, ids: &[i64]) -> Result<Vec<(i64, Own)>> {
        let mut s = self.db.prepare("SELECT own_taken, own_lat, own_lon FROM photos WHERE id = ?")?;
        ids.iter()
            .map(|id| {
                s.query_row([id], |r| {
                    let (lat, lon): (Option<f64>, Option<f64>) = (r.get(1)?, r.get(2)?);
                    Ok((*id, Own { taken: r.get(0)?, place: lat.zip(lon) }))
                })
            })
            .collect()
    }

    /// All that people have said about days and places.
    pub fn all_own(&self) -> Result<HashMap<i64, Own>> {
        self.db
            .prepare("SELECT id, own_taken, own_lat, own_lon FROM photos WHERE own_taken IS NOT NULL OR own_lat IS NOT NULL")?
            .query_map([], |r| {
                let (lat, lon): (Option<f64>, Option<f64>) = (r.get(2)?, r.get(3)?);
                Ok((r.get(0)?, Own { taken: r.get(1)?, place: lat.zip(lon) }))
            })?
            .collect()
    }

    /// Say it. The files don't change.
    pub fn set_own(&mut self, all: &[(i64, Own)]) -> Result<()> {
        let tx = self.db.transaction()?;
        for (id, own) in all {
            tx.execute(
                "UPDATE photos SET own_taken = ?2, own_lat = ?3, own_lon = ?4, spot = NULL WHERE id = ?1",
                params![id, own.taken, own.place.map(|p| p.0), own.place.map(|p| p.1)],
            )?;
        }
        tx.commit()
    }

    // ---------------------------------------------------------- albums

    pub fn albums(&self) -> Result<Vec<Album>> {
        let mut all: Vec<Album> = self
            .db
            .prepare("SELECT id, name, query, grp FROM albums ORDER BY id")?
            .query_map([], |r| {
                Ok(Album { id: r.get(0)?, name: r.get(1)?, query: r.get(2)?, group: r.get(3)?, photos: HashSet::new() })
            })?
            .collect::<Result<_>>()?;
        for a in &mut all {
            a.photos = self
                .db
                .prepare_cached("SELECT photo FROM album_photos WHERE album = ?")?
                .query_map([a.id], |r| r.get(0))?
                .collect::<Result<_>>()?;
        }
        Ok(all)
    }

    /// The new album's id, or that of the one that already has the name.
    pub fn add_album(&mut self, name: &str, query: Option<&str>) -> Result<i64> {
        self.db.execute("INSERT OR IGNORE INTO albums (name, query) VALUES (?, ?)", params![name, query])?;
        self.db.query_row("SELECT id FROM albums WHERE name = ?", [name], |r| r.get(0))
    }

    /// Give an album another name or group. The name has to be free.
    pub fn edit_album(&mut self, album: i64, name: &str, group: &str) -> Result<()> {
        self.db
            .execute("UPDATE albums SET name = ?, grp = ? WHERE id = ?", params![name, group, album])
            .map(drop)
    }

    /// The groups albums can be in, in the order they were made.
    pub fn groups(&self) -> Result<Vec<String>> {
        self.db.prepare("SELECT name FROM groups ORDER BY rowid")?.query_map([], |r| r.get(0))?.collect()
    }

    pub fn add_group(&mut self, name: &str) -> Result<()> {
        self.db.execute("INSERT OR IGNORE INTO groups (name) VALUES (?)", [name]).map(drop)
    }

    /// Give a group another name, which has to be free. Its albums stay in it.
    pub fn rename_group(&mut self, old: &str, new: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("UPDATE groups SET name = ? WHERE name = ?", [new, old])?;
        tx.execute("UPDATE albums SET grp = ? WHERE grp = ?", [new, old])?;
        tx.commit()
    }

    /// Forget a group. Its albums stay, in no group.
    pub fn remove_group(&mut self, name: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("UPDATE albums SET grp = '' WHERE grp = ?", [name])?;
        tx.execute("DELETE FROM groups WHERE name = ?", [name])?;
        tx.commit()
    }

    /// Forget an album. Its photos stay in the library.
    pub fn remove_album(&mut self, album: i64) -> Result<()> {
        self.db.execute("DELETE FROM albums WHERE id = ?", [album]).map(drop)
    }

    pub fn album_put(&mut self, album: i64, ids: &[i64], inside: bool) -> Result<()> {
        let tx = self.db.transaction()?;
        for id in ids {
            tx.execute(
                if inside {
                    "INSERT OR IGNORE INTO album_photos (album, photo) VALUES (?, ?)"
                } else {
                    "DELETE FROM album_photos WHERE album = ? AND photo = ?"
                },
                [album, *id],
            )?;
        }
        tx.commit()
    }

    // ---------------------------------------------------------- learned

    /// For work that can be done again: don't wait for the disk after each
    /// step. A power cut can lose the last few, but breaks nothing.
    pub fn in_a_hurry(&self) -> Result<()> {
        self.db.pragma_update(None, "synchronous", "NORMAL")
    }

    /// Between 0 and 1, or less than 0 for a photo that doesn't tell.
    pub fn set_blur(&mut self, all: &[(i64, f64)]) -> Result<()> {
        let tx = self.db.transaction()?;
        for (id, blur) in all {
            tx.execute("UPDATE photos SET blur = ? WHERE id = ?", params![blur, id])?;
        }
        tx.commit()
    }

    pub fn set_opened(&self, id: i64, when: i64) -> Result<()> {
        self.db.execute("UPDATE photos SET opened = ? WHERE id = ?", [when, id]).map(drop)
    }

    pub fn set_kept(&mut self, ids: &[i64], kept: bool) -> Result<()> {
        let tx = self.db.transaction()?;
        for id in ids {
            tx.execute("UPDATE photos SET kept = ? WHERE id = ?", params![kept, id])?;
        }
        tx.commit()
    }

    /// How a photo looks (`tidy`): kept apart from what models say.
    pub fn set_look(&mut self, id: i64, hash: u64, sharpness: f64, colours: &[&str]) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "UPDATE photos SET hash = ?, sharpness = ? WHERE id = ?",
            params![hash as i64, sharpness, id],
        )?;
        tx.execute("DELETE FROM labels WHERE photo = ? AND source = ''", [id])?;
        for c in colours {
            tx.execute(
                "INSERT INTO labels (photo, source, kind, value) VALUES (?, '', 'colour', ?)",
                params![id, c],
            )?;
        }
        tx.commit()
    }

    /// What a model said about a photo, in place of what it said before.
    pub fn learn(&mut self, id: i64, source: &str, said: &[(&str, &str)]) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM labels WHERE photo = ? AND source = ?", params![id, source])?;
        for (kind, value) in said {
            tx.execute(
                "INSERT INTO labels (photo, source, kind, value) VALUES (?, ?, ?, ?)",
                params![id, source, kind, value],
            )?;
        }
        tx.execute("INSERT OR IGNORE INTO seen (photo, source) VALUES (?, ?)", params![id, source])?;
        tx.commit()
    }

    /// Photos a model has not looked at yet, newest first: the number, the
    /// file, when it changed, and the shape (width / height).
    pub fn unseen(&self, source: &str) -> Result<Vec<(i64, String, i64, f64)>> {
        self.db
            .prepare(
                "SELECT id, path, modified, max(width, 1) * 1.0 / max(height, 1) FROM photos WHERE NOT missing AND trashed IS NULL
                 AND id NOT IN (SELECT photo FROM seen WHERE source = ?) ORDER BY taken DESC",
            )?
            .query_map([source], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect()
    }

    // --------------------------------------------------------- meaning

    /// What a network says that a photo is about.
    pub fn set_meaning(&mut self, photo: i64, source: &str, numbers: &[u8]) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("INSERT OR REPLACE INTO meanings (photo, source, numbers) VALUES (?, ?, ?)", params![photo, source, numbers])?;
        tx.execute("INSERT OR IGNORE INTO seen (photo, source) VALUES (?, ?)", params![photo, source])?;
        tx.commit()
    }

    /// What one network said of one photo.
    pub fn meaning(&self, photo: i64, source: &str) -> Result<Option<Vec<u8>>> {
        self.db.query_row("SELECT numbers FROM meanings WHERE photo = ? AND source = ?", params![photo, source], |r| r.get(0)).optional()
    }

    /// Goes through what one network said of all photos, without keeping it.
    pub fn meanings(&self, source: &str, mut each: impl FnMut(i64, &[u8])) -> Result<()> {
        let mut s = self.db.prepare("SELECT photo, numbers FROM meanings WHERE source = ?")?;
        let mut rows = s.query([source])?;
        while let Some(r) = rows.next()? {
            each(r.get(0)?, r.get_ref(1)?.as_blob()?);
        }
        Ok(())
    }

    /// The same for words that are used again and again, those of an album.
    pub fn phrase(&self, source: &str, words: &str) -> Result<Option<Vec<f32>>> {
        let blob = |r: &rusqlite::Row| Ok(floats(&r.get::<_, Vec<u8>>(0)?));
        self.db.query_row("SELECT numbers FROM phrases WHERE source = ? AND words = ?", [source, words], blob).optional()
    }

    /// Keeps these, and no others.
    pub fn set_phrases(&mut self, source: &str, all: &[(&str, &[f32])]) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM phrases", [])?;
        for (words, numbers) in all {
            tx.execute("INSERT OR REPLACE INTO phrases (words, source, numbers) VALUES (?, ?, ?)", params![words, source, bytes(numbers)])?;
        }
        tx.commit()
    }

    // ---------------------------------------------------------- people

    /// The faces in a photo, in place of those that were known. One in the
    /// same place keeps its name, whichever network found it.
    pub fn set_faces(&mut self, photo: i64, source: &str, found: &[Found]) -> Result<()> {
        let tx = self.db.transaction()?;
        let old = read_faces(&tx, "WHERE photo = ?", [photo])?;
        let mut kept = HashSet::new();
        for f in found {
            let blob = bytes(&f.numbers);
            let same = old
                .iter()
                .filter(|o| !kept.contains(&o.id))
                .map(|o| (o.id, shared(&o.place, &f.place)))
                .filter(|o| o.1 > 0.4)
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let [x, y, w, h] = f.place;
            if let Some((id, _)) = same {
                kept.insert(id);
                tx.execute(
                    "UPDATE faces SET source = ?, x = ?, y = ?, width = ?, height = ?, sure = ?, numbers = ?, grp = NULL WHERE id = ?",
                    params![source, x, y, w, h, f.sure, blob, id],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO faces (photo, source, x, y, width, height, sure, numbers) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    params![photo, source, x, y, w, h, f.sure, blob],
                )?;
            }
        }
        // Those without a place are what somebody said, not what was found.
        for o in old.iter().filter(|o| !kept.contains(&o.id) && o.place[2] > 0.0) {
            tx.execute("DELETE FROM faces WHERE id = ?", [o.id])?;
        }
        tx.execute("INSERT OR IGNORE INTO seen (photo, source) VALUES (?, ?)", params![photo, source])?;
        tx.commit()
    }

    /// Every face in the photos that are there and not in Trash.
    pub fn faces(&self) -> Result<Vec<Face>> {
        read_faces(&self.db, "WHERE photo IN (SELECT id FROM photos WHERE NOT missing AND trashed IS NULL)", [])
    }

    /// Everybody who has a name: number and name, in the order of the names.
    pub fn people(&self) -> Result<Vec<(i64, String)>> {
        self.db.prepare("SELECT id, name FROM people ORDER BY name")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
    }

    /// The birthdays that are known, as `1990-12-23`.
    pub fn birthdays(&self) -> Result<Vec<(i64, String)>> {
        self.db.prepare("SELECT id, birthday FROM people WHERE birthday IS NOT NULL")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
    }

    pub fn set_birthday(&mut self, person: i64, day: Option<&str>) -> Result<()> {
        self.db.execute("UPDATE people SET birthday = ? WHERE id = ?", params![day, person]).map(drop)
    }

    /// All that one network knows of the faces, to put them in groups.
    pub fn likeness(&self, source: &str) -> Result<Vec<Likeness>> {
        let mut apart: HashMap<i64, [Vec<i64>; 2]> = HashMap::new();
        let mut s = self.db.prepare("SELECT face, person, sure FROM apart")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            apart.entry(r.get(0)?).or_default()[usize::from(r.get::<_, bool>(2)?)].push(r.get(1)?);
        }
        let mut numbers: HashMap<i64, (Vec<f32>, bool)> = self
            .db
            .prepare("SELECT id, numbers, person IS NOT NULL AND NOT guess FROM faces WHERE source = ?")?
            .query_map([source], |r| Ok((r.get(0)?, (floats(&r.get::<_, Vec<u8>>(1)?), r.get(2)?))))?
            .collect::<Result<_>>()?;
        let all = self.faces()?.into_iter().filter_map(|face| {
            let (numbers, said) = numbers.remove(&face.id)?;
            let [unsure, not] = apart.remove(&face.id).unwrap_or_default();
            Some(Likeness { face, said, numbers, not, unsure })
        });
        Ok(all.collect())
    }

    /// Take back who joined a person by [`Library::set_groups`]. What
    /// somebody said stays.
    pub fn doubt(&mut self) -> Result<()> {
        self.db.execute("UPDATE faces SET person = NULL, guess = 0 WHERE guess", []).map(drop)
    }

    /// Which faces belong together (`None`: not worth showing), who joined a
    /// person, and what to ask about it.
    pub fn set_groups(&mut self, groups: &[(i64, Option<i64>)], joined: &[(i64, i64)], asks: &[Ask]) -> Result<()> {
        let tx = self.db.transaction()?;
        for (face, group) in groups {
            tx.execute("UPDATE faces SET grp = ? WHERE id = ? AND person IS NULL AND grp IS NOT ?1", params![group, face])?;
        }
        for (face, person) in joined {
            // Somebody may have named it meanwhile.
            tx.execute(
                "UPDATE faces SET person = ?1, guess = 1, grp = NULL WHERE id = ?2 AND person IS NULL
                 AND EXISTS (SELECT 1 FROM people WHERE id = ?1)
                 AND NOT EXISTS (SELECT 1 FROM apart WHERE face = ?2 AND person = ?1 AND sure)",
                [person, face],
            )?;
        }
        tx.execute("DELETE FROM asks", [])?;
        for a in asks {
            tx.execute(
                "INSERT OR IGNORE INTO asks (grp, person, likeness)
                 SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM people WHERE id = ?2) AND EXISTS (SELECT 1 FROM faces WHERE grp = ?1)",
                params![a.group, a.person, a.likeness],
            )?;
        }
        tx.commit()
    }

    /// The questions, the likeliest first.
    pub fn asks(&self) -> Result<Vec<Ask>> {
        self.db
            .prepare("SELECT grp, person, likeness FROM asks ORDER BY likeness DESC, grp")?
            .query_map([], |r| Ok(Ask { group: r.get(0)?, person: r.get(1)?, likeness: r.get(2)? }))?
            .collect()
    }

    /// These faces are of the person with this name, who may be new. Gives
    /// the person's number.
    pub fn name(&mut self, faces: &[i64], name: &str) -> Result<i64> {
        let tx = self.db.transaction()?;
        tx.execute("INSERT OR IGNORE INTO people (name) VALUES (?)", [name])?;
        let person = tx.query_row("SELECT id FROM people WHERE name = ?", [name], |r| r.get(0))?;
        for f in faces {
            tx.execute("DELETE FROM asks WHERE grp = (SELECT grp FROM faces WHERE id = ?)", [f])?;
            tx.execute("UPDATE faces SET person = ?, guess = 0, grp = NULL WHERE id = ?", [person, *f])?;
            tx.execute("DELETE FROM apart WHERE face = ? AND person = ?", [*f, person])?;
        }
        alone(&tx)?;
        tx.commit()?;
        Ok(person)
    }

    /// This person is in the photo, though no face was found. Gives the
    /// number of a face without a place.
    pub fn tag(&mut self, photo: i64, name: &str) -> Result<i64> {
        self.db.execute(
            "INSERT INTO faces (photo, source, x, y, width, height, sure, numbers) VALUES (?, '', 0, 0, 0, 0, 0, x'')",
            [photo],
        )?;
        let face = self.db.last_insert_rowid();
        self.name(&[face], name)?;
        Ok(face)
    }

    /// These faces are of nobody with a name, and surely not of `person`.
    /// When it isn't `sure`, only the question isn't asked again.
    pub fn not(&mut self, faces: &[i64], person: i64, sure: bool) -> Result<()> {
        let tx = self.db.transaction()?;
        for f in faces {
            tx.execute("DELETE FROM asks WHERE grp = (SELECT grp FROM faces WHERE id = ?)", [f])?;
            if sure {
                tx.execute("UPDATE faces SET person = NULL WHERE id = ? AND person = ?", [*f, person])?;
                tx.execute("DELETE FROM faces WHERE id = ? AND source = ''", [f])?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO apart (face, person, sure) SELECT id, ?2, ?3 FROM faces WHERE id = ?1",
                params![f, person, sure],
            )?;
        }
        alone(&tx)?;
        tx.commit()
    }

    /// Take back what `name` or `not` said about faces.
    pub fn put_back(&mut self, faces: &[Face], person: i64) -> Result<()> {
        let tx = self.db.transaction()?;
        for f in faces {
            tx.execute("DELETE FROM apart WHERE face = ? AND person = ?", [f.id, person])?;
            tx.execute(
                "UPDATE faces SET person = (SELECT id FROM people WHERE id = ?), guess = 0, grp = ? WHERE id = ?",
                params![f.person, f.group, f.id],
            )?;
        }
        alone(&tx)?;
        tx.commit()
    }

    /// Another name for a person. The name has to be free.
    pub fn rename(&mut self, person: i64, name: &str) -> Result<()> {
        self.db.execute("UPDATE people SET name = ? WHERE id = ?", params![name, person]).map(drop)
    }

    /// Forget every face, and all names.
    pub fn forget_faces(&mut self) -> Result<()> {
        // Written over, not only marked as free. People expect that here.
        self.db.pragma_update(None, "secure_delete", true)?;
        self.db.execute_batch("BEGIN; DELETE FROM asks; DELETE FROM apart; DELETE FROM faces; DELETE FROM people; COMMIT")?;
        self.db.pragma_update(None, "wal_checkpoint", "TRUNCATE").or(Ok(()))
    }

    /// Forget what one model said, or what all of them did.
    pub fn forget(&mut self, source: Option<&str>) -> Result<()> {
        let tx = self.db.transaction()?;
        for table in ["labels", "meanings", "phrases", "seen"] {
            match source {
                Some(s) => tx.execute(&format!("DELETE FROM {table} WHERE source = ?"), [s])?,
                None => tx.execute(&format!("DELETE FROM {table} WHERE source != ''"), [])?,
            };
        }
        tx.commit()
    }
}

fn bytes(numbers: &[f32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

/// A person without a face is nobody.
fn alone(tx: &rusqlite::Transaction) -> Result<()> {
    tx.execute("DELETE FROM people WHERE id NOT IN (SELECT person FROM faces WHERE person IS NOT NULL)", []).map(drop)
}

fn read_faces(db: &Connection, which: &str, with: impl rusqlite::Params) -> Result<Vec<Face>> {
    db.prepare(&format!("SELECT id, photo, x, y, width, height, sure, person, grp FROM faces {which} ORDER BY id"))?
        .query_map(with, |r| {
            Ok(Face {
                id: r.get(0)?,
                photo: r.get(1)?,
                place: [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
                sure: r.get(6)?,
                person: r.get(7)?,
                group: r.get(8)?,
            })
        })?
        .collect()
}

/// How much of two places is the same, 0 to 1.
fn shared(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    let side = |i: usize| ((a[i] + a[i + 2]).min(b[i] + b[i + 2]) - a[i].max(b[i])).max(0.0);
    let both = side(0) * side(1);
    both / (a[2] * a[3] + b[2] * b[3] - both)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(path: &str, taken: &str) -> New {
        New { path: path.into(), size: 10, modified: 1, taken: taken.into(), width: 3, height: 2, ..Default::default() }
    }
    fn two() -> Library {
        let mut l = Library::in_memory().unwrap();
        l.put(&[new("/a", "2026-01-01 00:00:00"), new("/b", "2026-02-01 00:00:00")]).unwrap();
        l
    }

    #[test]
    fn newest_first_and_no_doubles() {
        let mut l = two();
        l.put(&[new("/a", "2026-01-01 00:00:00")]).unwrap();
        let p = l.photos().unwrap();
        assert_eq!(p.iter().map(|p| p.file.path.as_str()).collect::<Vec<_>>(), ["/b", "/a"]);
    }

    #[test]
    fn a_file_that_comes_back_is_still_a_favourite() {
        let mut l = two();
        l.set_favourite(&[1], true).unwrap();
        l.gone(&["/a".into()]).unwrap();
        // Renamed while gone: still the favourite.
        l.moved(&[("/a".into(), "/z".into())]).unwrap();
        assert!(l.photos().unwrap().iter().any(|p| p.file.path == "/z" && p.favourite && p.id == 1));
        l.moved(&[("/z".into(), "/a".into())]).unwrap();
        l.gone(&["/a".into()]).unwrap();
        assert_eq!(l.photos().unwrap().len(), 1);
        assert!(!l.known().unwrap().contains_key("/a"));
        l.put(&[new("/a", "2026-01-01 00:00:00")]).unwrap();
        let p = l.photos().unwrap().remove(1);
        assert!(p.favourite && p.added > 1_700_000_000);
    }

    #[test]
    fn what_a_person_says_about_day_and_place_stays() {
        let mut l = two();
        let a = New { place: Some((45.4, -75.7)), ..new("/a", "2026-01-01 00:00:00") };
        l.put(std::slice::from_ref(&a)).unwrap();
        assert_eq!(l.unnamed().unwrap(), [(1, (45.4, -75.7))]);
        l.set_spots(&[(1, "Ottawa".into())]).unwrap();
        assert!(l.unnamed().unwrap().is_empty());
        let before = l.own(&[1]).unwrap();
        l.set_own(&[(1, Own { taken: Some("2027-05-01 10:00:00".into()), place: Some((28.6, 77.2)) })]).unwrap();
        // The file changes, and says what it always did.
        l.put(&[New { modified: 2, ..a }]).unwrap();
        let p = l.photos().unwrap().remove(0);
        assert_eq!((p.id, p.file.taken.as_str(), p.file.place, p.spot.as_str()), (1, "2027-05-01 10:00:00", Some((28.6, 77.2)), ""));
        l.set_own(&before).unwrap();
        let p = l.photos().unwrap().remove(1);
        assert_eq!((p.file.taken.as_str(), p.file.place), ("2026-01-01 00:00:00", Some((45.4, -75.7))));
    }

    #[test]
    fn nothing_is_left_of_an_erased_photo() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("l.db");
        let mut l = Library::open(&db).unwrap();
        l.put(&[new("/private-name.jpg", "2026-01-01 10:00:00"), new("/b.jpg", "2026-01-02 10:00:00")]).unwrap();
        let id = l.photos().unwrap().iter().find(|p| p.file.path == "/private-name.jpg").unwrap().id;
        l.learn(id, "m", &[("text", "a secret word")]).unwrap();
        l.tag(id, "Somebody Else").unwrap();
        l.erase(&[id]).unwrap();
        assert_eq!(l.files().unwrap().len(), 1);
        for f in std::fs::read_dir(dir.path()).unwrap() {
            let bytes = std::fs::read(f.unwrap().path()).unwrap();
            for word in [&b"private-name"[..], b"secret word", b"Somebody Else"] {
                assert!(!bytes.windows(word.len()).any(|w| w == word));
            }
        }
    }

    #[test]
    fn remembers_what_to_clean_up() {
        let mut l = Library::open(Path::new(":memory:")).unwrap();
        l.put(&[New { path: "/a.jpg".into(), size: 1, ..New::default() }]).unwrap();
        let id = l.photos().unwrap()[0].id;
        l.set_blur(&[(id, 0.5)]).unwrap();
        l.set_kept(&[id], true).unwrap();
        l.set_opened(id, 7).unwrap();
        let p = &l.photos().unwrap()[0];
        assert_eq!((p.blur, p.kept, p.opened), (Some(0.5), true, Some(7)));
        // Somebody has changed the picture.
        l.put(&[New { path: "/a.jpg".into(), size: 2, ..New::default() }]).unwrap();
        let p = &l.photos().unwrap()[0];
        assert_eq!((p.blur, p.kept, p.opened), (None, false, Some(7)));
    }

    #[test]
    fn a_changed_photo_is_looked_at_again() {
        let mut l = two();
        l.moved(&[("/a".into(), "/new/a".into())]).unwrap();
        assert_eq!(l.photos().unwrap().remove(1).file.path, "/new/a");
        l.moved(&[("/new/a".into(), "/a".into())]).unwrap();
        l.set_look(1, u64::MAX, 2.0, &["Blue"]).unwrap();
        l.learn(1, "m", &[("thing", "Dog")]).unwrap();
        assert_eq!(l.unseen("m").unwrap().len(), 1);
        let p = l.photos().unwrap().remove(1);
        assert_eq!((p.hash, p.labels.len()), (Some(u64::MAX), 2));
        l.put(&[New { size: 11, ..new("/a", "2026-01-01 00:00:00") }]).unwrap();
        assert_eq!(l.unseen("m").unwrap().len(), 2);
        let p = l.photos().unwrap().remove(1);
        assert_eq!((p.hash, p.labels.len()), (None, 0));
    }

    #[test]
    fn forgetting_models_keeps_the_rest() {
        let mut l = two();
        l.set_look(1, 1, 2.0, &["Blue"]).unwrap();
        l.learn(1, "m", &[("thing", "Dog")]).unwrap();
        l.learn(1, "n", &[("thing", "Cat")]).unwrap();
        l.forget(Some("m")).unwrap();
        assert_eq!(l.photos().unwrap()[1].labels.len(), 2);
        l.forget(None).unwrap();
        assert_eq!(l.photos().unwrap()[1].labels[0].value, "Blue");
        assert_eq!(l.unseen("n").unwrap().len(), 2);
    }

    #[test]
    fn albums() {
        let mut l = two();
        let a = l.add_album("Sea", None).unwrap();
        assert_eq!(l.add_album("Sea", None).unwrap(), a);
        l.album_put(a, &[1, 2, 2], true).unwrap();
        l.album_put(a, &[2], false).unwrap();
        assert_eq!(l.albums().unwrap()[0].photos, HashSet::from([1]));
        l.add_group("Trips").unwrap();
        l.edit_album(a, "Seaside", "Trips").unwrap();
        let b = l.add_album("Hills", None).unwrap();
        assert!(l.edit_album(b, "Seaside", "").is_err(), "two albums can't share a name");
        assert_eq!((l.albums().unwrap()[0].name.as_str(), l.groups().unwrap()), ("Seaside", vec!["Trips".to_owned()]));
        l.add_group("Work").unwrap();
        assert!(l.rename_group("Trips", "Work").is_err(), "two groups can't share a name");
        l.rename_group("Trips", "Travel").unwrap();
        assert_eq!(l.albums().unwrap()[0].group, "Travel");
        assert_eq!(l.groups().unwrap(), ["Travel", "Work"]);
        l.remove_group("Travel").unwrap();
        assert_eq!(l.albums().unwrap()[0].group, "");
        l.remove_album(b).unwrap();
        l.remove_album(a).unwrap();
        assert!(l.albums().unwrap().is_empty());
        assert_eq!(l.photos().unwrap().len(), 2);
    }

    fn found(x: f64, n: f32) -> Found {
        Found { place: [x, 0.1, 0.2, 0.2], sure: 0.9, numbers: vec![n, 0.5] }
    }

    #[test]
    fn people() {
        let mut l = two();
        l.set_faces(1, "a", &[found(0.1, 1.0), found(0.6, 2.0)]).unwrap();
        l.set_faces(2, "a", &[found(0.1, 3.0)]).unwrap();
        assert_eq!(l.unseen("a").unwrap().len(), 0);
        l.set_groups(&[(1, Some(1)), (3, Some(1)), (2, None)], &[], &[]).unwrap();
        let asha = l.name(&[1], "Asha").unwrap();
        let names = |l: &Library| -> Vec<String> {
            l.photos().unwrap().iter().flat_map(|p| &p.labels).filter(|x| x.kind == "person").map(|x| x.value.clone()).collect()
        };
        assert_eq!(names(&l), ["Asha"]);
        // Another face may be Asha too.
        l.set_groups(&[(3, Some(3))], &[], &[Ask { group: 3, person: asha, likeness: 0.4 }]).unwrap();
        assert_eq!(l.asks().unwrap().len(), 1);
        l.not(&[3], asha, true).unwrap();
        assert!(l.asks().unwrap().is_empty());
        assert_eq!(l.likeness("a").unwrap()[2].not, [asha]);
        l.set_groups(&[], &[(3, asha), (2, asha)], &[]).unwrap();
        assert_eq!(names(&l), ["Asha"], "3 was said not to be, 1 and 2 are in one photo");
        assert_eq!(l.faces().unwrap()[1].person, Some(asha));

        // Another network finds the same faces, and one more.
        l.set_faces(1, "b", &[found(0.62, 9.0), found(0.11, 8.0), found(0.35, 7.0)]).unwrap();
        let f = l.faces().unwrap();
        assert_eq!((f.len(), f[0].person, f[1].person, f[3].person), (4, Some(asha), Some(asha), None));
        assert_eq!(l.likeness("b").unwrap()[0].numbers, [8.0, 0.5]);
        assert_eq!(l.likeness("a").unwrap().len(), 1);

        // Undo, and the last face takes the person along.
        let was = l.faces().unwrap();
        l.not(&[1, 2], asha, true).unwrap();
        assert!(l.people().unwrap().is_empty());
        l.name(&[1], "Asha").unwrap();
        l.put_back(&was[1..2], asha).unwrap();
        let asha = l.people().unwrap()[0].0;
        l.set_birthday(asha, Some("1990-12-23")).unwrap();
        l.rename(asha, "Asha K").unwrap();
        assert_eq!(l.birthdays().unwrap(), [(asha, "1990-12-23".into())]);
        l.set_birthday(asha, None).unwrap();
        assert!(l.birthdays().unwrap().is_empty());
        assert_eq!(names(&l), ["Asha K"]);
        l.set_trashed(&[1], Some(1)).unwrap();
        assert_eq!(l.faces().unwrap().len(), 1);
        l.forget_faces().unwrap();
        assert!(l.people().unwrap().is_empty() && l.likeness("b").unwrap().is_empty());
    }

    #[test]
    fn an_older_library_is_brought_up_to_date() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(STEPS[0]).unwrap();
        db.pragma_update(None, "user_version", 1).unwrap();
        db.execute("INSERT INTO albums (name) VALUES ('Sea')", []).unwrap();
        db = Library::ready(db).unwrap().db;
        let l = Library::ready(db).unwrap();
        assert!(l.faces().unwrap().is_empty() && l.albums().unwrap().len() == 1);
    }

    #[test]
    fn a_person_can_be_there_without_a_face() {
        let mut l = Library::in_memory().unwrap();
        l.put(&[New { path: "/1".into(), ..New::default() }]).unwrap();
        let face = l.tag(1, "Asha").unwrap();
        let there = |l: &Library| l.photos().unwrap()[0].labels.iter().any(|x| x.kind == "person" && x.value == "Asha");
        assert!(there(&l) && l.likeness("net").unwrap().is_empty());
        // Looking at the photo again doesn't change what somebody said.
        l.set_faces(1, "net", &[Found { place: [0.1, 0.1, 0.2, 0.2], sure: 0.9, numbers: vec![1.0] }]).unwrap();
        assert!(there(&l) && l.faces().unwrap().len() == 2);
        let asha = l.people().unwrap()[0].0;
        l.not(&[face], asha, true).unwrap();
        assert!(!there(&l) && l.people().unwrap().is_empty() && l.faces().unwrap().len() == 1);
    }

    #[test]
    fn what_photos_are_about_is_kept_by_network() {
        let mut l = two();
        l.set_meaning(1, "a", &[1, 2]).unwrap();
        l.set_meaning(1, "a", &[3, 4]).unwrap();
        l.set_meaning(2, "b", &[5, 6]).unwrap();
        let all = |l: &Library, source: &str| {
            let mut all = Vec::new();
            l.meanings(source, |p, n| all.push((p, n.to_vec()))).unwrap();
            all
        };
        assert_eq!(all(&l, "a"), [(1, vec![3, 4])]);
        assert_eq!(l.unseen("a").unwrap().len(), 1);
        l.set_phrases("a", &[("dog", &[0.5, -1.0])]).unwrap();
        assert_eq!(l.phrase("a", "dog").unwrap(), Some(vec![0.5, -1.0]));
        assert_eq!(l.phrase("b", "dog").unwrap(), None);
        l.forget(Some("a")).unwrap();
        assert!(all(&l, "a").is_empty() && all(&l, "b").len() == 1 && l.phrase("a", "dog").unwrap().is_none());
    }

    /// At the first start several parts of Yaad open it at the same time, and
    /// then they write.
    #[test]
    fn many_at_once() {
        for round in 0..30 {
            let dir = std::env::temp_dir().join(format!("yaad-many-{}-{round}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let all: Vec<_> = (0..4)
                .map(|n| {
                    let db = dir.join("library.db");
                    std::thread::spawn(move || {
                        let mut lib = Library::open(&db).map_err(|e| format!("open: {e}"))?;
                        for i in 0..5 {
                            lib.put(&[new(&format!("/p/{n}-{i}.jpg"), "2026-01-01 00:00:00")]).map_err(|e| format!("put: {e}"))?;
                        }
                        Ok::<_, String>(())
                    })
                })
                .collect();
            for t in all {
                assert_eq!(t.join().unwrap(), Ok(()), "round {round}");
            }
            assert_eq!(Library::open(&dir.join("library.db")).unwrap().known().unwrap().len(), 20);
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }
}
