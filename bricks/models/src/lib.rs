//! Runs the models people add themselves. A model is a folder with a
//! `model.json`; docs/models.md says what goes in it. Yaad comes with none,
//! and reading that file runs nothing.
//!
//! There are three ways to run one: a program that Yaad talks to in JSON lines
//! (any language, any engine), a plain `.onnx` file, or an app on this computer
//! that serves models, such as Ollama.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::Deserialize;

#[cfg(feature = "onnx")]
mod onnx;
#[cfg(feature = "onnx")]
pub use onnx::{Net, has_runtime};
mod program;
mod server;
#[cfg(feature = "onnx")]
mod slim;

/// The version of `model.json` and the conversation in docs/models.md.
pub const PROTOCOL: u64 = 1;

/// ONNX Runtime reads this once, when it starts.
const QUIET: &str = "ORT_DISABLE_TELEMETRY";

/// ONNX Runtime 1.32 for Linux makes an id for the computer and sends reports
/// to Microsoft. Asking it to stop after it has started is too late, so this
/// comes first. Without it, `has_runtime` is false.
///
/// # Safety
///
/// Only at the start of the program, before any other thread.
pub unsafe fn no_reports() {
    // SAFETY: the caller says that this is the only thread.
    unsafe { std::env::set_var(QUIET, "1") };
}

/// A model in its folder.
#[derive(Clone, Debug)]
pub struct Pack {
    /// Its folder's name.
    pub id: String,
    pub name: String,
    pub about: String,
    pub does: Vec<Does>,
    pub runs: Runs,
    pub dir: PathBuf,
}

/// What a model can say about a photo.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Does {
    Tags,
    Caption,
    Text,
}

#[derive(Clone, Debug)]
pub enum Runs {
    /// Somebody else's program: it can do everything the person can.
    Program(PathBuf),
    /// Only numbers in, numbers out.
    Onnx(Box<Onnx>),
    /// Another app on this computer that has the model, such as Ollama.
    Server { address: String, model: String },
}

/// The id of the model behind `Pack::server`. No folder can have it.
pub const SERVER: &str = "@server";

/// How to feed an image classifier.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Onnx {
    pub file: PathBuf,
    /// A text file with one label per line, in the order of the output.
    pub labels: PathBuf,
    /// The side of the square it looks at, in pixels.
    pub size: usize,
    /// Per colour, after scaling to 0…1.
    #[serde(default = "zero")]
    pub mean: [f32; 3],
    #[serde(default = "one")]
    pub std: [f32; 3],
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub output: Output,
    /// How sure it has to be, 0…1.
    #[serde(default = "half")]
    pub threshold: f32,
}

fn zero() -> [f32; 3] {
    [0.0; 3]
}
fn one() -> [f32; 3] {
    [1.0; 3]
}
fn half() -> f32 {
    0.5
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Nchw,
    Nhwc,
}

/// What the numbers that come out are.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    /// Raw scores, where one label is right.
    #[default]
    Softmax,
    /// Raw scores, where any number of labels is right.
    Sigmoid,
    /// Already 0…1.
    Ready,
}

/// `model.json`, as written.
#[derive(Deserialize)]
struct Card {
    protocol: u64,
    name: String,
    #[serde(default)]
    about: String,
    does: Vec<Does>,
    run: Option<PathBuf>,
    onnx: Option<Onnx>,
}

/// What a model said about one photo.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Answer {
    pub tags: Vec<String>,
    pub caption: String,
    /// The words that can be read in the photo.
    pub text: String,
}

impl Pack {
    /// Read a model's folder. Runs nothing.
    pub fn read(dir: &Path) -> Result<Pack, String> {
        let id = dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| {
                !n.is_empty()
                    && n.len() <= 64
                    && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
            .ok_or("The folder's name can only have letters, digits, - and _.")?
            .to_owned();
        let text = fs::read_to_string(dir.join("model.json"))
            .map_err(|_| "There is no model.json in this folder.")?;
        let card: Card =
            serde_json::from_str(&text).map_err(|e| format!("model.json has a mistake: {e}"))?;
        if card.protocol != PROTOCOL {
            return Err(format!(
                "This model needs version {} of Yaad's model format. This Yaad has version {PROTOCOL}.",
                card.protocol
            ));
        }
        if card.name.trim().is_empty() || card.does.is_empty() {
            return Err("model.json has to say a name, and what the model does.".into());
        }
        let runs = match (card.run, card.onnx) {
            (Some(run), None) => Runs::Program(program_in(dir, &run)?),
            (None, Some(mut o)) => {
                if card.does != [Does::Tags] {
                    return Err("An ONNX model can only do tags.".into());
                }
                if o.size == 0 || o.size > 4096 || o.std.contains(&0.0) {
                    return Err("The size or std in model.json can't be right.".into());
                }
                o.file = inside(dir, &o.file)?;
                o.labels = inside(dir, &o.labels)?;
                Runs::Onnx(Box::new(o))
            }
            _ => return Err("model.json has to have either run or onnx.".into()),
        };
        Ok(Pack {
            id,
            name: card.name.trim().into(),
            about: card.about.trim().into(),
            does: card.does,
            runs,
            dir: dir.to_owned(),
        })
    }

    /// A vision model in Ollama, LM Studio, llama.cpp or another app with the
    /// same web address scheme. Only on this computer: photos don't leave it.
    /// Without a `model`, the first one the app has.
    pub fn server(address: &str, model: &str) -> Result<Pack, String> {
        let address = server::local(address)?;
        Ok(Pack {
            id: SERVER.into(),
            name: "Local Server".into(),
            about: "Uses a model that runs in another app on this computer.".into(),
            does: vec![Does::Tags, Does::Caption, Does::Text],
            runs: Runs::Server { address, model: model.trim().into() },
            dir: PathBuf::new(),
        })
    }

    /// How long the long side of a photo of this shape (width / height) has to
    /// be for the model. None if only the model knows.
    pub fn side(&self, shape: f64) -> Option<u32> {
        let Runs::Onnx(how) = &self.runs else { return None };
        // It looks at a square from the middle.
        let long = shape.max(1.0 / shape).clamp(1.0, 20.0);
        Some((how.size as f64 * long).ceil() as u32 + 1)
    }

    pub fn is_program(&self) -> bool {
        matches!(self.runs, Runs::Program(_))
    }
}

/// A file of the model's own, not somewhere else on the computer.
fn inside(dir: &Path, name: &Path) -> Result<PathBuf, String> {
    let path = dir.join(name);
    let plain = name.components().all(|c| matches!(c, Component::Normal(_)));
    if plain && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        Ok(path)
    } else {
        Err(format!("“{}” isn't a file in the model's folder.", name.display()))
    }
}

fn program_in(dir: &Path, name: &Path) -> Result<PathBuf, String> {
    let path = inside(dir, name)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).map_err(|e| e.to_string())?.permissions().mode();
        if mode & 0o111 == 0 {
            return Err(format!("“{}” isn't executable.", name.display()));
        }
    }
    Ok(path)
}

/// The models in a folder of models, by name, and what is wrong with the
/// others.
pub fn installed(models: &Path) -> (Vec<Pack>, Vec<(String, String)>) {
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for entry in fs::read_dir(models).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !entry.path().is_dir() {
            continue;
        }
        match Pack::read(&entry.path()) {
            Ok(p) => good.push(p),
            Err(e) => bad.push((name, e)),
        }
    }
    good.sort_by_key(|p| p.name.to_lowercase());
    bad.sort();
    (good, bad)
}

/// Copy a model's folder in among the others. One with the same id is
/// replaced, and only once the copy is complete.
pub fn install(from: &Path, models: &Path) -> Result<Pack, String> {
    let from = from.canonicalize().map_err(|e| e.to_string())?;
    let pack = Pack::read(&from)?;
    fs::create_dir_all(models).map_err(|e| e.to_string())?;
    let models = models.canonicalize().map_err(|e| e.to_string())?;
    let to = models.join(&pack.id);
    if from == to {
        return Ok(pack);
    }
    if models.starts_with(&from) {
        return Err("Choose the folder of one model.".into());
    }
    let part = models.join(format!(".{}.part", pack.id));
    let old = models.join(format!(".{}.old", pack.id));
    let _ = fs::remove_dir_all(&part);
    let _ = fs::remove_dir_all(&old);
    let done = copy(&from, &part).and_then(|()| {
        if to.exists() {
            fs::rename(&to, &old).map_err(|e| e.to_string())?;
        }
        fs::rename(&part, &to).map_err(|e| {
            let _ = fs::rename(&old, &to);
            e.to_string()
        })
    });
    let _ = fs::remove_dir_all(if done.is_ok() { &old } else { &part });
    done?;
    Pack::read(&to)
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let say = |e: std::io::Error| e.to_string();
    fs::create_dir_all(to).map_err(say)?;
    for entry in fs::read_dir(from).map_err(say)? {
        let entry = entry.map_err(say)?;
        let (kind, dest) = (entry.file_type().map_err(say)?, to.join(entry.file_name()));
        if kind.is_dir() {
            copy(&entry.path(), &dest)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), dest).map_err(say)?;
        } else {
            return Err("A model can have files and folders only, no links.".into());
        }
    }
    Ok(())
}

/// Remove an installed model's folder.
pub fn remove(id: &str, models: &Path) -> Result<(), String> {
    let pack = Pack::read(&models.join(id))?;
    fs::remove_dir_all(models.join(pack.id)).map_err(|e| e.to_string())
}

/// A model that is ready to look at photos. Dropping it stops it.
pub struct Session(Engine);

enum Engine {
    Program(program::Program),
    Server(server::Server),
    #[cfg(feature = "onnx")]
    Onnx(onnx::Model),
}

impl Session {
    /// `threads` is how many parts of the processor an `.onnx` file may use.
    /// A program decides that for itself.
    pub fn open(pack: &Pack, threads: usize) -> Result<Session, String> {
        Ok(Session(match &pack.runs {
            Runs::Program(run) => Engine::Program(program::Program::start(run, &pack.dir)?),
            Runs::Server { address, model } => Engine::Server(server::Server::find(address, model)?),
            #[cfg(feature = "onnx")]
            Runs::Onnx(o) => Engine::Onnx(onnx::Model::load(o, threads)?),
            #[cfg(not(feature = "onnx"))]
            Runs::Onnx(_) => return Err("This Yaad was built without ONNX.".into()),
        }))
    }

    /// What does the work, for a person to read.
    pub fn engine(&self) -> &'static str {
        match &self.0 {
            Engine::Program(_) => "a program",
            Engine::Server(_) => "an app on this computer",
            #[cfg(feature = "onnx")]
            Engine::Onnx(m) => m.engine(),
        }
    }

    /// Ask about a photo: an upright JPEG or PNG. `patience` is how long a
    /// program may take, and setting `stop` ends the wait at once. After an
    /// error, open a new session.
    pub fn look(
        &mut self,
        photo: &Path,
        patience: Duration,
        stop: &AtomicBool,
    ) -> Result<Answer, String> {
        let mut a = match &mut self.0 {
            Engine::Program(p) => p.look(photo, patience, stop)?,
            Engine::Server(s) => s.look(photo, patience, stop)?,
            #[cfg(feature = "onnx")]
            Engine::Onnx(m) => m.look(photo)?,
        };
        // Whatever a model says, it can't fill the library with nonsense.
        let mut seen = Vec::new();
        a.tags.retain_mut(|t| {
            *t = t.trim().chars().take(60).collect();
            let low = t.to_lowercase();
            !t.is_empty() && !seen.contains(&low) && {
                seen.push(low);
                true
            }
        });
        a.tags.truncate(20);
        a.caption = a.caption.trim().chars().take(500).collect();
        a.text = a.text.trim().chars().take(20_000).collect();
        Ok(a)
    }
}

#[cfg(test)]
mod tests;
