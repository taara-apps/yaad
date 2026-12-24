//! Pieces of the street map of OpenStreetMap. This one uses the internet: it
//! asks for the pieces it is told to, and keeps them, so that the same piece
//! is not asked for again soon.
//!
//! The map is © OpenStreetMap contributors, and has to say so.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const FROM: &str = "https://tile.openstreetmap.org";
pub const CREDIT: &str = "© OpenStreetMap contributors";
/// The server asks to know which program it is.
const NAME: &str = concat!("Yaad/", env!("CARGO_PKG_VERSION"), " (+https://github.com/taara-apps/yaad)");
/// How long a piece is good for. The server asks for a week or more.
const GOOD: Duration = Duration::from_secs(30 * 24 * 3600);

/// The map has 2^zoom pieces from west to east, and as many from the north.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Piece {
    pub zoom: u8,
    pub x: u32,
    pub y: u32,
}

/// No piece shows more than this.
pub const MOST: u8 = 19;

impl Piece {
    fn file(&self, cache: &Path) -> PathBuf {
        cache.join(format!("{}/{}/{}.png", self.zoom, self.x, self.y))
    }
}

/// Those that cover a part of the flat map: left, top, right, bottom, 0 to 1.
pub fn cover(zoom: u8, [left, top, right, bottom]: [f64; 4]) -> Vec<Piece> {
    let many = f64::from(1u32 << zoom.min(MOST));
    let at = |p: f64| (p * many).floor().clamp(0.0, many - 1.0) as u32;
    (at(top)..=at(bottom)).flat_map(|y| (at(left)..=at(right)).map(move |x| Piece { zoom: zoom.min(MOST), x, y })).collect()
}

/// A picture (PNG) of one piece: the kept one, or a new one.
pub fn piece(from: &str, p: Piece, cache: &Path) -> Result<Vec<u8>, String> {
    let file = p.file(cache);
    let kept = std::fs::read(&file).ok().filter(|b| !b.is_empty());
    let age = file.metadata().and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
    if let (Some(b), true) = (&kept, age.is_some_and(|a| a < GOOD)) {
        return Ok(b.clone());
    }
    match ask(&format!("{from}/{}/{}/{}.png", p.zoom, p.x, p.y)) {
        Ok(b) => {
            // Not kept is no harm: it is asked for again.
            let _ = keep(&file, &b);
            Ok(b)
        }
        // An old map is better than none.
        Err(e) => kept.ok_or(e),
    }
}

fn ask(url: &str) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .user_agent(NAME)
        .build()
        .into();
    let mut answer = agent.get(url).call().map_err(|e| e.to_string())?;
    let b = answer.body_mut().with_config().limit(2 << 20).read_to_vec().map_err(|e| e.to_string())?;
    if b.starts_with(b"\x89PNG") { Ok(b) } else { Err("That was no picture.".into()) }
}

fn keep(file: &Path, b: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(file.parent().unwrap_or(file))?;
    let part = file.with_extension(format!("{:?}.part", std::thread::current().id()));
    std::fs::write(&part, b)?;
    std::fs::rename(part, file)
}

/// Throw the oldest pieces away until the rest is no more than `most` bytes.
pub fn tidy(cache: &Path, most: u64) {
    let mut all = Vec::new();
    let mut to_see = vec![cache.to_owned()];
    while let Some(dir) = to_see.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => to_see.push(e.path()),
                Ok(m) => all.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path())),
                Err(_) => {}
            }
        }
    }
    all.sort();
    let mut size: u64 = all.iter().map(|a| a.1).sum();
    for (_, len, path) in all {
        if size <= most {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            size -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn covers_a_part_of_the_map() {
        assert_eq!(cover(0, [0.0, 0.0, 1.0, 1.0]), [Piece { zoom: 0, x: 0, y: 0 }]);
        assert_eq!(cover(2, [0.3, 0.3, 0.55, 0.4]), [Piece { zoom: 2, x: 1, y: 1 }, Piece { zoom: 2, x: 2, y: 1 }]);
        assert_eq!(cover(1, [-1.0, -1.0, 2.0, 2.0]).len(), 4);
    }

    #[test]
    fn asks_once_and_keeps_it() {
        let net = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let from = format!("http://{}", net.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for body in [&b"\x89PNG one"[..], b"<html>no"] {
                let (mut c, _) = net.accept().unwrap();
                let mut b = [0; 4000];
                let n = c.read(&mut b).unwrap();
                asked.push(String::from_utf8_lossy(&b[..n]).into_owned());
                write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                c.write_all(body).unwrap();
            }
            asked
        });
        let dir = tempfile::tempdir().unwrap();
        let p = Piece { zoom: 3, x: 1, y: 2 };
        assert_eq!(piece(&from, p, dir.path()).unwrap(), b"\x89PNG one");
        assert_eq!(piece(&from, p, dir.path()).unwrap(), b"\x89PNG one", "from the disk");
        // An old one is asked for again, and stays if there is no new one.
        let long_ago = SystemTime::now() - GOOD * 2;
        std::fs::File::options().write(true).open(p.file(dir.path())).unwrap().set_modified(long_ago).unwrap();
        assert_eq!(piece(&from, p, dir.path()).unwrap(), b"\x89PNG one");
        let asked = server.join().unwrap();
        assert!(asked[0].starts_with("GET /3/1/2.png ") && asked[0].contains("Yaad/"));
        assert!(piece(&from, Piece { zoom: 3, x: 1, y: 3 }, dir.path()).is_err());
        tidy(dir.path(), 100);
        assert!(p.file(dir.path()).exists());
        tidy(dir.path(), 2);
        assert!(!p.file(dir.path()).exists());
    }
}
