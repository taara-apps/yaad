//! Finds short stories in a library: a trip, a full day, a year, a person,
//! or what happened this week some years ago. It counts and compares; there
//! is no model in it.

use std::collections::{BTreeMap, HashMap, HashSet};

pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Days that somebody wrote a name for, in an album, a folder or a caption.
/// The date alone doesn't say what people celebrate.
const EVENTS: [(&str, &str); 17] = [
    ("diwali", "Diwali"), ("deepavali", "Deepavali"), ("christmas", "Christmas"), ("eid", "Eid"), ("holi", "Holi"),
    ("navratri", "Navratri"), ("hanukkah", "Hanukkah"), ("easter", "Easter"), ("halloween", "Halloween"),
    ("thanksgiving", "Thanksgiving"), ("wedding", "The wedding"), ("graduation", "Graduation"), ("birthday", "A birthday"),
    ("anniversary", "The anniversary"), ("concert", "The concert"), ("festival", "The festival"), ("picnic", "The picnic"),
];

/// Year, month and day.
pub type Date = (i32, u32, u32);

/// What is known of one photo.
#[derive(Clone, Debug, Default)]
pub struct Moment<'a> {
    pub date: Date,
    /// Seconds since midnight.
    pub time: u32,
    /// The town, the region and the country, as far as they are known.
    pub place: Option<[&'a str; 3]>,
    pub at: Option<(f64, f64)>,
    pub people: &'a [String],
    pub favourite: bool,
    pub sharpness: f64,
    /// Captions, albums and folders.
    pub words: Vec<&'a str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Birthday,
    /// The same week in another year.
    Ago,
    Trip,
    Event,
    Day,
    Person,
    Year,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Memory {
    /// Stays the same when photos are added.
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub sub: String,
    /// Numbers of the moments, in the order of time.
    pub photos: Vec<usize>,
}

/// Days since 1 March of the year 0.
fn number((y, m, d): Date) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let (era, m) = (y.div_euclid(400), i64::from(m));
    let of_era = y.rem_euclid(400);
    let of_year = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year
}

/// 1 March of the year 0 was a Wednesday.
fn weekday(date: Date) -> usize {
    (number(date) + 2).rem_euclid(7) as usize
}

fn far(a: (f64, f64), b: (f64, f64)) -> f64 {
    let x = ((b.1 - a.1 + 180.0).rem_euclid(360.0) - 180.0).to_radians() * f64::midpoint(a.0, b.0).to_radians().cos();
    6371.0 * x.hypot((b.0 - a.0).to_radians())
}

fn month((y, m, _): Date) -> String {
    format!("{} {y}", MONTHS[(m as usize - 1).min(11)])
}

fn said((y, m, d): Date) -> String {
    format!("{d} {}", month((y, m, d)))
}

fn number_word(n: i64) -> String {
    let words = ["No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten"];
    words.get(n as usize).map_or_else(|| n.to_string(), |w| (*w).to_owned())
}

/// No more than this in one story: a minute to look at.
const MOST: usize = 20;
/// Fewer are no story.
const LEAST: usize = 5;

/// The best of some, from all parts of the time they cover.
fn best(all: &[Moment], mut of: Vec<usize>) -> Vec<usize> {
    of.sort_by_key(|i| (all[*i].date, all[*i].time, *i));
    if of.len() <= MOST {
        return of;
    }
    let worth = |i: &usize| {
        let m = &all[*i];
        f64::from(u8::from(m.favourite)) * 1e9 + f64::from(u8::from(!m.people.is_empty())) * 1e6 + m.sharpness.min(1e5)
    };
    // As many parts as photos, and the best of each.
    (0..MOST)
        .filter_map(|n| {
            let part = &of[n * of.len() / MOST..(n + 1) * of.len() / MOST];
            part.iter().max_by(|a, b| worth(a).total_cmp(&worth(b))).copied()
        })
        .collect()
}

/// The name that most of these have, if it's most of them.
fn common<'a>(names: impl Iterator<Item = &'a str>, share: f64) -> Option<String> {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    let mut all = 0;
    for n in names {
        all += 1;
        *count.entry(n).or_default() += 1;
    }
    let (name, n) = count.into_iter().max_by_key(|c| c.1)?;
    (!name.is_empty() && n as f64 >= share * all as f64).then(|| name.to_owned())
}

/// The town, or what the towns are in.
fn where_to(all: &[Moment], of: &[usize]) -> Option<String> {
    let known: Vec<&[&str; 3]> = of.iter().filter_map(|i| all[*i].place.as_ref()).collect();
    if known.len() * 2 < of.len() {
        return None;
    }
    (0..3).find_map(|n| common(known.iter().map(|p| p[n]), 0.6))
}

/// Where somebody lives: the place with photos on the most days.
fn home(all: &[Moment]) -> Option<(f64, f64)> {
    let mut days: BTreeMap<&str, (HashSet<Date>, (f64, f64))> = BTreeMap::new();
    for m in all {
        if let (Some(p), Some(at)) = (&m.place, m.at) {
            days.entry(p[0]).or_insert_with(|| (HashSet::new(), at)).0.insert(m.date);
        }
    }
    let total: HashSet<Date> = days.values().flat_map(|d| d.0.iter().copied()).collect();
    let most = days.into_values().max_by_key(|d| d.0.len())?;
    // Somebody who is always somewhere else has no home in the photos.
    (most.0.len() >= 4 && most.0.len() * 5 >= total.len()).then_some(most.1)
}

fn trips(all: &[Moment], days: &BTreeMap<Date, Vec<usize>>) -> Vec<Memory> {
    let home = home(all);
    let away = |of: &[usize]| {
        let there: Vec<bool> = of.iter().filter_map(|i| all[*i].at).map(|at| home.is_none_or(|h| far(h, at) > 80.0)).collect();
        (!there.is_empty()).then(|| there.iter().filter(|t| **t).count() * 2 > there.len())
    };
    let mut runs: Vec<Vec<Date>> = Vec::new();
    let mut open = false;
    for (day, of) in days {
        match away(of) {
            Some(true) => {
                let next = open && runs.last().and_then(|r| r.last()).is_some_and(|l| number(*day) - number(*l) <= 2);
                if next {
                    runs.last_mut().expect("there is one").push(*day);
                } else {
                    runs.push(vec![*day]);
                }
                open = true;
            }
            Some(false) => open = false,
            // Nobody knows where: it goes on.
            None => {}
        }
    }
    runs.iter()
        .filter_map(|r| {
            let (from, to) = (r[0], r[r.len() - 1]);
            let long = number(to) - number(from) + 1;
            // Without a home, a "trip" of months is a life.
            if !(2..=60).contains(&long) {
                return None;
            }
            let of: Vec<usize> = days.range(from..=to).flat_map(|d| d.1.iter().copied()).collect();
            let place = where_to(all, &of)?;
            let title = match long {
                2 | 3 if weekday(from) >= 4 && weekday(to) >= 5 => format!("A weekend in {place}"),
                7 => format!("A week in {place}"),
                14 => format!("Two weeks in {place}"),
                n => format!("{} days in {place}", number_word(n)),
            };
            story(all, Kind::Trip, format!("trip {}", said(from)), title, month(from), of)
        })
        .collect()
}

fn story(all: &[Moment], kind: Kind, id: String, title: String, sub: String, of: Vec<usize>) -> Option<Memory> {
    let photos = best(all, of);
    (photos.len() >= LEAST).then_some(Memory { id, kind, title, sub, photos })
}

/// Everything worth another look on this day: the one for today first, then
/// the newest. `birthdays` are of the people in the photos.
pub fn memories(all: &[Moment], today: Date, birthdays: &[(String, Date)]) -> Vec<Memory> {
    let mut days: BTreeMap<Date, Vec<usize>> = BTreeMap::new();
    for (i, m) in all.iter().enumerate() {
        if (1..=12).contains(&m.date.1) && m.date.2 >= 1 && m.date <= today {
            days.entry(m.date).or_default().push(i);
        }
    }
    let mut out: Vec<Memory> = Vec::new();
    let mut with: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    // Who is in a photo is known without its date.
    for (i, m) in all.iter().enumerate() {
        for p in m.people {
            with.entry(p).or_default().push(i);
        }
    }
    for (name, (_, m, d)) in birthdays {
        // On 28 February for those of the 29th, if there is none.
        let leap = (*m, *d) == (2, 29) && number((today.0, 3, 1)) - number((today.0, 2, 28)) == 1;
        if (today.1, today.2) == (*m, *d) || leap && (today.1, today.2) == (2, 28) {
            let of = with.get(name.as_str()).cloned().unwrap_or_default();
            let sub = format!("Today, {} {}", today.2, MONTHS[today.1 as usize - 1]);
            // A face is enough for this one.
            let photos = best(all, of);
            if !photos.is_empty() {
                out.push(Memory { id: format!("birthday {name}"), kind: Kind::Birthday, title: format!("Happy birthday, {name}"), sub, photos });
            }
        }
    }
    let near = |d: Date, years: i32| (number((today.0 - years, today.1, today.2)) - number(d)).abs() <= 3;
    for years in 1..60 {
        // Only the weeks around it have to be looked at.
        let around = (today.0 - years - 1, 12, 1)..(today.0 - years + 1, 2, 1);
        let part = days.range(around).filter(|d| near(*d.0, years));
        let of: Vec<usize> = part.flat_map(|d| d.1.iter().copied()).collect();
        let ago = if years == 1 { "a year".to_owned() } else { format!("{} years", number_word(i64::from(years)).to_lowercase()) };
        let sub = of.first().map(|i| month(all[*i].date)).unwrap_or_default();
        out.extend(story(all, Kind::Ago, format!("ago {years}"), format!("This week, {ago} ago"), sub, of));
    }

    let trips = trips(all, &days);
    let mut told: HashSet<Date> = trips.iter().flat_map(|t| t.photos.iter().map(|i| all[*i].date)).collect();
    out.extend(trips);

    for (day, of) in days.iter().filter(|d| d.1.len() >= LEAST) {
        let has = |w: &str, m: &Moment| m.words.iter().flat_map(|t| t.split(|c: char| !c.is_alphanumeric())).any(|x| x.eq_ignore_ascii_case(w));
        let event = EVENTS.iter().find(|e| of.iter().filter(|i| has(e.0, &all[**i])).count() * 2 >= of.len());
        let Some((_, name)) = event else { continue };
        let sub = where_to(all, of).map_or_else(|| said(*day), |p| format!("{}, {p}", said(*day)));
        if let Some(m) = story(all, Kind::Event, format!("day {}", said(*day)), (*name).to_owned(), sub, of.clone()) {
            told.insert(*day);
            out.push(m);
        }
    }

    // A day with far more photos than others.
    let mut sizes: Vec<usize> = days.values().map(Vec::len).collect();
    sizes.sort_unstable();
    let full = sizes.get(sizes.len() * 9 / 10).copied().unwrap_or(0).max(12);
    for (day, of) in days.iter().filter(|d| d.1.len() >= full && !told.contains(d.0)) {
        let who = common(of.iter().flat_map(|i| all[*i].people.iter().map(String::as_str)), 0.5);
        let who = who.filter(|w| of.iter().filter(|i| all[**i].people.contains(w)).count() * 2 >= of.len());
        let place = where_to(all, of);
        let title = match (&who, &place) {
            (Some(w), _) => format!("A day with {w}"),
            (None, Some(p)) => format!("A day in {p}"),
            _ => format!("One {} in {}", DAYS[weekday(*day)], MONTHS[day.1 as usize - 1]),
        };
        let sub = place.filter(|_| who.is_some()).map_or_else(|| said(*day), |p| format!("{}, {p}", said(*day)));
        out.extend(story(all, Kind::Day, format!("day {}", said(*day)), title, sub, of.clone()));
    }

    for (name, of) in &mut with {
        of.retain(|i| days.contains_key(&all[*i].date));
        let years: HashSet<i32> = of.iter().map(|i| all[*i].date.0).collect();
        if let (Some(from), Some(to)) = (years.iter().min(), years.iter().max())
            && years.len() >= 3
            && of.len() >= 12
        {
            out.extend(story(all, Kind::Person, format!("person {name}"), format!("{name} over the years"), format!("{from} to {to}"), of.clone()));
        }
    }

    let mut years: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for (day, of) in days.iter().filter(|d| d.0.0 < today.0 || today.1 == 12 && today.2 >= 15) {
        years.entry(day.0).or_default().extend(of);
    }
    for (y, of) in years.into_iter().filter(|y| y.1.len() >= 30) {
        let photos = of.len();
        out.extend(story(all, Kind::Year, format!("year {y}"), format!("The best of {y}"), format!("From {photos} photos"), of));
    }

    // Today's first, then the newest. Another one starts the page each day.
    let last = |m: &Memory| m.photos.last().map(|i| all[*i].date);
    let now = |m: &Memory| !matches!(m.kind, Kind::Birthday | Kind::Ago);
    out.sort_by(|a, b| now(a).cmp(&now(b)).then_with(|| (a.kind as u8).cmp(&(b.kind as u8)).then(last(b).cmp(&last(a))).then_with(|| a.id.cmp(&b.id))));
    if out.first().is_some_and(now) {
        let new = number(today).rem_euclid(out.len() as i64) as usize;
        let first = out.remove(new);
        out[..].sort_by_key(|m| std::cmp::Reverse(last(m)));
        out.insert(0, first);
    }
    // Two with the same photos are one.
    let mut seen: HashMap<Vec<usize>, ()> = HashMap::new();
    out.retain(|m| seen.insert(m.photos.clone(), ()).is_none());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(date: Date, n: u32, town: &str) -> Moment<'static> {
        let (place, at) = match town {
            "Ottawa" => (["Ottawa", "Ontario", "Canada"], (45.4, -75.7)),
            "Banff" => (["Banff", "Alberta", "Canada"], (51.2, -115.6)),
            "Jasper" => (["Jasper", "Alberta", "Canada"], (52.9, -118.1)),
            _ => return Moment { date, time: n * 60, ..Moment::default() },
        };
        Moment { date, time: n * 60, place: Some(place), at: Some(at), ..Moment::default() }
    }

    fn titles(m: &[Memory]) -> Vec<&str> {
        m.iter().map(|m| m.title.as_str()).collect()
    }

    #[test]
    fn knows_the_days() {
        assert_eq!(number((2000, 3, 1)) - number((2000, 2, 28)), 2);
        assert_eq!(number((2100, 3, 1)) - number((2100, 2, 28)), 1);
        assert_eq!(number((2026, 1, 1)) - number((2025, 1, 1)), 365);
        assert_eq!(DAYS[weekday((2026, 12, 24))], "Thursday");
        assert_eq!(DAYS[weekday((1969, 7, 20))], "Sunday");
    }

    #[test]
    fn finds_a_trip_away_from_home() {
        let mut all: Vec<Moment> = (1..=9).map(|d| at((2025, 5, d * 3), 1, "Ottawa")).collect();
        for (d, town) in [(4, "Banff"), (5, "Banff"), (6, "Jasper"), (7, "Jasper")] {
            all.extend((0..3).map(|n| at((2025, 9, d), n, town)));
        }
        let m = memories(&all, (2026, 2, 1), &[]);
        assert_eq!(titles(&m), ["Four days in Alberta"]);
        assert_eq!((m[0].sub.as_str(), m[0].photos.len()), ("September 2025", 12));
        assert!(memories(&all, (2025, 9, 1), &[]).is_empty(), "not from the future");
    }

    #[test]
    fn the_same_week_and_birthdays_come_first() {
        let mut all: Vec<Moment> = (0..6).map(|n| at((2023, 12, 22), n, "")).collect();
        all.extend((0..40).map(|n| at((2024, 5, 4), n, "")));
        let who = ["Kabir".to_owned()];
        all[2].people = &who;
        let m = memories(&all, (2026, 12, 23), &[("Kabir".into(), (1990, 12, 23)), ("Asha".into(), (1990, 12, 23))]);
        assert_eq!(titles(&m), ["Happy birthday, Kabir", "This week, three years ago", "One Saturday in May"]);
        assert_eq!(m[0].sub, "Today, 23 December");
        assert_eq!(m[2].photos.len(), MOST);
        // A day that isn't there each year.
        let m = memories(&all, (2027, 2, 28), &[("Kabir".into(), (2000, 2, 29))]);
        assert_eq!(m[0].kind, Kind::Birthday);
        all[2].date = (0, 0, 0);
        assert_eq!(memories(&all, (2027, 2, 28), &[("Kabir".into(), (2000, 2, 29))])[0].kind, Kind::Birthday);
        assert!(memories(&all, (2028, 2, 28), &[("Kabir".into(), (2000, 2, 29))]).iter().all(|m| m.kind != Kind::Birthday));
    }

    #[test]
    fn a_name_that_somebody_gave_tells_the_day() {
        let mut all: Vec<Moment> = (0..6).map(|n| at((2026, 11, 8), n, "Ottawa")).collect();
        assert!(memories(&all, (2027, 5, 1), &[]).is_empty(), "the date alone says nothing");
        all.iter_mut().for_each(|m| m.words = vec!["Family/Diwali 2026"]);
        let m = memories(&all, (2027, 5, 1), &[]);
        assert_eq!((m[0].title.as_str(), m[0].sub.as_str()), ("Diwali", "8 November 2026, Ottawa"));
    }

    #[test]
    fn the_best_come_from_the_whole_day() {
        let mut all: Vec<Moment> = (0..100).map(|n| at((2025, 5, 4), n, "")).collect();
        all[33].favourite = true;
        let m = memories(&all, (2026, 1, 1), &[]);
        assert!(m[0].photos.contains(&33) && m[0].photos.len() == MOST);
        assert!(m[0].photos[0] < 5 && m[0].photos[MOST - 1] >= 95);
        assert!(memories(&[], (2026, 1, 1), &[]).is_empty());
    }
}
