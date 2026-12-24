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
const STEPS: [&str; 1] = ["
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
"];

impl Library {
    pub fn open(path: &Path) -> Result<Library> {
        Self::ready(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Library> {
        Self::ready(Connection::open_in_memory()?)
    }

    fn ready(mut db: Connection) -> Result<Library> {
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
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
                tx.execute("UPDATE photos SET hash = NULL WHERE id = ?", [id])?;
            }
            tx.execute(
                "INSERT INTO photos (path, size, modified, taken, width, height, lat, lon, camera, exposure, added)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, CAST(strftime('%s', 'now') AS INTEGER))
                 ON CONFLICT (path) DO UPDATE SET size = ?2, modified = ?3, taken = ?4, width = ?5,
                 height = ?6, lat = ?7, lon = ?8, camera = ?9, exposure = ?10, missing = 0",
                params![
                    p.path, p.size as i64, p.modified, p.taken, p.width, p.height,
                    p.place.map(|x| x.0), p.place.map(|x| x.1), p.camera, p.exposure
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

    /// Every photo that is there, Trash included, newest first.
    pub fn photos(&self) -> Result<Vec<Photo>> {
        let mut labels: HashMap<i64, Vec<Label>> = HashMap::new();
        let mut s = self.db.prepare("SELECT photo, kind, value, source FROM labels ORDER BY rowid")?;
        let mut rows = s.query([])?;
        while let Some(r) = rows.next()? {
            let l = Label { kind: r.get(1)?, value: r.get(2)?, source: r.get(3)? };
            labels.entry(r.get(0)?).or_default().push(l);
        }
        self.db
            .prepare(
                "SELECT id, path, size, modified, taken, width, height, lat, lon, camera, exposure,
                 favourite, trashed, hash, sharpness, added FROM photos WHERE NOT missing
                 ORDER BY taken DESC, id DESC",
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
                    },
                    added: r.get(15)?,
                    favourite: r.get(11)?,
                    trashed: r.get(12)?,
                    hash: r.get::<_, Option<i64>>(13)?.map(|h| h as u64),
                    sharpness: r.get(14)?,
                    labels: labels.remove(&id).unwrap_or_default(),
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

    /// Forget what one model said, or what all of them did.
    pub fn forget(&mut self, source: Option<&str>) -> Result<()> {
        let tx = self.db.transaction()?;
        for table in ["labels", "seen"] {
            match source {
                Some(s) => tx.execute(&format!("DELETE FROM {table} WHERE source = ?"), [s])?,
                None => tx.execute(&format!("DELETE FROM {table} WHERE source != ''"), [])?,
            };
        }
        tx.commit()
    }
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
}
