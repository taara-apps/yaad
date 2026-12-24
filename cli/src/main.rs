//! Each brick on its own, from the terminal: no window, no library.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const HELP: &str = "Yaad's bricks, one at a time.

  yaad-brick scan FOLDER            the photos in it: date, size, camera, file
  yaad-brick thumb PHOTO SIZE TO    a small upright JPEG copy
  yaad-brick look PHOTO             its colours and sharpness, without a model
  yaad-brick layout WIDTH SHAPE…    where photos go; a shape is width / height
  yaad-brick query WORDS…           how a search is understood
  yaad-brick model check FOLDER     is this a model Yaad can use? (runs nothing)
  yaad-brick model try FOLDER PHOTO what the model says about a photo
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
            yaad_thumb::save(&yaad_thumb::make(Path::new(photo), size)?, Path::new(to))?;
        }
        ["look", photo] => {
            let side = yaad_tidy::SIDE as u32;
            let img = yaad_thumb::make(Path::new(photo), 512)?;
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
        ["model", "check", folder] => {
            let p = pack(folder)?;
            println!("{} ({})\ndoes\t{:?}\nprogram\t{}", p.name, p.id, p.does, p.is_program());
        }
        ["model", "try", folder, photo] => {
            let mut s = yaad_models::Session::open(&pack(folder)?)?;
            // The model gets what the app would give it.
            let small = std::env::temp_dir().join(format!("yaad-brick-{}.jpg", std::process::id()));
            yaad_thumb::save(&yaad_thumb::make(Path::new(photo), 1600)?, &small)?;
            let said = s.look(&small, Duration::from_secs(300), &AtomicBool::new(false));
            let _ = std::fs::remove_file(&small);
            let a = said?;
            println!("tags\t{}\ncaption\t{}\ntext\t{}", a.tags.join(", "), a.caption, a.text);
        }
        _ => {
            print!("{HELP}");
        }
    }
    Ok(())
}

fn pack(folder: &str) -> Result<yaad_models::Pack, String> {
    let dir = Path::new(folder).canonicalize().map_err(|e| e.to_string())?;
    yaad_models::Pack::read(&dir)
}
