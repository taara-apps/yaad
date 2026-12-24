//! Asks a list of releases whether there is a newer version. It sends the
//! name of the app and nothing about the person, and it downloads nothing.

use std::time::Duration;

use semver::Version;
use serde::Deserialize;

/// Yaad's releases, newest first.
pub const RELEASES: &str = "https://api.github.com/repos/taara-apps/yaad/releases?per_page=20";
/// Where a release can be read about and downloaded.
pub const PAGE: &str = "https://github.com/taara-apps/yaad/releases";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// The day it came out, as `2026-12-31`.
    pub date: String,
    /// What is new, one line each.
    pub news: Vec<String>,
}

#[derive(Deserialize)]
struct Entry {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    published_at: Option<String>,
    body: Option<String>,
}

/// The newest release after `now`, or none if `now` is the newest. Waits for
/// the network: not for the thread that draws the window.
pub fn newer(from: &str, now: &str) -> Result<Option<Release>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .user_agent("Yaad")
        .tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
        .build()
        .into();
    let text = agent
        .get(from)
        .header("Accept", "application/vnd.github+json")
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(1 << 20).read_to_string())
        .map_err(|e| match e {
            ureq::Error::StatusCode(403 | 429) => "GitHub gets too many questions right now. Try again in an hour.".to_owned(),
            ureq::Error::StatusCode(n) => format!("GitHub gave an answer that Yaad can’t use ({n})."),
            _ => "Check your connection and try again.".to_owned(),
        })?;
    pick(&text, now)
}

fn pick(text: &str, now: &str) -> Result<Option<Release>, String> {
    let bad = |_| "GitHub gave an answer that Yaad can’t read.".to_owned();
    let now = Version::parse(now).map_err(|e| format!("{now} is not a version: {e}"))?;
    let all: Vec<Entry> = serde_json::from_str(text).map_err(bad)?;
    let newest = all
        .into_iter()
        // Whoever has a finished version is not offered an unfinished one.
        .filter(|e| !e.draft && (!e.prerelease || !now.pre.is_empty()))
        .filter_map(|e| Some((Version::parse(e.tag_name.trim_start_matches('v')).ok()?, e)))
        .filter(|(v, _)| *v > now)
        .max_by(|a, b| a.0.cmp(&b.0));
    Ok(newest.map(|(v, e)| Release {
        version: v.to_string(),
        date: e.published_at.unwrap_or_default().chars().take(10).collect(),
        news: lines(&e.body.unwrap_or_default()),
    }))
}

/// The points of a release's text. They are shown as plain words.
fn lines(body: &str) -> Vec<String> {
    body.lines()
        .filter_map(|l| l.trim().strip_prefix("- ").or_else(|| l.trim().strip_prefix("* ")))
        .map(|l| l.trim().chars().take(200).collect())
        .take(8)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    const LIST: &str = r#"[
        {"tag_name": "v0.2.0-alpha.2", "prerelease": true, "published_at": "2027-02-01T10:00:00Z",
         "body": "Hello\n\n- One\r\n* Two\n"},
        {"tag_name": "v0.9.0", "draft": true},
        {"tag_name": "v0.1.0", "published_at": "2027-01-01T10:00:00Z", "body": null},
        {"tag_name": "nightly"}
    ]"#;

    #[test]
    fn the_newest_after_this_one() {
        let new = pick(LIST, "0.1.0-alpha.1").unwrap().unwrap();
        assert_eq!((new.version.as_str(), new.date.as_str()), ("0.2.0-alpha.2", "2027-02-01"));
        assert_eq!(new.news, ["One", "Two"]);
        assert_eq!(pick(LIST, "0.0.9").unwrap().unwrap().version, "0.1.0", "no alpha for a finished version");
        assert_eq!(pick(LIST, "0.1.0").unwrap(), None);
        assert_eq!(pick(LIST, "0.2.0-alpha.2").unwrap(), None);
        assert_eq!(pick("[]", "0.1.0").unwrap(), None);
        assert!(pick("<html>", "0.1.0").is_err());
    }

    /// Answers once, and gives back what it was asked.
    fn server(status: &str, body: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let on = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/", on.local_addr().unwrap());
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
        let asked = std::thread::spawn(move || {
            let (mut s, _) = on.accept().unwrap();
            let mut got = Vec::new();
            while !got.ends_with(b"\r\n\r\n") {
                let mut b = [0; 512];
                let n = s.read(&mut b).unwrap();
                got.extend(&b[..n]);
            }
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(body.as_bytes()).unwrap();
            String::from_utf8(got).unwrap()
        });
        (at, asked)
    }

    #[test]
    fn asks_without_saying_who() {
        let (at, asked) = server("200 OK", LIST);
        assert!(newer(&at, "0.1.0-alpha.1").unwrap().is_some());
        let asked = asked.join().unwrap().to_lowercase();
        assert!(asked.contains("user-agent: yaad\r\n") && !asked.contains("alpha"), "{asked}");
        let (at, asked) = server("403 Forbidden", "");
        assert!(newer(&at, "0.1.0").unwrap_err().contains("hour"));
        asked.join().unwrap();
        assert!(newer("http://127.0.0.1:1/", "0.1.0").unwrap_err().contains("connection"));
    }
}
