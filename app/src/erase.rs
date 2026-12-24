//! Finds things in a photo and takes them out, with two networks that people
//! download. Both are opened for one photo, and closed after it.

use yaad_fetch::Wanted;
use yaad_models::Net;
use yaad_objects::{Object, SEES};
use yaad_thumb::Pixels;

use crate::get::Set;

pub const JOB: &str = "objects";

pub static SET: Set = Set {
    job: JOB,
    id: "rf-detr-migan",
    name: "RF-DETR Seg and MI-GAN",
    about: "Finds people, animals and 78 kinds of things, and fills the place where one was",
    terms: "By Roboflow (Apache 2.0) and Picsart AI Research (MIT). From huggingface.co.",
    files: &[
        (
            "rf-detr-seg-nano-q8.onnx",
            Wanted {
                from: "https://huggingface.co/Younicorn/rf-detr-seg-nano-ONNX/resolve/ca884e906b9efdcad02547547202cdad3dd50af7/onnx/model_q8.onnx",
                size: 32_630_489,
                sum: "8b23cb0a927f369a266bb44aa3c0c1dbbeee2f3e8151493e0c4d7b44af10b724",
            },
        ),
        (
            "migan-pipeline-v2.onnx",
            Wanted {
                from: "https://huggingface.co/andraniksargsyan/migan/resolve/406830d0fa60666da0071c342ad2fbc8f30c5c64/migan_pipeline_v2.onnx",
                size: 28_079_181,
                sum: "6f1f3530a1a2324b19752018ce756088b07973cda8d7d890034ace5c8a48c40b",
            },
        ),
    ],
};

pub fn find(photo: &Pixels, threads: usize) -> Result<Vec<Object>, String> {
    let [see, _] = SET.paths();
    let side = SEES as u32;
    let numbers = yaad_objects::numbers(&yaad_thumb::sample(photo, side, side));
    let out = Net::open(&see, threads)?.run([1, 3, SEES, SEES], numbers)?;
    let of = |name: &str| out.iter().find(|o| o.0 == name).map(|o| &o.1[..]).ok_or("the network gives no answer");
    Ok(yaad_objects::objects(of("logits")?, of("pred_boxes")?, of("pred_masks")?))
}

pub fn take_out(photo: &mut Pixels, what: &[Object], threads: usize) -> Result<(), String> {
    if what.is_empty() {
        return Ok(());
    }
    let [_, fill] = SET.paths();
    let mut net = Net::open(&fill, threads)?;
    let (w, h) = (photo.width() as usize, photo.height() as usize);
    for o in what {
        let Some(hole) = o.hole(w, h) else { continue };
        let (picture, mask) = hole.numbers(photo, w);
        let new = net.fill((hole.width, hole.height), picture, mask)?;
        if !hole.fill(photo, w, &new) {
            return Err("the network gives no answer".into());
        }
    }
    Ok(())
}

/// What the photo is about: large, and near the middle.
pub fn subject(all: &[Object]) -> Option<&Object> {
    // Rarely what somebody took a photo of.
    let around = ["Chair", "Table", "Bench", "Bed", "Sofa"];
    let worth = |o: &Object| {
        let middle = |at: f64, long: f64| 1.0 - (at + long / 2.0 - 0.5).abs();
        let [x, y, w, h] = o.place;
        o.share() * middle(x, w) * middle(y, h) * f64::from(o.sure) * if around.contains(&o.name) { 0.2 } else { 1.0 }
    };
    all.iter().max_by(|a, b| worth(a).total_cmp(&worth(b)))
}
