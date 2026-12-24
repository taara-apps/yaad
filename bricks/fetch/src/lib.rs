//! Downloads one file, and keeps it only if it's exactly the right one. It
//! sends the name of the app and nothing about the person.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

/// A file that is known beforehand, to the last bit.
#[derive(Clone, Copy, Debug)]
pub struct Wanted<'a> {
    pub from: &'a str,
    /// In bytes.
    pub size: u64,
    /// SHA-256, in small letters.
    pub sum: &'a str,
}

/// Why there is no file.
#[derive(Debug, PartialEq)]
pub enum Failed {
    /// `stop` was set.
    Stopped,
    /// For a person to read.
    Because(String),
}

fn because<T>(why: impl Into<String>) -> Result<T, Failed> {
    Err(Failed::Because(why.into()))
}

/// Is the right file there already?
pub fn there(w: &Wanted, at: &Path) -> bool {
    at.metadata().is_ok_and(|m| m.is_file() && m.len() == w.size)
}

/// Downloads a file, unless it's there. Goes on where an earlier download
/// stopped. `tell` hears how many bytes there are. Waits for the network: not
/// for the thread that draws the window.
pub fn fetch(w: &Wanted, to: &Path, stop: &AtomicBool, mut tell: impl FnMut(u64)) -> Result<(), Failed> {
    if there(w, to) {
        tell(w.size);
        return Ok(());
    }
    let disk = |e: std::io::Error| Failed::Because(format!("The file can’t be saved: {e}"));
    std::fs::create_dir_all(to.parent().unwrap_or(Path::new("."))).map_err(disk)?;
    let part = part(to);
    let mut have = part.metadata().map_or(0, |m| m.len());
    if have > w.size {
        have = 0;
    }
    if have < w.size {
        have = more(w, &part, have, stop, &mut tell)?;
    }
    if have != w.size || sum(&part).map_err(disk)? != w.sum {
        let _ = std::fs::remove_file(&part);
        return because("The file that arrived isn’t the right one. Try again later.");
    }
    std::fs::rename(&part, to).map_err(disk)
}

fn part(to: &Path) -> PathBuf {
    let mut name = to.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

/// Adds what is missing after the first `have` bytes. Gives the new size.
fn more(w: &Wanted, part: &Path, have: u64, stop: &AtomicBool, tell: &mut impl FnMut(u64)) -> Result<u64, Failed> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(3 * 3600)))
        .user_agent("Yaad")
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into();
    let mut ask = agent.get(w.from);
    if have > 0 {
        ask = ask.header("Range", format!("bytes={have}-"));
    }
    let answer = ask.call().map_err(|e| {
        Failed::Because(match e {
            ureq::Error::StatusCode(n) => format!("The server gave an answer that Yaad can’t use ({n})."),
            _ => "Check your connection and try again.".to_owned(),
        })
    })?;
    // A server may start from the beginning anyway.
    let mut have = if answer.status() == 206 { have } else { 0 };
    let disk = |e: std::io::Error| Failed::Because(format!("The file can’t be saved: {e}"));
    let mut file = OpenOptions::new().create(true).write(true).truncate(have == 0).append(have > 0).open(part).map_err(disk)?;
    let mut body = answer.into_body().into_reader();
    let mut some = vec![0; 1 << 16];
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(Failed::Stopped);
        }
        let n = match body.read(&mut some) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => return because("The connection was lost. Try again: Yaad goes on where it stopped."),
        };
        have += n as u64;
        if have > w.size {
            break;
        }
        file.write_all(&some[..n]).map_err(disk)?;
        tell(have);
    }
    file.sync_all().map_err(disk)?;
    if have < w.size {
        return because("The connection was lost. Try again: Yaad goes on where it stopped.");
    }
    Ok(have)
}

fn sum(file: &Path) -> std::io::Result<String> {
    let mut sum = Sha256::new();
    std::io::copy(&mut File::open(file)?, &mut sum)?;
    Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers once, and gives back what it was asked.
    fn server(head: &str, body: &'static [u8]) -> (String, std::thread::JoinHandle<String>) {
        let on = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/", on.local_addr().unwrap());
        let head = format!("HTTP/1.1 {head}\r\nConnection: close\r\n\r\n");
        let asked = std::thread::spawn(move || {
            let (mut s, _) = on.accept().unwrap();
            let mut got = Vec::new();
            while !got.ends_with(b"\r\n\r\n") {
                let mut b = [0; 512];
                let n = s.read(&mut b).unwrap();
                got.extend(&b[..n]);
            }
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(body).unwrap();
            String::from_utf8(got).unwrap().to_lowercase()
        });
        (at, asked)
    }

    const SUM: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn keeps_only_the_right_file() {
        let d = tempfile::tempdir().unwrap();
        let (to, go) = (d.path().join("nets/a"), AtomicBool::new(false));
        let get = |from: &str| fetch(&Wanted { from, size: 5, sum: SUM }, &to, &go, |_| ());

        // The connection breaks, and the next time it goes on.
        let (at, asked) = server("200 OK\r\nContent-Length: 5", b"he");
        assert!(matches!(get(&at), Err(Failed::Because(_))) && !to.exists());
        assert!(!asked.join().unwrap().contains("range"));
        let (at, asked) = server("206 Partial Content\r\nContent-Length: 3", b"llo");
        get(&at).unwrap();
        assert!(asked.join().unwrap().contains("range: bytes=2-"));
        assert_eq!(std::fs::read(&to).unwrap(), b"hello");
        // It's there: nobody is asked.
        get("http://127.0.0.1:1/").unwrap();

        std::fs::remove_file(&to).unwrap();
        let (at, _) = server("200 OK\r\nContent-Length: 5", b"hallo");
        assert!(get(&at).is_err() && !to.exists() && !part(&to).exists());
        let (at, _) = server("200 OK\r\nContent-Length: 9", b"hello you");
        assert!(get(&at).is_err() && !to.exists());
        let (at, _) = server("404 Not Found\r\nContent-Length: 0", b"");
        assert!(get(&at).is_err());
        go.store(true, Ordering::Relaxed);
        let (at, _) = server("200 OK\r\nContent-Length: 5", b"hello");
        assert_eq!(get(&at), Err(Failed::Stopped));
    }
}
