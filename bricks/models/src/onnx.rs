//! An image classifier in an `.onnx` file, run on the processor by ONNX
//! Runtime. That is a library of its own (scripts/get-onnxruntime.sh), opened
//! only when there is a model to run. Without it, tract does the work: it's
//! always there, but takes more than twice the time.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use image::imageops::FilterType;
use ort::environment::Environment;
use tract_onnx::prelude::*;

use crate::{Answer, Layout, Onnx, Output};

pub struct Model {
    net: Net,
    labels: Vec<String>,
    how: Onnx,
}

/// A network in an `.onnx` file.
pub struct Net {
    file: PathBuf,
    plan: Plan,
}

enum Plan {
    Runtime(ort::session::Session),
    /// It's made for one shape of the input, so the last one is kept.
    Tract(Option<([usize; 4], Arc<TypedRunnableModel>)>),
}

impl Net {
    /// `threads` is how many parts of the processor it may use.
    pub fn open(file: &Path, threads: usize) -> Result<Net, String> {
        Net::with(file, threads, false)
    }

    /// For pictures of any size, even if the file says there is only one.
    pub fn any_size(file: &Path, threads: usize) -> Result<Net, String> {
        Net::with(file, threads, true)
    }

    fn with(file: &Path, threads: usize, any: bool) -> Result<Net, String> {
        if !file.is_file() {
            return Err(format!("{} isn't there", file.display()));
        }
        let mut plan = Plan::Tract(None);
        if let Some((env, name)) = runtime() {
            match runtime_plan(env, file, threads, any) {
                Ok(s) => plan = Plan::Runtime(s),
                Err(e) => eprintln!("yaad: {name} can't use {}: {e}", file.display()),
            }
        }
        Ok(Net { file: file.to_owned(), plan })
    }

    /// What does the work, for a person to read.
    pub fn engine(&self) -> &'static str {
        match self.plan {
            Plan::Runtime(_) => runtime().map_or("", |r| &r.1),
            Plan::Tract(_) => "tract",
        }
    }

    /// For a network that reads words: the numbers of their pieces.
    pub fn read(&mut self, words: Vec<i64>) -> Result<Vec<(String, Vec<f32>)>, String> {
        let shape = [1, words.len()];
        match &mut self.plan {
            Plan::Runtime(s) => ask_words(s, shape, words).map_err(|e| e.to_string()),
            Plan::Tract(_) => Err("This needs ONNX Runtime.".into()),
        }
    }

    /// For a network that fills holes: a picture, and a mask that is 0 where
    /// new pixels go. The answer is a picture like that one.
    pub fn fill(&mut self, (width, height): (usize, usize), picture: Vec<u8>, mask: Vec<u8>) -> Result<Vec<u8>, String> {
        let Plan::Runtime(s) = &mut self.plan else { return Err("This needs ONNX Runtime.".into()) };
        let ask = move || {
            use ort::value::Tensor;
            let of = Tensor::from_array(([1, 3, height, width], picture))?;
            let where_to = Tensor::from_array(([1, 1, height, width], mask))?;
            let out = s.run(ort::inputs![of, where_to])?;
            Ok::<_, ort::Error>(out[0].try_extract_tensor::<u8>()?.1.to_vec())
        };
        ask().map_err(|e| e.to_string())
    }

    /// Every output, with its name.
    pub fn run(&mut self, shape: [usize; 4], numbers: Vec<f32>) -> Result<Vec<(String, Vec<f32>)>, String> {
        match &mut self.plan {
            Plan::Runtime(s) => ask_runtime(s, shape, numbers).map_err(|e| e.to_string()),
            Plan::Tract(kept) => {
                ask_tract(kept, &self.file, shape, &numbers).map_err(|e| format!("The ONNX file can't be used: {e:#}"))
            }
        }
    }
}

fn ask_runtime(
    s: &mut ort::session::Session,
    shape: [usize; 4],
    numbers: Vec<f32>,
) -> ort::Result<Vec<(String, Vec<f32>)>> {
    all(&s.run(ort::inputs![ort::value::Tensor::from_array((shape, numbers))?])?)
}

fn ask_words(s: &mut ort::session::Session, shape: [usize; 2], words: Vec<i64>) -> ort::Result<Vec<(String, Vec<f32>)>> {
    all(&s.run(ort::inputs![ort::value::Tensor::from_array((shape, words))?])?)
}

fn all(out: &ort::session::SessionOutputs) -> ort::Result<Vec<(String, Vec<f32>)>> {
    out.iter().map(|(name, v)| Ok((name.to_owned(), v.try_extract_tensor::<f32>()?.1.to_vec()))).collect()
}

fn ask_tract(
    kept: &mut Option<([usize; 4], Arc<TypedRunnableModel>)>,
    file: &Path,
    shape: [usize; 4],
    numbers: &[f32],
) -> TractResult<Vec<(String, Vec<f32>)>> {
    if kept.as_ref().is_none_or(|k| k.0 != shape) {
        let model = tract_onnx::onnx().with_ignore_output_shapes(true).with_ignore_value_info(true).model_for_path(file)?.with_input_fact(0, f32::fact(shape).into())?;
        *kept = Some((shape, model.into_optimized()?.into_runnable()?));
    }
    let plan = &kept.as_ref().expect("it was just made").1;
    let out = plan.run(tvec!(Tensor::from_shape(&shape, numbers)?.into()))?;
    let model = plan.model();
    let names = model.output_outlets()?.iter().map(|o| model.outlet_label(*o).unwrap_or(&model.node(o.node).name));
    names.zip(&out).map(|(n, t)| Ok((n.to_owned(), t.to_plain_array_view::<f32>()?.iter().copied().collect()))).collect()
}

fn runtime_plan(env: &Environment, file: &Path, threads: usize, any: bool) -> Result<ort::session::Session, String> {
    let open = any.then(|| any_size(file)).transpose()?;
    // Large tables stay on the disk, if this ONNX Runtime can do that.
    if open.is_none()
        && let Ok(Some(slim)) = crate::slim::slim(file)
        && let Some(folder) = file.parent().and_then(Path::to_str)
    {
        let make = || {
            ort::session::Session::builder(env)?
                .with_intra_threads(threads.max(1))?
                .with_intra_op_spinning(false)?
                .with_config_entry("session.model_external_initializers_file_folder_path", folder)?
                .commit_from_memory(&slim)
        };
        match make() {
            Ok(s) => return Ok(s),
            Err(e) => eprintln!("yaad: {} is read as a whole: {e}", file.display()),
        }
    }
    // Spinning: a thread that waits by running in circles.
    let make = || {
        let mut b = ort::session::Session::builder(env)?.with_intra_threads(threads.max(1))?.with_intra_op_spinning(false)?;
        match &open {
            Some(bytes) => b.commit_from_memory(bytes),
            None => b.commit_from_file(file),
        }
    };
    make().map_err(|e: ort::Error| e.to_string())
}

/// The network without the height and width that are written in it.
fn any_size(file: &Path) -> Result<Vec<u8>, String> {
    use prost::Message;
    use tract_onnx::pb::{ModelProto, tensor_shape_proto::dimension::Value, type_proto};
    let mut m = ModelProto::decode(&*std::fs::read(file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let g = m.graph.as_mut().ok_or("There is no network in it.")?;
    g.value_info.clear();
    let shapes = |v: &mut [tract_onnx::pb::ValueInfoProto], from: usize| {
        for v in v {
            let Some(type_proto::Value::TensorType(t)) = v.r#type.as_mut().and_then(|t| t.value.as_mut()) else { continue };
            for (i, d) in t.shape.iter_mut().flat_map(|s| &mut s.dim).enumerate().skip(from) {
                d.value = Some(Value::DimParam(format!("{}_{i}", v.name)));
            }
        }
    };
    shapes(&mut g.input, 2);
    shapes(&mut g.output, 0);
    Ok(m.encode_to_vec())
}

/// Is ONNX Runtime there? Some networks can't do without it.
pub fn has_runtime() -> bool {
    runtime().is_some()
}

/// ONNX Runtime and its file's name, if this computer has it and it's not too
/// old. Looks for it only the first time.
fn runtime() -> Option<&'static (Environment, String)> {
    static FOUND: OnceLock<Option<(Environment, String)>> = OnceLock::new();
    let open = |file: &Path| {
        let env = ort::init_from(file).map_err(|e| e.to_string())?;
        let env = env
            .with_telemetry(false)
            .build()
            .map_err(|e| e.to_string())?;
        Ok::<_, String>((
            env,
            file.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        ))
    };
    let find = || {
        // Rather no ONNX Runtime than one that sends reports.
        if std::env::var_os(crate::QUIET).is_none_or(|v| v != "1") {
            eprintln!("yaad: ONNX Runtime stays off: its reports to Microsoft were not turned off first");
            return None;
        }
        places()
            .iter()
            .find_map(|f| open(f).inspect_err(|e| eprintln!("yaad: {e}")).ok())
    };
    FOUND
        .get_or_init(|| std::panic::catch_unwind(find).ok().flatten())
        .as_ref()
}

/// Where it can be: the one that came with Yaad, or else the system's own.
/// ORT_DYLIB_PATH names another file, or none. No other folders: this is a
/// program, and it runs inside Yaad.
fn places() -> Vec<PathBuf> {
    if let Some(file) = std::env::var_os("ORT_DYLIB_PATH") {
        return if file.is_empty() { Vec::new() } else { vec![file.into()] };
    }
    let own = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("lib/yaad")));
    let here = format!("/usr/lib/{}-linux-gnu", std::env::consts::ARCH);
    let system = ["/usr/local/lib64", "/usr/local/lib", "/usr/lib64", &here, "/usr/lib"].map(PathBuf::from);
    own.into_iter().chain(system).filter_map(|f| newest(&f)).collect()
}

/// `libonnxruntime.so.1.20.1` rather than `libonnxruntime.so.1.9.0`.
fn newest(folder: &Path) -> Option<PathBuf> {
    let version = |name: &str| {
        let rest = name.strip_prefix("libonnxruntime.so")?;
        rest.split('.')
            .skip(1)
            .map(|n| n.parse().ok())
            .collect::<Option<Vec<u32>>>()
    };
    let files = std::fs::read_dir(folder).ok()?.flatten();
    files
        .filter_map(|f| Some((version(f.file_name().to_str()?)?, f.path())))
        .max()
        .map(|f| f.1)
}

fn shape(how: &Onnx) -> [usize; 4] {
    match how.layout {
        Layout::Nchw => [1, 3, how.size, how.size],
        Layout::Nhwc => [1, how.size, how.size, 3],
    }
}

impl Model {
    pub fn load(how: &Onnx, threads: usize) -> Result<Model, String> {
        let labels = std::fs::read_to_string(&how.labels)
            .map_err(|e| e.to_string())?
            .lines()
            .map(|l| l.trim().to_owned())
            .collect();
        Ok(Model {
            net: Net::open(&how.file, threads)?,
            labels,
            how: how.clone(),
        })
    }

    pub fn engine(&self) -> &'static str {
        self.net.engine()
    }

    pub fn look(&mut self, photo: &Path) -> Result<Answer, String> {
        let (n, how) = (self.how.size, &self.how);
        let img = image::open(photo)
            .map_err(|e| e.to_string())?
            .resize_to_fill(n as u32, n as u32, FilterType::Triangle)
            .into_rgb8();
        let value =
            |(i, p): (usize, &u8)| (f32::from(*p) / 255.0 - how.mean[i % 3]) / how.std[i % 3];
        let numbers: Vec<f32> = img.iter().enumerate().map(value).collect();
        let numbers = match how.layout {
            // All reds, then all greens, then all blues.
            Layout::Nchw => (0..3)
                .flat_map(|c| numbers.iter().skip(c).step_by(3))
                .copied()
                .collect(),
            Layout::Nhwc => numbers,
        };
        let out = self.net.run(shape(how), numbers)?;
        let scores = out.into_iter().next().ok_or("The model said nothing.")?.1;
        if scores.len() != self.labels.len() {
            return Err(format!(
                "The model has {} answers, but there are {} labels.",
                scores.len(),
                self.labels.len()
            ));
        }
        let sure = certainty(&scores, how.output);
        let mut best: Vec<(f32, &String)> = sure
            .into_iter()
            .zip(&self.labels)
            .filter(|(s, l)| *s >= how.threshold && !l.is_empty())
            .collect();
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(Answer {
            tags: best.into_iter().map(|(_, l)| l.clone()).collect(),
            ..Default::default()
        })
    }
}

fn certainty(scores: &[f32], output: Output) -> Vec<f32> {
    match output {
        Output::Ready => scores.to_vec(),
        Output::Sigmoid => scores.iter().map(|s| 1.0 / (1.0 + (-s).exp())).collect(),
        Output::Softmax => {
            let max = scores.iter().copied().fold(f32::MIN, f32::max);
            let e: Vec<f32> = scores.iter().map(|s| (s - max).exp()).collect();
            let sum: f32 = e.iter().sum();
            e.into_iter().map(|s| s / sum).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_newest_runtime() {
        let d = tempfile::tempdir().unwrap();
        assert!(newest(d.path()).is_none());
        for f in [
            "libonnxruntime.so.1.9.0",
            "libonnxruntime.so.1.20.1",
            "libonnxruntime.so",
            "libonnxruntime.so.old",
            "libonnxruntime_providers_shared.so",
        ] {
            std::fs::write(d.path().join(f), "").unwrap();
        }
        assert_eq!(
            newest(d.path()).unwrap().file_name().unwrap(),
            "libonnxruntime.so.1.20.1"
        );
    }
}
