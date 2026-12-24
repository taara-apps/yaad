//! Names, tags and places in an XMP file, which other photo apps can read.
//!
//! darktable, digiKam and Lightroom keep their own work in files with the same
//! names. So a file that somebody else has made, or has changed since, is left
//! alone: see [`ours`].

use xmp_writer::{CustomNamespace, Namespace, XmpWriter};

/// What is known about a photo.
#[derive(Clone, Debug, Default, Hash, PartialEq)]
pub struct Labels {
    pub people: Vec<String>,
    pub tags: Vec<String>,
    pub caption: String,
    pub city: String,
    pub country: String,
    /// `2026-07-18 09:30:00`, if a person has said it.
    pub taken: Option<String>,
    /// Latitude and longitude, in millionths, if a person has said it.
    pub place: Option<(i32, i32)>,
}

/// The whole file.
pub fn write(l: &Labels) -> String {
    let own = |name, short, url| Namespace::Custom(Box::new(CustomNamespace::new(name, short, url)));
    let photoshop = || own("Photoshop", "photoshop", "http://ns.adobe.com/photoshop/1.0/");
    let mut w = XmpWriter::new();
    // Many apps know tags only, so the names are tags as well.
    let tags: Vec<String> = l.people.iter().chain(&l.tags).map(|t| clean(t)).collect();
    if !tags.is_empty() {
        w.element("subject", Namespace::DublinCore).unordered_array(tags.iter().map(String::as_str));
    }
    let people: Vec<String> = l.people.iter().map(|t| clean(t)).collect();
    if !people.is_empty() {
        let iptc = own("IPTC Extension", "Iptc4xmpExt", "http://iptc.org/std/Iptc4xmpExt/2008-02-29/");
        w.element("PersonInImage", iptc).unordered_array(people.iter().map(String::as_str));
    }
    let caption = clean(&l.caption);
    if !caption.is_empty() {
        w.description([(None, caption.as_str())]);
    }
    for (name, value) in [("City", &l.city), ("Country", &l.country)] {
        if !value.is_empty() {
            w.element(name, photoshop()).value(clean(value).as_str());
        }
    }
    if let Some(t) = &l.taken {
        w.element("DateCreated", photoshop()).value(t.replacen(' ', "T", 1).as_str());
    }
    if let Some((lat, lon)) = l.place {
        let exif = || own("Exif", "exif", "http://ns.adobe.com/exif/1.0/");
        w.element("GPSLatitude", exif()).value(degrees(lat, 'N', 'S').as_str());
        w.element("GPSLongitude", exif()).value(degrees(lon, 'E', 'W').as_str());
    }
    let text = w.finish(None);
    // A comment: the sum of the rest shows if somebody changes the file later.
    let sum = format!("{SUM}{:016x}{END}", sum(&text));
    text + &sum
}

const SUM: &str = "<!-- Made by Yaad. If you change this file, Yaad leaves it alone. ";
const END: &str = " -->";

/// True for a file from [`write`] that nobody has changed.
pub fn ours(text: &str) -> bool {
    let Some((rest, end)) = text.rsplit_once(SUM) else { return false };
    end.strip_suffix(END).is_some_and(|s| s == format!("{:016x}", sum(rest)))
}

/// FNV-1a: it stays the same in every version.
fn sum(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// XML has no way to write some signs.
fn clean(t: &str) -> String {
    t.chars().filter(|c| !c.is_control() || *c == '\n').collect::<String>().trim().to_owned()
}

/// `51,30.0444N`
fn degrees(millionths: i32, plus: char, minus: char) -> String {
    let (n, side) = (millionths.unsigned_abs(), if millionths < 0 { minus } else { plus });
    let minutes = f64::from(n % 1_000_000) * 60.0 / 1e6;
    format!("{},{minutes:.5}{side}", n / 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_apps_can_read_it() {
        let l = Labels {
            people: vec!["Asha & <Ravi>".into()],
            tags: vec!["beach\u{1}".into(), "समुद्र".into()],
            caption: "Two \"friends\"".into(),
            city: "Agra".into(),
            country: "India".into(),
            taken: Some("2026-07-18 09:30:00".into()),
            place: Some((27_175_000, -78_042_000)),
        };
        let x = write(&l);
        for part in [
            "<rdf:li>Asha &amp; &lt;Ravi&gt;</rdf:li><rdf:li>beach</rdf:li><rdf:li>समुद्र</rdf:li>",
            "<Iptc4xmpExt:PersonInImage>",
            "<photoshop:City>Agra<",
            "<photoshop:DateCreated>2026-07-18T09:30:00<",
            "<exif:GPSLatitude>27,10.50000N<",
            "<exif:GPSLongitude>78,2.52000W<",
        ] {
            assert!(x.contains(part), "{part} in {x}");
        }
    }

    #[test]
    fn knows_the_work_of_others() {
        let x = write(&Labels { tags: vec!["dog".into()], ..Labels::default() });
        assert!(ours(&x));
        assert!(!ours(&x.replace("dog", "cat")));
        assert!(!ours("<x:xmpmeta/>") && !ours(""));
    }
}
