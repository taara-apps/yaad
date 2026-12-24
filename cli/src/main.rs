//! Each brick on its own, from the terminal: no window, no library.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const HELP: &str = "Yaad's bricks, one at a time.

  yaad-brick scan FOLDER            the photos in it: date, size, camera, file
  yaad-brick thumb PHOTO SIZE TO    a small upright JPEG copy
  yaad-brick develop RAW SIZE TO    a JPEG from what the sensor saw
  yaad-brick look PHOTO             its colours and sharpness, without a model
  yaad-brick layout WIDTH SHAPE…    where photos go; a shape is width / height
  yaad-brick query WORDS…           how a search is understood
  yaad-brick model check FOLDER     is this a model Yaad can use? (runs nothing)
  yaad-brick model try FOLDER PHOTO what the model says about a photo
  yaad-brick faces YUNET NET LIMIT PHOTO…   who is in them; NET is AuraFace, or SFace
                                    if its file is called so, and LIMIT how
                                    alike two faces must be, 0 to 1
  yaad-brick fetch URL SIZE SUM TO  downloads a file whose size and SHA-256 are known
  yaad-brick computer               which models suit this computer
  yaad-brick update                 is there a newer Yaad? (asks github.com)
";

fn main() -> ExitCode {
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
        ["develop", photo, size, to] => {
            let size = size.parse().ok().filter(|s| *s > 0).ok_or("SIZE is a number of pixels.")?;
            yaad_thumb::save(&develop(photo, size)?, Path::new(to))?;
        }
        ["look", photo] => {
            let side = yaad_tidy::SIDE as u32;
            let img = make(photo, 512)?;
            let l = yaad_tidy::look(&yaad_thumb::sample(&img, side, side)).ok_or("can't look")?;
            println!("colours\t{}\nsharpness\t{:.0}\nhash\t{:016x}", l.colours.join(", "), l.sharpness, l.hash);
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
    use yaad_faces::{Known, Picture, Sheet};
    let mut find = yaad_models::Net::open(Path::new(yunet), threads())?;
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
        let mut all = Vec::new();
        for i in [&img, &small] {
            let p = Picture { rgb: i.as_raw(), width: i.width() as usize, height: i.height() as usize };
            let sheet = Sheet::of(p);
            let out = find.run([1, 3, sheet.height, sheet.width], sheet.numbers(p))?;
            let faces = sheet.faces(|name| out.iter().find(|o| o.0 == name).map(|o| &o.1[..]))?;
            all.extend(faces.iter().map(|f| f.scaled(img.width() as f32 / i.width() as f32)));
        }
        let p = Picture { rgb: img.as_raw(), width: img.width() as usize, height: img.height() as usize };
        found.extend(yaad_faces::once(all).into_iter().map(|f| (n, yaad_faces::cut(p, &f.points), f)));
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
        found.iter().zip(&numbers).map(|(f, n)| Known { photo: f.0 as i64, numbers: n, person: None }).collect();
    for ((n, _, f), who) in found.iter().zip(yaad_faces::group(&known, limit)) {
        println!("{who}\t{}\t{:.0} × {:.0} at {:.0}, {:.0}\t{:.2}", photos[*n], f.width, f.height, f.x, f.y, f.sure);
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
