//! An image classifier in an `.onnx` file, run on the processor by tract.

use std::path::Path;
use std::sync::Arc;

use image::imageops::FilterType;
use tract_onnx::prelude::*;

use crate::{Answer, Layout, Onnx, Output};

pub struct Model {
    plan: Arc<TypedRunnableModel>,
    labels: Vec<String>,
    how: Onnx,
}

impl Model {
    pub fn load(how: &Onnx) -> Result<Model, String> {
        let labels = std::fs::read_to_string(&how.labels)
            .map_err(|e| e.to_string())?
            .lines()
            .map(|l| l.trim().to_owned())
            .collect();
        let n = how.size;
        let shape = match how.layout {
            Layout::Nchw => tvec![1, 3, n, n],
            Layout::Nhwc => tvec![1, n, n, 3],
        };
        let plan = tract_onnx::onnx()
            .model_for_path(&how.file)
            .and_then(|m| m.with_input_fact(0, f32::fact(shape).into()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| format!("The ONNX file can't be used: {e:#}"))?;
        Ok(Model { plan, labels, how: how.clone() })
    }

    pub fn look(&mut self, photo: &Path) -> Result<Answer, String> {
        let (n, how) = (self.how.size, &self.how);
        let img = image::open(photo)
            .map_err(|e| e.to_string())?
            .resize_to_fill(n as u32, n as u32, FilterType::Triangle)
            .into_rgb8();
        let value = |x: usize, y: usize, c: usize| {
            (f32::from(img.get_pixel(x as u32, y as u32)[c]) / 255.0 - how.mean[c]) / how.std[c]
        };
        let input: Tensor = match how.layout {
            Layout::Nchw => {
                tract_ndarray::Array4::from_shape_fn((1, 3, n, n), |(_, c, y, x)| value(x, y, c)).into()
            }
            Layout::Nhwc => {
                tract_ndarray::Array4::from_shape_fn((1, n, n, 3), |(_, y, x, c)| value(x, y, c)).into()
            }
        };
        let out = self.plan.run(tvec!(input.into())).map_err(|e| format!("{e:#}"))?;
        let scores: Vec<f32> = out
            .first()
            .ok_or("The model said nothing.")?
            .to_plain_array_view::<f32>()
            .map_err(|e| format!("{e:#}"))?
            .iter()
            .copied()
            .collect();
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
