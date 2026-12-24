//! Reads a search in everyday words: "Bruno at the beach in summer" becomes
//! a person, a thing and a time. It knows no files and no database: the
//! caller says which names exist and what is known of each photo.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Person,
    Place,
    Time,
    Thing,
    Colour,
    /// What kind of file it is.
    Type,
    Word,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Person => "Person",
            Kind::Place => "Place",
            Kind::Time => "Time",
            Kind::Thing => "Thing",
            Kind::Colour => "Colour",
            Kind::Type => "Type",
            Kind::Word => "Word",
        }
    }
}

/// One thing Yaad looked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub kind: Kind,
    pub value: String,
    /// Which words of the search it came from.
    words: std::ops::Range<usize>,
}

/// The names this library knows.
#[derive(Clone, Debug, Default)]
pub struct Names {
    pub people: Vec<String>,
    pub places: Vec<String>,
    pub things: Vec<String>,
}

/// What is known of one photo.
#[derive(Clone, Debug, Default)]
pub struct Facts<'a> {
    pub year: i32,
    pub month: u32,
    /// Taken south of the equator, where summer is in January.
    pub south: bool,
    pub people: &'a [String],
    pub places: &'a [String],
    pub things: &'a [String],
    pub colours: &'a [String],
    pub types: &'a [&'a str],
    /// The caption, the text in the photo, and the names of its file and folders.
    pub words: &'a str,
}

const TYPES: [(&str, &[&str]); 3] = [
    ("Live Photos", &["live photos", "live photo", "live"]),
    ("Videos", &["videos", "video", "movies", "movie", "clips", "clip"]),
    ("RAW", &["raw"]),
];

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];
/// Seasons as in the north.
const SEASONS: [(&str, &[&str], [u32; 3]); 4] = [
    ("Winter", &["winter"], [12, 1, 2]),
    ("Spring", &["spring"], [3, 4, 5]),
    ("Summer", &["summer"], [6, 7, 8]),
    ("Autumn", &["autumn", "fall"], [9, 10, 11]),
];
const COLOURS: [&str; 8] = ["Blue", "Red", "Yellow", "Green", "Orange", "Purple", "Pink", "Brown"];
/// Things people ask for, and other words for them.
const THINGS: [(&str, &[&str]); 30] = [
    ("Dog", &["dog", "dogs", "puppy"]),
    ("Cat", &["cat", "cats", "kitten"]),
    ("Beach", &["beach", "seaside", "shore"]),
    ("Sunset", &["sunset", "sunsets", "sunrise"]),
    ("Water", &["water", "lake", "lakes", "sea", "ocean"]),
    ("Snow", &["snow", "snowy"]),
    ("Mountains", &["mountain", "mountains"]),
    ("Forest", &["forest", "tree", "trees", "pine", "pines"]),
    ("Food", &["food", "lunch", "dinner", "meal", "meals"]),
    ("Coffee", &["coffee", "latte"]),
    ("City", &["city", "street"]),
    ("Night", &["night", "dark"]),
    ("Flowers", &["flower", "flowers", "tulip", "tulips", "sunflower", "sunflowers"]),
    ("Stars", &["star", "stars"]),
    ("Receipt", &["receipt", "receipts", "bill", "bills"]),
    ("Fireworks", &["firework", "fireworks"]),
    ("Diwali", &["diwali"]),
    ("Lamps", &["lamp", "lamps", "diya", "diyas"]),
    ("Balloons", &["balloon", "balloons"]),
    ("Desert", &["desert", "dune", "dunes", "sand"]),
    ("Boat", &["boat", "boats"]),
    ("Moon", &["moon"]),
    ("Road", &["road", "roads"]),
    ("Lighthouse", &["lighthouse"]),
    ("Umbrella", &["umbrella"]),
    ("Recipe", &["recipe", "recipes"]),
    ("Screenshot", &["screenshot", "screenshots"]),
    ("Mist", &["mist", "misty", "fog", "foggy"]),
    ("Palace", &["palace"]),
    ("Document", &["document", "documents"]),
];
const SMALL: [&str; 32] = [
    "the", "a", "an", "at", "on", "in", "of", "my", "with", "and", "from", "photo", "photos",
    "picture", "pictures", "something", "show", "me", "find", "for", "by", "to", "last", "this",
    "near", "under", "over", "is", "are", "it", "our", "or",
];

/// Lower-case words. Letters of any script, digits, and dots inside a
/// number ("25.71").
fn split(text: &str) -> Vec<String> {
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let digit = |i: Option<usize>| i.and_then(|i| text.get(i)).is_some_and(|c| c.is_numeric());
    let mut words = vec![String::new()];
    for (i, &c) in text.iter().enumerate() {
        let point = c == '.' && digit(i.checked_sub(1)) && digit(Some(i + 1));
        if c.is_alphanumeric() || is_mark(c) || point {
            words.last_mut().expect("never empty").push(c);
        } else {
            words.push(String::new());
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

/// Vowel signs in Indic scripts aren't letters to Rust, but belong to a word.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036f}' | '\u{0900}'..='\u{0dff}')
}

/// How far apart two words are: letters missing, added, changed or swapped.
fn far(a: &[char], b: &[char]) -> f64 {
    let mut d = vec![vec![0.0f64; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i][j] = if i == 0 || j == 0 {
                (i + j) as f64
            } else {
                let mut best = (d[i - 1][j] + 1.05)
                    .min(d[i][j - 1] + 1.0)
                    .min(d[i - 1][j - 1] + if a[i - 1] == b[j - 1] { 0.0 } else { 1.1 });
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(d[i - 2][j - 2] + 1.0);
                }
                best
            };
        }
    }
    d[a.len()][b.len()]
}

/// The nearest word, if one is near enough. `extra` makes these words come
/// after others that are as near.
fn near<'a>(word: &str, list: impl Iterator<Item = &'a str>, extra: f64) -> Option<(f64, &'a str)> {
    let w: Vec<char> = word.chars().collect();
    let limit = if w.len() < 4 { 1.0 } else if w.len() < 6 { 1.1 } else { 2.2 };
    let mut best: Option<(f64, &str)> = None;
    for v in list {
        let c: Vec<char> = v.chars().collect();
        // People get the first letter of a short word right.
        if c.is_empty() || c.len().abs_diff(w.len()) > 2 || (w.len() < 6 && c[0] != w[0]) {
            continue;
        }
        let x = far(&w, &c);
        if x > limit + 1e-9 {
            continue;
        }
        let x = x + extra;
        if best.is_none_or(|b| x < b.0) {
            best = Some((x, v));
        }
    }
    best
}

/// One of a thing where there were more, or more where there was one:
/// "birds" is not a mistake for "bird".
fn other_number(word: &str) -> String {
    word.strip_suffix('s').map_or_else(|| format!("{word}s"), str::to_owned)
}

/// The words of a text, in lower case.
pub fn words(text: &str) -> Vec<String> {
    split(text)
}

/// Fuzzy search: a word nobody knows becomes the nearest one that is known.
/// "montain" becomes "mountain". `known` holds the words that captions, texts
/// and file names use; `right` may know more words that are no mistakes.
/// Returns the text unchanged when nothing is wrong.
pub fn mend(text: &str, names: &Names, known: &std::collections::HashSet<String>, right: impl Fn(&str) -> bool) -> String {
    let named: Vec<String> =
        [&names.people, &names.places, &names.things].into_iter().flatten().flat_map(|n| split(n)).collect();
    let mut own: Vec<&str> = named.iter().map(String::as_str).collect();
    own.extend(THINGS.iter().flat_map(|t| t.1).chain(SEASONS.iter().flat_map(|s| s.1)).copied());
    own.extend(TYPES.iter().flat_map(|t| t.1).filter(|w| !w.contains(' ')).copied());
    let low: Vec<String> = MONTHS.iter().chain(&COLOURS).map(|w| w.to_lowercase()).collect();
    own.extend(low.iter().map(String::as_str));
    // In order, so that the same search always finds the same.
    let mut said: Vec<&str> = known.iter().map(String::as_str).collect();
    said.sort_unstable();

    let mut out = String::new();
    for part in text.split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        let l = word.to_lowercase();
        let fine = l.chars().count() < 3
            || !l.chars().all(char::is_alphabetic)
            || SMALL.contains(&l.as_str())
            || own.contains(&l.as_str())
            || own.contains(&other_number(&l).as_str())
            || known.contains(&l)
            || right(&l);
        let better = if fine {
            None
        } else {
            let a = near(&l, own.iter().copied(), 0.0);
            let b = near(&l, said.iter().copied(), 0.3);
            let best = match (a, b) {
                (Some(a), Some(b)) => Some(if b.0 < a.0 { b.1 } else { a.1 }),
                (a, b) => a.or(b).map(|x| x.1),
            };
            // Or a word that is still being typed.
            best.or_else(|| own.iter().chain(&said).copied().find(|v| v.starts_with(&l)))
        };
        out.push_str(better.unwrap_or(word));
        out.push_str(&part[word.len()..]);
    }
    out
}

/// Is a name what somebody types, or nearly? For finding an album.
pub fn alike(typed: &str, name: &str) -> bool {
    let (t, n) = (typed.trim().to_lowercase(), name.to_lowercase());
    let has = split(&n);
    n.contains(&t)
        || split(&t).iter().all(|w| {
            has.iter().any(|v| v.starts_with(w.as_str())) || near(w, has.iter().map(String::as_str), 0.0).is_some()
        })
}

/// What a search asks for, in the order it asks.
pub fn read(text: &str, names: &Names) -> Vec<Chip> {
    let words = split(text);
    let mut used = vec![false; words.len()];
    let mut chips: Vec<Chip> = Vec::new();
    let mut take = |kind, value: &str, phrase: &str| {
        let p = split(phrase);
        if p.is_empty() || p.len() > words.len() {
            return;
        }
        let at = (0..=words.len() - p.len())
            .find(|&i| words[i..i + p.len()] == p[..] && !used[i..i + p.len()].contains(&true));
        if let Some(i) = at {
            used[i..i + p.len()].fill(true);
            // "dog dogs" is one thing.
            if !chips.iter().any(|c| c.kind == kind && c.value == value) {
                chips.push(Chip { kind, value: value.into(), words: i..i + p.len() });
            }
        }
    };
    // Longer names first: "Gatineau Park" before "Gatineau".
    for (kind, list) in [
        (Kind::Person, &names.people),
        (Kind::Place, &names.places),
        (Kind::Thing, &names.things),
    ] {
        let mut list: Vec<&String> = list.iter().collect();
        list.sort_by_key(|n| std::cmp::Reverse(n.len()));
        for n in list {
            take(kind, n, n);
            if kind == Kind::Thing {
                take(kind, n, &other_number(&n.to_lowercase()));
            }
        }
    }
    for (name, words) in TYPES {
        words.iter().for_each(|w| take(Kind::Type, name, w));
    }
    for (name, other, _) in SEASONS {
        other.iter().for_each(|w| take(Kind::Time, name, w));
    }
    for m in MONTHS {
        take(Kind::Time, m, m);
    }
    // "2026-08" is a month.
    for pair in words.windows(2) {
        let year = pair[0].len() == 4 && pair[0].parse().is_ok_and(|y: i32| (1900..2100).contains(&y));
        let month = pair[1].parse().ok().filter(|m| (1..=12).contains(m) && pair[1].len() == 2);
        if let (true, Some(m)) = (year, month) {
            let m: usize = m;
            take(Kind::Time, MONTHS[m - 1], &pair[1]);
        }
    }
    for w in &words {
        if w.len() == 4 && w.parse().is_ok_and(|y: i32| (1900..2100).contains(&y)) {
            take(Kind::Time, w, w);
        }
    }
    for (name, other) in THINGS {
        // The library's own spelling, if it has this thing.
        let name = names.things.iter().find(|t| t.eq_ignore_ascii_case(name)).map_or(name, |t| t);
        other.iter().for_each(|w| take(Kind::Thing, name, w));
    }
    for c in COLOURS {
        take(Kind::Colour, c, c);
    }
    // One name is enough, if only one person has it.
    for w in words.iter().filter(|w| w.chars().count() > 1 && !SMALL.contains(&w.as_str())) {
        let mut those = names.people.iter().filter(|n| split(n).contains(w));
        if let (Some(n), None) = (those.next(), those.next()) {
            take(Kind::Person, n, w);
        }
    }
    for (i, w) in words.iter().enumerate() {
        if !used[i] && !SMALL.contains(&w.as_str()) {
            chips.push(Chip { kind: Kind::Word, value: w.clone(), words: i..i + 1 });
        }
    }
    chips.sort_by_key(|c| c.words.start);
    chips
}

/// Is this chip about how a photo looks? A network that knows meanings can
/// find that too, while a date or a person is a fact.
pub fn looks(chip: &Chip) -> bool {
    matches!(chip.kind, Kind::Thing | Kind::Word | Kind::Colour)
}

/// What a photo should look like, in the words of the search: "dog in the
/// snow" of "Bruno's dog in the snow 2025". None if the search is only about
/// facts and colours, or has a number or a code in it, as names of files do.
pub fn scene(text: &str, chips: &[Chip]) -> Option<String> {
    let words = split(text);
    let code = |w: &str| w.contains('_') || w.contains(char::is_alphabetic) && w.contains(|c: char| c.is_ascii_digit());
    if text.split_whitespace().any(code) || !chips.iter().any(|c| looks(c) && c.kind != Kind::Colour) {
        return None;
    }
    let small = |w: &&str| SMALL.contains(w);
    let mut out: Vec<&str> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if chips.iter().any(|c| !looks(c) && c.words.contains(&i)) {
            // "with Asha": without her, "with" has nothing to say.
            while out.last().is_some_and(small) {
                out.pop();
            }
        } else if !(out.is_empty() && small(&w.as_str())) {
            out.push(w);
        }
    }
    while out.last().is_some_and(small) {
        out.pop();
    }
    Some(out.join(" ")).filter(|s| !s.is_empty())
}

/// Does a photo have this?
pub fn matches(chip: &Chip, photo: &Facts) -> bool {
    let has = |list: &[String]| list.iter().any(|x| x.eq_ignore_ascii_case(&chip.value));
    // A caption or a file name can say it too: "March on Washington" is not
    // about the month. But "may" is in too many sentences.
    let said = || match SEASONS.iter().find(|s| s.0 == chip.value) {
        _ if chip.value == "May" => false,
        Some(s) => s.1.iter().any(|w| says(photo.words, w)),
        None => split(&chip.value).iter().all(|w| says(photo.words, w)),
    };
    let fits = match chip.kind {
        Kind::Person => has(photo.people),
        Kind::Place => has(photo.places),
        Kind::Colour => has(photo.colours),
        Kind::Time => {
            if let Some(s) = SEASONS.iter().find(|s| s.0 == chip.value) {
                s.2.contains(&if photo.south { (photo.month + 5) % 12 + 1 } else { photo.month })
            } else if let Some(m) = MONTHS.iter().position(|m| *m == chip.value) {
                photo.month as usize == m + 1
            } else {
                chip.value.parse() == Ok(photo.year)
            }
        }
        Kind::Thing => {
            has(photo.things) || {
                let said = split(photo.words);
                THINGS
                    .iter()
                    .find(|t| t.0.eq_ignore_ascii_case(&chip.value))
                    .is_some_and(|t| t.1.iter().any(|w| said.iter().any(|s| s == w)))
            }
        }
        Kind::Type => photo.types.contains(&chip.value.as_str()),
        Kind::Word => {
            photo.words.to_lowercase().contains(&chip.value) || photo.people.iter().any(|n| split(n).contains(&chip.value))
        }
    };
    fits || said()
}

/// Does somebody or something say so in a whole word? "Car" is in "card", but
/// that is no reason to show it first.
pub fn sure(chip: &Chip, photo: &Facts) -> bool {
    matches(chip, photo)
        && (chip.kind != Kind::Word
            || says(&photo.words.to_lowercase(), &chip.value)
            || photo.people.iter().any(|n| split(n).contains(&chip.value)))
}

/// Is this word there, as a word of its own?
fn says(text: &str, word: &str) -> bool {
    let (t, w) = (text.as_bytes(), word.as_bytes());
    let edge = |b: Option<&u8>| b.is_none_or(|b| !b.is_ascii_alphanumeric() && b.is_ascii());
    !w.is_empty()
        && t.windows(w.len()).enumerate().any(|(i, x)| {
            x.eq_ignore_ascii_case(w) && edge(i.checked_sub(1).and_then(|i| t.get(i))) && edge(t.get(i + w.len()))
        })
}

/// The search without one of its chips, and without a small word that would
/// be left hanging ("Bruno at the").
pub fn without(text: &str, chip: &Chip) -> String {
    let mut words = split(text);
    if chip.words.end <= words.len() {
        words.drain(chip.words.clone());
    }
    while words.last().is_some_and(|w| SMALL.contains(&w.as_str())) {
        words.pop();
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        Names {
            people: vec!["Bruno".into(), "Asha".into()],
            places: vec!["Gatineau".into(), "Gatineau Park".into()],
            things: vec!["Golden Retriever".into(), "beach".into()],
        }
    }
    fn say(q: &str) -> Vec<(Kind, String)> {
        read(q, &names()).into_iter().map(|c| (c.kind, c.value)).collect()
    }

    #[test]
    fn a_name_can_hold_a_month_or_a_colour() {
        let none: &[String] = &[];
        let photo = |month, words| Facts { year: 1963, month, south: false, people: none, places: none, things: none, colours: none, types: &[], words };
        let finds = |q: &str, f: &Facts| read(q, &names()).iter().all(|c| matches(c, f));
        assert!(finds("march on washington", &photo(8, "march-on-washington.jpg")));
        assert!(finds("winter shelves", &photo(7, "Winter_Shelves.jpg")));
        assert!(finds("blue moon", &photo(7, "blue moon.png")));
        assert!(finds("march", &photo(3, "x.jpg")));
        assert!(!finds("march", &photo(8, "marching.jpg")));
        assert!(!finds("may", &photo(8, "you may see")));
    }

    #[test]
    fn one_name_of_a_person_is_enough() {
        let people = ["Asha Rao", "Kabir Rao", "April Jones"].map(String::from).to_vec();
        let names = Names { people, ..Names::default() };
        let say = |q: &str| read(q, &names).into_iter().map(|c| (c.kind, c.value)).collect::<Vec<_>>();
        assert_eq!(say("asha"), [(Kind::Person, "Asha Rao".into())]);
        assert_eq!(say("asha rao"), [(Kind::Person, "Asha Rao".into())]);
        assert_eq!(say("april"), [(Kind::Time, "April".into())]);
        let photo = |n: usize| Facts { people: &names.people[n..=n], ..Facts::default() };
        let rao = read("rao", &names);
        assert!(matches(&rao[0], &photo(0)) && matches(&rao[0], &photo(1)) && !matches(&rao[0], &photo(2)));
    }

    #[test]
    fn reads_a_month_in_numbers() {
        assert_eq!(say("2026-08"), [(Kind::Time, "2026".into()), (Kind::Time, "August".into())]);
    }

    #[test]
    fn reads_everyday_words() {
        assert_eq!(
            say("Bruno at the seaside last summer"),
            [
                (Kind::Person, "Bruno".into()),
                (Kind::Thing, "beach".into()),
                (Kind::Time, "Summer".into())
            ]
        );
        assert_eq!(say("gatineau park 2025"), [
            (Kind::Place, "Gatineau Park".into()),
            (Kind::Time, "2025".into())
        ]);
        assert_eq!(say("golden retriever"), [(Kind::Thing, "Golden Retriever".into())]);
        assert_eq!(say("something yellow"), [(Kind::Colour, "Yellow".into())]);
        assert_eq!(say("receipt 25.71"), [
            (Kind::Thing, "Receipt".into()),
            (Kind::Word, "25.71".into())
        ]);
        assert!(say("  the  ").is_empty());
    }

    #[test]
    fn other_scripts_are_words() {
        assert_eq!(say("दिवाली"), [(Kind::Word, "दिवाली".into())]);
    }

    #[test]
    fn summer_is_in_january_in_the_south() {
        let summer = &read("summer", &names())[0];
        for (month, south, is) in [(7, false, true), (1, true, true), (12, true, true), (7, true, false), (1, false, false)] {
            assert_eq!(matches(summer, &Facts { month, south, ..Default::default() }), is, "{month} {south}");
        }
    }

    #[test]
    fn finds_photos() {
        let q = |s: &str, f: &Facts| {
            let c = read(s, &names());
            !c.is_empty() && c.iter().all(|c| matches(c, f))
        };
        let things = ["Beach".to_owned()];
        let f = Facts { year: 2026, month: 7, things: &things, words: "Kettle Lane 25.71 dog.jpg", ..Default::default() };
        assert!(q("beach in summer", &f));
        assert!(q("july 2026 kettle", &f));
        assert!(q("a dog", &f), "a file name counts");
        assert!(!q("beach in winter", &f));
        assert!(!q("cat", &f));
    }

    #[test]
    fn mends_words() {
        let known = ["kettle".to_owned(), "lane".to_owned()].into();
        let m = |t: &str| mend(t, &names(), &known, |_| false);
        assert_eq!(m("brunno at the beech"), "bruno at the beach");
        assert_eq!(m("montain"), "mountain");
        assert_eq!(m("ketle"), "kettle");
        assert_eq!(m("rec"), "receipt", "still typing");
        for right in ["Bruno at the beach", "kettle 25.71", "zzyzx", "दिवाली", "IMG_2041"] {
            assert_eq!(m(right), right);
        }
        assert!(alike("alberta", "Alberta 2025") && alike("albrta", "Alberta 2025") && alike("", "x"));
        assert!(!alike("diwali", "Alberta 2025"));
    }

    #[test]
    fn finds_a_type_of_file() {
        let c = &read("raw in summer", &names())[0];
        assert_eq!((c.kind, c.value.as_str()), (Kind::Type, "RAW"));
        assert!(matches(c, &Facts { types: &["RAW"], ..Facts::default() }));
        assert!(matches(c, &Facts { words: "raw fish", ..Facts::default() }));
        assert!(!matches(c, &Facts { words: "drawing.jpg", ..Facts::default() }));
        assert_eq!(mend("raw", &names(), &["rain".to_owned()].into(), |_| false), "raw");
    }

    #[test]
    fn drops_a_chip() {
        let t = "Bruno at the beach";
        let c = read(t, &names());
        assert_eq!(without(t, &c[1]), "bruno");
        assert_eq!(without(t, &c[0]), "at the beach");
    }

    #[test]
    fn one_or_many() {
        let names = Names { things: vec!["Bird".into(), "Clouds".into()], ..Names::default() };
        assert_eq!(mend("birds", &names, &Default::default(), |_| false), "birds");
        for (typed, value) in [("birds", "Bird"), ("bird", "Bird"), ("cloud", "Clouds")] {
            let chips = read(typed, &names);
            assert_eq!((chips.len(), chips[0].kind, chips[0].value.as_str()), (1, Kind::Thing, value));
        }
    }

    #[test]
    fn a_scene_is_what_can_be_seen() {
        let of = |t: &str| scene(t, &read(t, &names()));
        let is = |t: &str| of(t).unwrap_or_default();
        assert_eq!(is("Bruno at the beach in summer"), "beach");
        assert_eq!(is("dog with Asha in the snow 2025"), "dog in the snow");
        assert_eq!(is("boat in the mist"), "boat in the mist");
        assert_eq!(is("yellow car"), "yellow car");
        assert_eq!(of("something yellow"), None, "colours are known already");
        assert_eq!(of("Bruno 2025"), None);
        assert_eq!(of("IMG_2034 beach"), None, "that is the name of a file");
    }

    #[test]
    fn videos_are_a_type() {
        let names = Names::default();
        let type_of = |q: &str| read(q, &names).iter().find(|c| c.kind == Kind::Type).map(|c| c.value.clone());
        assert_eq!(["videos at night", "movie", "live photos", "raw"].map(|q| type_of(q).unwrap_or_default()), ["Videos", "Videos", "Live Photos", "RAW"]);
        let chip = &read("videos", &names)[0];
        assert!(matches(chip, &Facts { types: &["Videos"], ..Facts::default() }));
        assert!(!matches(chip, &Facts { types: &["Live Photos"], ..Facts::default() }));
    }
}
