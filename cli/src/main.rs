//! Each brick on its own, from the terminal: no window, no library.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const HELP: &str = "Yaad's bricks, one at a time.

  yaad-brick scan FOLDER            the photos in it: date, size, camera, file
  yaad-brick thumb PHOTO SIZE TO    a small upright JPEG copy
  yaad-brick film VIDEO SIZE TO     a picture out of a video, and how long it is
  yaad-brick develop RAW SIZE TO    a JPEG from what the sensor saw
  yaad-brick look PHOTO             its colours, sharpness and blur, without a model
  yaad-brick layout WIDTH SHAPE…    where photos go; a shape is width / height
  yaad-brick place LAT LON          what a place is called, without the internet
  yaad-brick place NAME             towns with that name, and where they are
  yaad-brick memory FOLDER          the trips and full days in it, seen from its last day
  yaad-brick query WORDS…           how a search is understood
  yaad-brick model check FOLDER     is this a model Yaad can use? (runs nothing)
  yaad-brick model try FOLDER PHOTO what the model says about a photo
  yaad-brick faces YUNET NET LIMIT PHOTO…   who is in them; NET is AuraFace, or SFace
                                    if its file is called so, and LIMIT how
                                    alike two faces must be, 0 to 1
  yaad-brick find SEE READ LIST WORDS PHOTO…   how well photos fit the words, with the
                                    two networks of SigLIP 2 and its tokenizer.model
  yaad-brick objects SEG PHOTO      people, animals and things in it, with RF-DETR Seg
  yaad-brick remove SEG FILL THING PHOTO TO   a copy without them; FILL is MI-GAN
  yaad-brick edit PHOTO TO WHAT=N…  a changed copy: light, contrast, colour, warmth
                                    (-50 to 50), auto=1, turn=1, straighten, ratio
  yaad-brick safe FILE TO           a photo or video that doesn't say where it was taken
  yaad-brick import FROM TO         copies new photos into a folder for each month
  yaad-brick fetch URL SIZE SUM TO  downloads a file whose size and SHA-256 are known
  yaad-brick computer               which models suit this computer
  yaad-brick update                 is there a newer Yaad? (asks github.com)
";

fn main() -> ExitCode {
    // SAFETY: nothing has started yet.
    unsafe { yaad_models::no_reports() };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// For a RAW, the picture that the camera put in it, if it's large enough.
fn make(photo: &str, size: u32) -> Result<yaad_thumb::Pixels, String> {
    let path = Path::new(photo);
    if !yaad_scan::raw::is(path) {
        return yaad_thumb::make(path, size);
    }
    let raw = yaad_scan::raw::look(path, true)?;
    match raw.pictures.iter().find(|p| p.long() >= size && raw.whole(p)) {
        Some(p) => yaad_thumb::inside(path, p.from, p.turn, size),
        None => develop(photo, size),
    }
}

fn develop(photo: &str, size: u32) -> Result<yaad_thumb::Pixels, String> {
    let p = yaad_raw::develop(Path::new(photo), size as usize)?;
    let img = yaad_thumb::Pixels::from_raw(p.width as u32, p.height as u32, p.rgb).ok_or("no picture")?;
    Ok(yaad_thumb::fit(img, size))
}

fn run(args: &[&str]) -> Result<(), String> {
    match args {
        ["scan", folder] => {
            let (found, trouble) = yaad_scan::walk(Path::new(folder));
            for path in found {
                match yaad_scan::read(&path) {
                    Ok(f) => println!("{}\t{}×{}\t{}\t{}", f.taken, f.width, f.height, f.camera, path.display()),
                    Err(e) => eprintln!("{}: {e}", path.display()),
                }
            }
            trouble.map_or(Ok(()), Err)?;
        }
        ["thumb", photo, size, to] => {
            let size = size.parse().ok().filter(|s| *s > 0).ok_or("SIZE is a number of pixels.")?;
            yaad_thumb::save(&make(photo, size)?, Path::new(to))?;
        }
        ["film", video, size, to] => {
            let size = size.parse().ok().filter(|s| *s > 0).ok_or("SIZE is a number of pixels.")?;
            let film = yaad_film::look(Path::new(video), size, Duration::from_secs(12))?;
            let (w, h, rgb) = film.picture;
            yaad_thumb::save(&yaad_thumb::Pixels::from_raw(w, h, rgb).ok_or("no picture")?, Path::new(to))?;
            println!("{}×{}, {} s", film.width, film.height, film.seconds);
        }
        ["develop", photo, size, to] => {
            let size = size.parse().ok().filter(|s| *s > 0).ok_or("SIZE is a number of pixels.")?;
            yaad_thumb::save(&develop(photo, size)?, Path::new(to))?;
        }
        ["look", photo] => {
            let side = yaad_tidy::SIDE as u32;
            let img = make(photo, 512)?;
            let l = yaad_tidy::look(&yaad_thumb::sample(&img, side, side)).ok_or("can't look")?;
            println!("colours\t{}\nsharpness\t{:.0}\nhash\t{:016x}", l.colours.join(", "), l.sharpness, l.hash);
            if let Some(b) = yaad_tidy::blur(&img, img.width() as usize) {
                println!("blur\t{:.0} %", b * 100.0);
            }
        }
        ["layout", width, shapes @ ..] if !shapes.is_empty() => {
            let width = width.parse().map_err(|_| "the width isn't a number")?;
            let photos = shapes
                .iter()
                .map(|s| s.parse().map(|shape| yaad_layout::Photo { shape, large: false }))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| "a shape is a number, such as 1.5")?;
            for b in yaad_layout::wall(&photos, width, 172.0, 4) {
                println!("{} high", b.height);
                for p in b.places {
                    println!("\tphoto {}\t{} × {} at {}, {}", p.item + 1, p.width, p.height, p.x, p.y);
                }
            }
        }
        ["place", lat, lon] if lat.parse::<f64>().is_ok() && lon.parse::<f64>().is_ok() => {
            let at = (lat.parse().unwrap_or(0.0), lon.parse().unwrap_or(0.0));
            match yaad_place::Towns::open().at(at.0, at.1) {
                Some(s) => println!("{}\t{}\t{}", s.name, s.region, s.country),
                None => println!("Nothing is near"),
            }
        }
        ["place", name @ ..] if !name.is_empty() => {
            for (s, at) in yaad_place::Towns::open().find(&name.join(" "), 10) {
                println!("{:.3}\t{:.3}\t{}\t{}\t{}", at.0, at.1, s.name, s.region, s.country);
            }
        }
        ["memory", folder] => {
            let towns = yaad_place::Towns::open();
            let all: Vec<_> = yaad_scan::walk(Path::new(folder)).0.iter().filter_map(|p| yaad_scan::read(p).ok()).collect();
            let spots: Vec<_> = all.iter().map(|f| f.place.and_then(|p| towns.at(p.0, p.1))).collect();
            let moments: Vec<_> = all
                .iter()
                .zip(&spots)
                .map(|(f, spot)| {
                    let n = |r: std::ops::Range<usize>| f.taken.get(r).and_then(|t| t.parse().ok()).unwrap_or(0);
                    yaad_memory::Moment {
                        date: (n(0..4) as i32, n(5..7), n(8..10)),
                        time: n(11..13) * 3600 + n(14..16) * 60 + n(17..19),
                        place: spot.as_ref().map(|s| [s.name.as_ref(), s.region.as_ref(), s.country.as_ref()]),
                        at: f.place,
                        words: vec![folder],
                        ..Default::default()
                    }
                })
                .collect();
            let today = moments.iter().map(|m| m.date).max().unwrap_or((1970, 1, 1));
            for m in yaad_memory::memories(&moments, today, &[]) {
                println!("{}\t{}\t{} photos", m.title, m.sub, m.photos.len());
            }
        }
        ["objects", seg, photo] => {
            for o in objects(seg, &make(photo, 2048)?)? {
                let [x, y, w, h] = o.place.map(|v| v * 100.0);
                println!("{}\t{:.0} % sure\tat {x:.0}, {y:.0}, {w:.0} × {h:.0} %", o.name, o.sure * 100.0);
            }
        }
        ["remove", seg, fill, thing, photo, to] => {
            let mut img = make(photo, u32::MAX)?;
            let (w, h) = (img.width() as usize, img.height() as usize);
            let mut net = yaad_models::Net::open(Path::new(fill), 2)?;
            for o in objects(seg, &img)?.iter().filter(|o| o.name.eq_ignore_ascii_case(thing)) {
                let Some(hole) = o.hole(w, h) else { continue };
                let (picture, mask) = hole.numbers(&img, w);
                hole.fill(&mut img, w, &net.fill((hole.width, hole.height), picture, mask)?);
            }
            std::fs::write(to, dressed(yaad_thumb::jpeg(&img)?, photo)).map_err(|e| e.to_string())?;
        }
        ["edit", photo, to, changes @ ..] => {
            let mut e = yaad_edit::Edit::default();
            for c in changes {
                let (what, n) = c.split_once('=').and_then(|(w, n)| Some((w, n.parse::<f64>().ok()?))).ok_or("a change is like light=20")?;
                match what {
                    "light" => e.light = n,
                    "contrast" => e.contrast = n,
                    "colour" => e.colour = n,
                    "warmth" => e.warmth = n,
                    "auto" => e.auto = n != 0.0,
                    "turn" => e.quarters = n.rem_euclid(4.0) as u8,
                    "straighten" => e.straighten = n,
                    "ratio" => e.ratio = Some(n),
                    _ => return Err(format!("{what} isn't a change")),
                }
            }
            let img = make(photo, u32::MAX)?;
            let new = e.apply(&img, yaad_edit::Balance::of(&yaad_thumb::fit(img.clone(), 512)));
            std::fs::write(to, dressed(yaad_thumb::jpeg(&new)?, photo)).map_err(|e| e.to_string())?;
        }
        ["safe", from, to] => {
            let (from, to) = (Path::new(from), Path::new(to));
            if yaad_scan::film::is(from) {
                yaad_copy::film::without_place(from, to)?;
            } else {
                let bytes = yaad_copy::without_place(from).ok_or("it isn't a JPEG, PNG or WebP that can be taken apart")?;
                std::fs::write(to, bytes).map_err(|e| e.to_string())?;
            }
        }
        ["import", from, to] => {
            let (files, _) = yaad_scan::walk(Path::new(from));
            let mut have = std::collections::HashMap::<_, Vec<_>>::new();
            for f in yaad_scan::walk(Path::new(to)).0 {
                let size = std::fs::metadata(&f).map_or(0, |m| m.len());
                have.entry(size).or_default().push(f);
            }
            let month = |f: &Path| {
                let taken = yaad_scan::read(f).map(|f| f.taken).unwrap_or_default();
                taken.get(..7).map_or("Imported".into(), |m| Path::new(&m[..4]).join(m))
            };
            let r = yaad_import::bring(&files, Path::new(to), have, month, &false.into(), |_| ());
            r.new.iter().for_each(|f| println!("{}", f.display()));
            r.failed.iter().for_each(|(f, why)| eprintln!("{}: {why}", f.display()));
            println!("{} new, {} there already, {} failed", r.new.len(), r.had, r.failed.len());
        }
        ["query", words @ ..] if !words.is_empty() => {
            for c in yaad_query::read(&words.join(" "), &Default::default()) {
                println!("{}\t{}", c.kind.name(), c.value);
            }
        }
        ["update"] => match yaad_update::newer(yaad_update::RELEASES, env!("CARGO_PKG_VERSION"))? {
            Some(r) => println!("{}\t{}\n{}", r.version, r.date, r.news.join("\n")),
            None => println!("{} is the newest version", env!("CARGO_PKG_VERSION")),
        },
        ["computer"] => {
            let c = yaad_choose::Computer::here();
            let level = yaad_choose::Level::of(&c);
            println!("{level:?}, {} threads\n{c:?}", level.threads(&c));
            match yaad_choose::Heat::here() {
                Some(h) => println!("{:.0} °C; hot is {:.0} °C", h.now, h.hot),
                None => println!("It doesn't say how warm it is"),
            }
        }
        ["model", "check", folder] => {
            let p = pack(folder)?;
            println!("{} ({})\ndoes\t{:?}\nprogram\t{}", p.name, p.id, p.does, p.is_program());
        }
        ["fetch", from, size, sum, to] => {
            let w = yaad_fetch::Wanted { from, size: size.parse().map_err(|_| "SIZE is a number of bytes")?, sum };
            let go = std::sync::atomic::AtomicBool::new(false);
            yaad_fetch::fetch(&w, Path::new(to), &go, |_| ()).map_err(|e| match e {
                yaad_fetch::Failed::Stopped => "stopped".to_owned(),
                yaad_fetch::Failed::Because(why) => why,
            })?;
        }
        ["faces", yunet, net, limit, photos @ ..] if !photos.is_empty() => {
            faces(yunet, net, limit.parse().map_err(|_| "LIMIT is a number, such as 0.4")?, photos)?;
        }
        ["find", see, read, list, words, photos @ ..] if !photos.is_empty() => find(see, read, list, words, photos)?,
        ["model", "try", folder, photo] => {
            let mut s = yaad_models::Session::open(&pack(folder)?, threads())?;
            // The model gets what the app would give it.
            let small = std::env::temp_dir().join(format!("yaad-brick-{}.jpg", std::process::id()));
            yaad_thumb::save(&make(photo, 1600)?, &small)?;
            let said = s.look(&small, Duration::from_secs(300), &AtomicBool::new(false));
            let _ = std::fs::remove_file(&small);
            let a = said?;
            println!("by\t{}\ntags\t{}\ncaption\t{}\ntext\t{}", s.engine(), a.tags.join(", "), a.caption, a.text);
        }
        _ => {
            print!("{HELP}");
        }
    }
    Ok(())
}

/// Prints a line for each face: the person's number, the photo, where it is.
fn faces(yunet: &str, net: &str, limit: f32, photos: &[&str]) -> Result<(), String> {
    use yaad_faces::{Known, Picture};
    let mut find = yaad_models::Net::any_size(Path::new(yunet), threads())?;
    let mut found = Vec::new();
    for (n, photo) in photos.iter().enumerate() {
        let img = match make(photo, 1280) {
            Ok(img) => img,
            Err(e) => {
                eprintln!("{photo}: {e}");
                continue;
            }
        };
        // Large faces are easier to see in a small picture.
        let small = yaad_thumb::fit(img.clone(), 640);
        let p = Picture { rgb: img.as_raw(), width: img.width() as usize, height: img.height() as usize };
        let s = Picture { rgb: small.as_raw(), width: small.width() as usize, height: small.height() as usize };
        let faces = yaad_faces::find(&[p, s], |shape, numbers| find.run(shape, numbers))?;
        found.extend(faces.into_iter().map(|f| (n, yaad_faces::cut(p, &f.points), f)));
    }
    drop(find);
    let kind = if net.contains("sface") { yaad_faces::Kind::SFace } else { yaad_faces::Kind::AuraFace };
    let mut net = yaad_models::Net::open(Path::new(net), threads())?;
    let mut numbers = Vec::new();
    for (_, cut, _) in &found {
        let out = net.run([1, 3, yaad_faces::CUT, yaad_faces::CUT], kind.numbers(cut))?;
        numbers.push(yaad_faces::unit(out.into_iter().next().ok_or("The network said nothing.")?.1));
    }
    let known: Vec<_> =
        found.iter().zip(&numbers).map(|(f, n)| Known { photo: f.0 as i64, numbers: n, ..Known::default() }).collect();
    for ((n, _, f), who) in found.iter().zip(yaad_faces::group(&known, limit)) {
        println!("{who}\t{}\t{:.0} × {:.0} at {:.0}, {:.0}\t{:.2}", photos[*n], f.width, f.height, f.x, f.y, f.sure);
    }
    Ok(())
}

/// Prints how well each photo fits the words, and which ones a search shows.
fn find(see: &str, read: &str, list: &str, words: &str, photos: &[&str]) -> Result<(), String> {
    let first = |out: Vec<(String, Vec<f32>)>| {
        out.into_iter().find(|o| o.0 == "pooler_output").map(|o| o.1).ok_or("This isn't a network of SigLIP 2.".to_owned())
    };
    let words = {
        let list = yaad_meaning::Words::open(Path::new(list))?;
        first(yaad_models::Net::open(Path::new(read), threads())?.read(list.numbers(words))?)?
    };
    let side = yaad_meaning::SIDE;
    let mut net = yaad_models::Net::open(Path::new(see), threads())?;
    let mut scores = Vec::new();
    for (n, photo) in (0..).zip(photos) {
        let rgb = yaad_thumb::sample(&make(photo, 512)?, side as u32, side as u32);
        let said = first(net.run([1, 3, side, side], yaad_meaning::numbers(&rgb))?)?;
        scores.push((n, yaad_meaning::fits(&words, &yaad_meaning::small(&said))));
    }
    let shown = yaad_meaning::best(scores.clone(), 0.5).len();
    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (i, (n, score)) in scores.iter().enumerate() {
        println!("{score:.3}\t{}\t{}", if i < shown { "shown" } else { "" }, photos[*n as usize]);
    }
    Ok(())
}

fn threads() -> usize {
    let c = yaad_choose::Computer::here();
    yaad_choose::Level::of(&c).threads(&c)
}

fn pack(folder: &str) -> Result<yaad_models::Pack, String> {
    let dir = Path::new(folder).canonicalize().map_err(|e| e.to_string())?;
    yaad_models::Pack::read(&dir)
}

fn objects(net: &str, photo: &yaad_thumb::Pixels) -> Result<Vec<yaad_objects::Object>, String> {
    let side = yaad_objects::SEES;
    let numbers = yaad_objects::numbers(&yaad_thumb::sample(photo, side as u32, side as u32));
    let out = yaad_models::Net::open(Path::new(net), 2)?.run([1, 3, side, side], numbers)?;
    let of = |name: &str| out.iter().find(|o| o.0 == name).map(|o| &o.1[..]).ok_or("this isn't RF-DETR Seg");
    Ok(yaad_objects::objects(of("logits")?, of("pred_boxes")?, of("pred_masks")?))
}

fn dressed(jpeg: Vec<u8>, photo: &str) -> Vec<u8> {
    let found = yaad_scan::read(Path::new(photo)).ok();
    let (taken, place) = found.map(|f| (f.taken, f.place)).unwrap_or_default();
    yaad_copy::dress(jpeg, Path::new(photo), &taken, place)
}
