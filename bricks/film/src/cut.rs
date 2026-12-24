//! Makes a new video from a part of one. The old one is read, and never
//! changed. One pipeline takes it apart, another puts the new one together.

use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use gst::prelude::*;
use gst_app::{AppSink, AppSrc};

use crate::End;

/// Changes one picture: its width, height and pixels, to new ones. All have to
/// come out in one size.
pub type Paint<'a> = &'a (dyn Fn(u32, u32, &[u8]) -> (u32, u32, Vec<u8>) + Sync);

pub struct Plan<'a> {
    /// Seconds.
    pub from: f64,
    pub to: f64,
    pub paint: Option<Paint<'a>>,
    /// When it was taken, in Unix seconds, to be written into the new one.
    pub taken: Option<i64>,
}

type No = Box<dyn std::error::Error + Send + Sync>;

/// Write it to `to`, with the ending that fits: `.mp4`, or `.webm` on a
/// computer that can't make the other. `tell` hears how much is done, 0 to 1.
pub fn cut(from: &Path, to: &Path, plan: &Plan, stop: &AtomicBool, tell: impl Fn(f64)) -> Result<PathBuf, String> {
    gst::init().map_err(|e| e.to_string())?;
    let part = to.with_added_extension("part");
    let done = make(from, &part, plan, stop, tell);
    let ending = match done {
        Ok(e) => e,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e.to_string());
        }
    };
    if let Some(when) = plan.taken.filter(|_| ending == "mp4") {
        let _ = stamp(&part, when);
    }
    let to = to.with_added_extension(ending);
    std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

fn has(name: &str) -> bool {
    gst::ElementFactory::find(name).is_some()
}

/// How this computer can write a video: the ending, and the parts for the
/// picture, the sound and the file.
fn way(pixels: f64, sound: bool) -> Result<(&'static str, String, &'static str, &'static str), No> {
    // Enough bits that nobody sees the difference, for those that ask.
    let bits = (pixels * 30.0 * 0.12).clamp(1e6, 40e6) as u64;
    let pictures = [
        ("x264enc", "x264enc pass=quant quantizer=20 speed-preset=veryfast".to_owned()),
        ("vah264enc", format!("vah264enc bitrate={}", bits / 1000)),
        ("vah264lpenc", format!("vah264lpenc bitrate={}", bits / 1000)),
        ("nvh264enc", format!("nvh264enc bitrate={}", bits / 1000)),
        ("openh264enc", format!("openh264enc rate-control=bitrate bitrate={bits} complexity=low")),
    ];
    let sounds = ["fdkaacenc", "avenc_aac", "voaacenc", "opusenc"];
    let picture = pictures.into_iter().find(|p| has(p.0));
    let voice = sounds.into_iter().find(|s| has(s));
    if let (Some(p), true, true) = (picture, has("mp4mux") && has("h264parse"), voice.is_some() || !sound) {
        return Ok(("mp4", format!("{} ! h264parse", p.1), voice.unwrap_or(""), "mp4mux"));
    }
    if has("vp8enc") && has("webmmux") && (has("opusenc") || !sound) {
        let picture = format!("vp8enc deadline=1 cpu-used=4 threads=4 target-bitrate={bits}");
        return Ok(("webm", picture, "opusenc", "webmmux"));
    }
    Err("this computer has no part of GStreamer that can write a video".into())
}

fn make(from: &Path, to: &Path, plan: &Plan, stop: &AtomicBool, tell: impl Fn(f64)) -> Result<&'static str, No> {
    let sound = hears(from, stop)?;
    // Without a change to the pictures, they stay in the format of the video.
    let format = if plan.paint.is_some() { "RGB" } else { "I420" };
    let mut line = format!(
        "uridecodebin name=from from. ! queue ! videoconvert ! videoflip video-direction=auto ! videoconvert \
         ! video/x-raw,format={format},pixel-aspect-ratio=1/1 ! appsink name=see sync=false max-buffers=3"
    );
    if sound {
        line += " from. ! queue ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=[1,2],layout=interleaved \
                 ! appsink name=hear sync=false max-buffers=50";
    }
    let old = pipeline(&line)?;
    let _old = End(old.clone());
    named(&old, "from")?.set_property("uri", uri(from)?);
    old.set_state(gst::State::Paused)?;
    ready(&old, stop)?;
    let time = |s: f64| gst::ClockTime::from_mseconds((s.max(0.0) * 1000.0) as u64);
    old.seek(1.0, gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, time(plan.from), gst::SeekType::Set, time(plan.to))?;
    ready(&old, stop)?;
    let sink = |name| named(&old, name)?.downcast::<AppSink>().map_err(|_| No::from("no way out"));
    let (see, hear) = (sink("see")?, sound.then(|| sink("hear")).transpose()?);
    old.set_state(gst::State::Playing)?;

    // The first picture says how large the new video is.
    let first = pull(&see, stop)?.ok_or("there is no picture in this part")?;
    let (start, caps) = painted(&first, plan.paint)?;
    let (w, h) = size(&caps)?;
    let (ending, picture, voice, file) = way(f64::from(w) * f64::from(h), sound)?;
    let mut line = format!(
        "appsrc name=draw format=time block=true max-buffers=3 ! videoconvert ! video/x-raw,format=I420 ! {picture} ! queue ! {file} name=file ! filesink name=to"
    );
    if sound {
        line += &format!(" appsrc name=say format=time block=true max-buffers=50 ! audioconvert ! {voice} ! queue ! file.");
    }
    let new = pipeline(&line)?;
    let _new = End(new.clone());
    named(&new, "to")?.set_property("location", to.to_str().ok_or("the name of the folder can't be used")?);
    let source = |name| named(&new, name)?.downcast::<AppSrc>().map_err(|_| No::from("no way in"));
    let (draw, say) = (source("draw")?, sound.then(|| source("say")).transpose()?);
    draw.set_caps(Some(&caps));
    new.set_state(gst::State::Playing)?;

    let bus = new.bus().ok_or("no bus")?;
    let long = (plan.to - plan.from).max(0.01);
    let (send, news) = mpsc::channel::<f64>();
    let (see, stopped) = (&see, AtomicBool::new(false));
    let over = || stop.load(Ordering::Relaxed) || stopped.load(Ordering::Relaxed);
    std::thread::scope(|s| {
        let over = &over;
        let pictures = s.spawn(move || {
            let mut next = Some(start);
            loop {
                let b = match next.take() {
                    Some(b) => b,
                    None => match pull_while(see, over)? {
                        Some(f) => painted(&f, plan.paint)?.0,
                        None => break,
                    },
                };
                let _ = send.send(b.pts().map_or(0.0, |t| t.mseconds() as f64 / 1000.0 / long));
                draw.push_buffer(b)?;
            }
            draw.end_of_stream()?;
            Ok::<(), No>(())
        });
        let sounds = say.zip(hear).map(|(say, hear)| {
            s.spawn(move || {
                let mut first = true;
                while let Some(f) = pull_while(&hear, over)? {
                    if std::mem::take(&mut first) {
                        say.set_caps(f.caps().map(|c| c.to_owned()).as_ref());
                    }
                    if let Some(b) = moved(&f, None) {
                        say.push_buffer(b)?;
                    }
                }
                say.end_of_stream()?;
                Ok::<(), No>(())
            })
        });
        let mut end = Ok(());
        loop {
            news.try_iter().last().into_iter().for_each(|n| tell(n.clamp(0.0, 1.0)));
            let old_bad = old.bus().and_then(|b| b.pop_filtered(&[gst::MessageType::Error]));
            let m = old_bad.or_else(|| bus.timed_pop_filtered(gst::ClockTime::from_mseconds(60), &[gst::MessageType::Eos, gst::MessageType::Error]));
            if let Some(m) = m {
                if let gst::MessageView::Error(e) = m.view() {
                    end = Err(e.error().to_string().into());
                }
                break;
            }
            // A part that gave up can't end the video.
            let gave_up = pictures.is_finished() && sounds.as_ref().is_none_or(|s| s.is_finished()) && over();
            if stop.load(Ordering::Relaxed) || gave_up {
                end = Err("it was stopped".into());
                break;
            }
        }
        if end.is_err() {
            stopped.store(true, Ordering::Relaxed);
            // Lets go of whoever waits for room.
            let _ = new.set_state(gst::State::Null);
        }
        let parts = [Some(pictures), sounds].into_iter().flatten().map(|t| t.join().unwrap_or_else(|_| Err("a part of it failed".into())));
        let parts: Vec<_> = parts.collect();
        end.and(parts.into_iter().collect::<Result<(), No>>())
    })?;
    Ok(ending)
}

fn pipeline(line: &str) -> Result<gst::Pipeline, No> {
    gst::parse::launch(line)?.downcast::<gst::Pipeline>().map_err(|_| "no pipeline".into())
}

fn named(line: &gst::Pipeline, name: &str) -> Result<gst::Element, No> {
    line.by_name(name).ok_or_else(|| "a part of GStreamer is missing".into())
}

fn uri(file: &Path) -> Result<String, No> {
    Ok(gst::glib::filename_to_uri(file.canonicalize()?, None)?.into())
}

/// Wait until it has what it needs to go on.
fn ready(line: &gst::Pipeline, stop: &AtomicBool) -> Result<(), No> {
    let bus = line.bus().ok_or("no bus")?;
    for _ in 0..400 {
        if stop.load(Ordering::Relaxed) {
            return Err("it was stopped".into());
        }
        let Some(m) = bus.timed_pop_filtered(gst::ClockTime::from_mseconds(50), &[gst::MessageType::AsyncDone, gst::MessageType::Error]) else { continue };
        return match m.view() {
            gst::MessageView::Error(e) => Err(e.error().to_string().into()),
            _ => Ok(()),
        };
    }
    Err("it takes too long".into())
}

/// Is there a sound in it?
fn hears(file: &Path, stop: &AtomicBool) -> Result<bool, No> {
    let line = pipeline("uridecodebin name=from ! fakesink")?;
    let _end = End(line.clone());
    let from = named(&line, "from")?;
    from.set_property("uri", uri(file)?);
    let (send, all) = mpsc::channel();
    from.connect_no_more_pads(move |_| send.send(()).unwrap_or(()));
    line.set_state(gst::State::Paused)?;
    let bus = line.bus().ok_or("no bus")?;
    for _ in 0..400 {
        if all.recv_timeout(Duration::from_millis(50)).is_ok() {
            return Ok(from.src_pads().iter().any(|p| p.current_caps().or_else(|| Some(p.query_caps(None))).is_some_and(|c| c.structure(0).is_some_and(|s| s.name().starts_with("audio/")))));
        }
        if let Some(m) = bus.pop_filtered(&[gst::MessageType::Error])
            && let gst::MessageView::Error(e) = m.view()
        {
            return Err(e.error().to_string().into());
        }
        if stop.load(Ordering::Relaxed) {
            return Err("it was stopped".into());
        }
    }
    Err("it takes too long".into())
}

fn pull(from: &AppSink, stop: &AtomicBool) -> Result<Option<gst::Sample>, No> {
    pull_while(from, &|| stop.load(Ordering::Relaxed))
}

/// The next piece, or `None` at the end.
fn pull_while(from: &AppSink, over: &dyn Fn() -> bool) -> Result<Option<gst::Sample>, No> {
    loop {
        if over() {
            return Err("it was stopped".into());
        }
        match from.try_pull_sample(gst::ClockTime::from_mseconds(100)) {
            Some(s) => return Ok(Some(s)),
            None if from.is_eos() => return Ok(None),
            None => {}
        }
    }
}

/// The same piece, or new bytes, at its time in the new video.
fn moved(s: &gst::Sample, bytes: Option<Vec<u8>>) -> Option<gst::Buffer> {
    let old = s.buffer()?;
    let time = s.segment()?.downcast_ref::<gst::ClockTime>()?.to_running_time(old.pts()?)?;
    let mut new = bytes.map_or_else(|| old.copy(), gst::Buffer::from_mut_slice);
    let b = new.make_mut();
    b.set_pts(time);
    b.set_dts(None);
    b.set_duration(old.duration());
    Some(new)
}

fn size(caps: &gst::Caps) -> Result<(u32, u32), No> {
    let s = caps.structure(0).ok_or("no size")?;
    Ok((s.get::<i32>("width")?.try_into()?, s.get::<i32>("height")?.try_into()?))
}

fn painted(s: &gst::Sample, paint: Option<Paint>) -> Result<(gst::Buffer, gst::Caps), No> {
    let caps = s.caps().ok_or("no size")?.to_owned();
    let none = "a picture without a time";
    let Some(paint) = paint else { return Ok((moved(s, None).ok_or(none)?, caps)) };
    let (w, h) = size(&caps)?;
    let line = w as usize * 3;
    let map = s.buffer().ok_or("no picture")?.map_readable()?;
    // GStreamer fills each line up to a multiple of four.
    let rows = map.chunks(line.next_multiple_of(4)).take(h as usize);
    let tight: Vec<u8> = rows.flat_map(|r| &r[..line.min(r.len())]).copied().collect();
    let (nw, nh, rgb) = paint(w, h, &tight);
    // Videos have even sides.
    let (ew, eh) = (nw / 2 * 2, nh / 2 * 2);
    if ew == 0 || eh == 0 || rgb.len() != (nw * nh * 3) as usize {
        return Err("there is nothing left of the picture".into());
    }
    let long = ew as usize * 3;
    let mut out = Vec::with_capacity(long.next_multiple_of(4) * eh as usize);
    for r in rgb.chunks(nw as usize * 3).take(eh as usize) {
        out.extend(&r[..long]);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let mut new = caps.clone();
    let c = new.make_mut();
    c.set("width", ew as i32);
    c.set("height", eh as i32);
    Ok((moved(s, Some(out)).ok_or(none)?, new))
}

/// Write into an MP4 when it was taken: without that, it's from today.
fn stamp(file: &Path, when: i64) -> std::io::Result<()> {
    let mut f = OpenOptions::new().read(true).write(true).open(file)?;
    // Seconds since 1904.
    let when = u64::try_from(when + 2_082_844_800).unwrap_or(0);
    let mut end = f.seek(SeekFrom::End(0))?;
    let mut at = 0;
    while at + 8 <= end {
        f.seek(SeekFrom::Start(at))?;
        let mut head = [0; 16];
        let n = f.read(&mut head)?;
        let short = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let long = if short == 1 && n == 16 { u64::from_be_bytes(head[8..].try_into().unwrap_or_default()) } else { short };
        match &head[4..8] {
            // It's inside this one.
            b"moov" => {
                end = at + long;
                at += 8;
            }
            b"mvhd" => {
                f.seek(SeekFrom::Start(at + 12))?;
                // Created and changed, in the size that this version has.
                return if head[8] == 1 {
                    f.write_all(&[when.to_be_bytes(), when.to_be_bytes()].concat())
                } else {
                    let w = u32::try_from(when).unwrap_or(0).to_be_bytes();
                    f.write_all(&[w, w].concat())
                };
            }
            _ if long < 8 => break,
            _ => at += long,
        }
    }
    Ok(())
}
