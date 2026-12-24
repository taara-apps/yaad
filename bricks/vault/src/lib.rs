//! A folder with files that only a password opens. The format is age
//! (age-encryption.org), so the files can be read without Yaad too.
//!
//! The folder has a key, and the password locks only the key. Putting a file
//! in needs no password; looking at one does. For each file there are two:
//! `NAME.age` is the file itself, and `NAME.about.age` is a line about it and
//! a small picture.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::iter::once;
use std::path::{Path, PathBuf};

use age::secrecy::{ExposeSecret, SecretString};
use age::{Decryptor, Encryptor, pq, scrypt};

const KEY: &str = "key.age";
const PUBLIC: &str = "key.pub";
const HELP: &str = "Read me.txt";
/// 2 to this power: how much work one try of a password is. It takes 128 MB of
/// memory and some tenths of a second.
const WORK: u8 = 17;

const HELP_TEXT: &str = "This folder has the photos of the locked album in Yaad. They are encrypted.

Keep all files in this folder together, and make a backup of it.
Without the password nobody can open the photos, and nobody can reset it.

You can open them without Yaad. Install \"age\" 1.3 or newer from https://age-encryption.org
Then, in this folder:

    age -d key.age > key.txt          (asks for the password)
    age -d -i key.txt NAME.age > photo
    age -d -i key.txt NAME.about.age  (the first line has the photo's name)

Delete key.txt after that: it opens everything.
";

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    /// It isn't the password.
    Wrong,
    Because(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Wrong => write!(f, "That is not the password"),
            Error::Because(e) => write!(f, "{e}"),
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        Error::Because(e.to_string())
    }
}

fn because(e: impl std::fmt::Display) -> Error {
    Error::Because(e.to_string())
}

/// The folder, shut: files can go in.
#[derive(Clone)]
pub struct Vault {
    dir: PathBuf,
    public: pq::Recipient,
}

/// Open: files can be looked at.
pub struct Open {
    pub vault: Vault,
    key: pq::Identity,
}

/// A file that is inside.
#[derive(Clone, Debug, PartialEq)]
pub struct Inside {
    pub name: String,
    /// What was said about it: one line.
    pub about: String,
}

impl Vault {
    /// The one in this folder, if there is one.
    pub fn at(dir: &Path) -> Option<Vault> {
        let public = fs::read_to_string(dir.join(PUBLIC)).ok()?.trim().parse().ok()?;
        dir.join(KEY).is_file().then(|| Vault { dir: dir.to_owned(), public })
    }

    /// A new one. The folder must not have one yet.
    pub fn create(dir: &Path, password: &str) -> Result<Open> {
        if dir.join(KEY).exists() {
            return Err(because("There is a locked album already"));
        }
        fs::create_dir_all(dir)?;
        let key = pq::Identity::generate();
        let vault = Vault { dir: dir.to_owned(), public: key.to_public() };
        write(&dir.join(HELP), HELP_TEXT.as_bytes())?;
        write(&dir.join(PUBLIC), format!("{}\n", vault.public).as_bytes())?;
        let open = Open { vault, key };
        // It counts as one from here on.
        open.set_password(password)?;
        Ok(open)
    }

    pub fn open(&self, password: &str) -> Result<Open> {
        let mut lock = scrypt::Identity::new(SecretString::from(password.to_owned()));
        lock.set_max_work_factor(22);
        let file = Decryptor::new(BufReader::new(File::open(self.dir.join(KEY))?)).map_err(because)?;
        let mut text = String::new();
        let read = file.decrypt(once(&lock as &dyn age::Identity));
        read.map_err(|e| match e {
            age::DecryptError::DecryptionFailed | age::DecryptError::NoMatchingKeys => Error::Wrong,
            e => because(e),
        })?
        .read_to_string(&mut text)?;
        let line = text.lines().find(|l| l.starts_with("AGE-SECRET-KEY-")).ok_or_else(|| because("The key is damaged"))?;
        let key: pq::Identity = line.trim().parse().map_err(because)?;
        // Somebody may have put a key of their own beside it.
        if key.to_public().to_string() != self.public.to_string() {
            return Err(because("key.pub doesn’t belong to key.age"));
        }
        Ok(Open { vault: self.clone(), key })
    }

    /// Puts a copy of the file in, and reads it again to be sure. The file
    /// itself stays where it is. `about` is one line; it may hold secrets.
    pub fn put(&self, file: &Path, about: &str, picture: &[u8]) -> Result<String> {
        if about.contains('\n') {
            return Err(because("it has more than one line"));
        }
        let mut some = [0; 12];
        File::open("/dev/urandom")?.read_exact(&mut some)?;
        let name: String = some.iter().map(|b| format!("{b:02x}")).collect();
        // For the length of this function the file has a second key: without
        // the password there is no other way to see that it can be opened.
        let check = pq::Identity::generate();
        let main = self.path(&name);
        let work = || {
            self.lock(&mut BufReader::new(File::open(file)?), &main, Some(&check.to_public()))?;
            let mut again = unlock(&main, &check)?;
            if !same(&mut again, &mut BufReader::new(File::open(file)?))? {
                return Err(because("The copy is not the same as the file"));
            }
            let mut words = about.as_bytes().chain(&b"\n"[..]).chain(picture);
            // Last: a file without it doesn't show.
            self.lock(&mut words, &self.about(&name), None)?;
            // So that both names are on the disk.
            Ok(File::open(&self.dir)?.sync_all()?)
        };
        work().inspect_err(|_| {
            let _ = fs::remove_file(&main);
            let _ = fs::remove_file(self.about(&name));
        })?;
        Ok(name)
    }

    /// Takes it out for good.
    pub fn remove(&self, name: &str) -> Result<()> {
        // In this order nothing shows that can't be opened.
        fs::remove_file(self.about(name))?;
        Ok(fs::remove_file(self.path(name))?)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.age"))
    }

    fn about(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.about.age"))
    }

    fn lock(&self, from: &mut impl Read, to: &Path, more: Option<&pq::Recipient>) -> Result<()> {
        let all = once(&self.public).chain(more).map(|r| r as &dyn age::Recipient);
        let mut out = BufWriter::new(File::create_new(to)?);
        let mut lock = Encryptor::with_recipients(all).map_err(because)?.wrap_output(&mut out)?;
        io::copy(from, &mut lock)?;
        lock.finish()?;
        out.flush()?;
        Ok(out.get_ref().sync_all()?)
    }
}

impl Open {
    /// Everything that is inside. What can't be read is only counted.
    pub fn all(&self) -> Result<(Vec<Inside>, usize)> {
        let (mut all, mut bad) = (Vec::new(), 0);
        for f in fs::read_dir(&self.vault.dir)? {
            let file = f?.file_name();
            let Some(name) = file.to_str().and_then(|f| f.strip_suffix(".about.age")) else { continue };
            match self.about(name) {
                Ok(i) => all.push(i),
                Err(_) => bad += 1,
            }
        }
        all.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok((all, bad))
    }

    fn about(&self, name: &str) -> Result<Inside> {
        let mut about = String::new();
        // The picture behind the line stays where it is.
        BufReader::new(unlock(&self.vault.about(name), &self.key)?).read_line(&mut about)?;
        match about.pop() {
            Some('\n') => Ok(Inside { name: name.into(), about }),
            _ => Err(because("It is damaged")),
        }
    }

    /// The small picture of a file.
    pub fn picture(&self, name: &str) -> Result<Vec<u8>> {
        let mut file = BufReader::new(unlock(&self.vault.about(name), &self.key)?);
        file.skip_until(b'\n')?;
        let mut picture = Vec::new();
        file.read_to_end(&mut picture)?;
        Ok(picture)
    }

    /// Writes the file as it was to a place where nothing is yet.
    pub fn copy(&self, name: &str, to: &Path) -> Result<()> {
        let mut from = unlock(&self.vault.path(name), &self.key)?;
        let mut out = File::create_new(to)?;
        io::copy(&mut from, &mut out).and_then(|_| out.sync_all()).map_err(|e| {
            let _ = fs::remove_file(to);
            e.into()
        })
    }

    /// The files stay as they are: only the key gets another lock.
    pub fn set_password(&self, password: &str) -> Result<()> {
        let mut lock = scrypt::Recipient::new(SecretString::from(password.to_owned()));
        lock.set_work_factor(WORK);
        let mut bytes = Vec::new();
        let mut out = Encryptor::with_recipients(once(&lock as &dyn age::Recipient)).map_err(because)?.wrap_output(&mut bytes)?;
        writeln!(out, "# public key: {}\n{}", self.vault.public, self.key.to_string().expose_secret())?;
        out.finish()?;
        write(&self.vault.dir.join(KEY), &bytes)
    }
}

fn unlock(file: &Path, key: &pq::Identity) -> Result<impl Read + use<>> {
    let file = Decryptor::new_buffered(BufReader::new(File::open(file)?)).map_err(because)?;
    file.decrypt(once(key as &dyn age::Identity)).map_err(because)
}

/// The old file stays until the new one is whole.
fn write(to: &Path, bytes: &[u8]) -> Result<()> {
    let part = to.with_added_extension("part");
    let mut f = File::create(&part)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(&part, to)?;
    Ok(())
}

fn same(a: &mut impl Read, b: &mut impl Read) -> Result<bool> {
    let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let (n, m) = (fill(a, &mut x)?, fill(b, &mut y)?);
        if n != m || x[..n] != y[..n] {
            return Ok(false);
        }
        if n < x.len() {
            return Ok(true);
        }
    }
}

fn fill(f: &mut impl Read, to: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < to.len() {
        match f.read(&mut to[n..])? {
            0 => break,
            more => n += more,
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_password_opens_it() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Locked");
        assert!(Vault::at(&home).is_none());
        let photo = dir.path().join("a.jpg");
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&photo, &bytes).unwrap();
        drop(Vault::create(&home, "1234").unwrap());
        assert!(Vault::create(&home, "other").is_err(), "a key is never replaced");

        // Shut, and a photo goes in.
        let v = Vault::at(&home).unwrap();
        let name = v.put(&photo, "{\"file\":\"secret name.jpg\"}", b"small\npicture").unwrap();
        assert!(v.put(&photo, "two\nlines", b"").is_err());
        assert_eq!(fs::read(&photo).unwrap(), bytes);
        for f in fs::read_dir(&home).unwrap() {
            let f = f.unwrap();
            let inside = fs::read(f.path()).unwrap();
            let has = |p: &[u8]| inside.windows(p.len()).any(|w| w == p);
            assert!(!has(b"secret name") && !has(b"small\npic") && !has(&bytes[..40]), "{:?}", f.path());
        }

        assert!(matches!(v.open("4321"), Err(Error::Wrong)));
        let open = v.open("1234").unwrap();
        let (all, bad) = open.all().unwrap();
        assert_eq!((all.len(), bad), (1, 0));
        assert_eq!(all[0], Inside { name: name.clone(), about: "{\"file\":\"secret name.jpg\"}".into() });
        assert_eq!(open.picture(&name).unwrap(), b"small\npicture");
        let out = dir.path().join("out.jpg");
        open.copy(&name, &out).unwrap();
        assert_eq!(fs::read(&out).unwrap(), bytes);
        assert!(open.copy(&name, &out).is_err(), "a file is never replaced");

        open.set_password("a longer one").unwrap();
        assert!(matches!(v.open("1234"), Err(Error::Wrong)));
        let open = v.open("a longer one").unwrap();

        // Somebody changes a byte.
        let file = v.path(&name);
        let mut b = fs::read(&file).unwrap();
        let last = b.len() - 100;
        b[last] ^= 1;
        fs::write(&file, b).unwrap();
        let out = dir.path().join("again.jpg");
        assert!(open.copy(&name, &out).is_err() && !out.exists());
        v.remove(&name).unwrap();
        assert_eq!(open.all().unwrap().0.len(), 0);
    }
}
