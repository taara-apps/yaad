//! Takes a picture out of a video, and says how large and how long it is.
//! GStreamer does the work, with what is on the computer. A broken video can
//! make a decoder crash or wait for ever: call this in a program of its own.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gst::prelude::*;

pub struct Look {
    /// Upright, as it is shown.
    pub width: u32,
    pub height: u32,
    pub seconds: f64,
    /// Its picture: width, height, and three bytes for each pixel.
    pub picture: (u32, u32, Vec<u8>),
}

mod cut;

pub use cut::{Paint, Plan, cut};

/// Starts GStreamer, without the parts that reach other computers. A file can
/// be named like a video and be a list of web addresses: GStreamer would go
/// there, and whoever made it would see who looks. Call this before anything
/// else in the program uses GStreamer.
pub fn ready() -> Result<(), String> {
    static DONE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    let start = || {
        gst::init().map_err(|e| e.to_string())?;
        let all = gst::Registry::get();
        for f in all.features(gst::ElementFactory::static_type()) {
            if f.downcast_ref::<gst::ElementFactory>().is_some_and(goes_out) {
                all.remove_feature(&f);
            }
        }
        Ok(())
    };
    DONE.get_or_init(start).clone()
}

fn goes_out(f: &gst::ElementFactory) -> bool {
    let kind = f.metadata("klass").unwrap_or_default();
    // Those with an address other than a file's: http, rtsp, smb and more.
    let here = |p: &str| ["file", "fd", "data", "appsrc"].contains(&p);
    let from = f.uri_type() == gst::URIType::Src && !f.uri_protocols().iter().all(|p| here(p));
    from || kind.contains("Adaptive") || kind.contains("Network")
}

/// The first picture, or a later one if that is only dark, with at most `size`
/// pixels on its long side.
pub fn look(path: &Path, size: u32, patience: Duration) -> Result<Look, String> {
    see(path, size, None, patience)
}

/// The picture at this second.
pub fn still(path: &Path, size: u32, at: f64, patience: Duration) -> Result<Look, String> {
    see(path, size, Some(at), patience)
}

fn see(path: &Path, size: u32, at: Option<f64>, patience: Duration) -> Result<Look, String> {
    let bad = |e: &dyn std::fmt::Display| e.to_string();
    ready()?;
    let until = Instant::now() + patience;
    // Made small first: turning and changing the colours is less work then.
    let line = gst::parse::launch(&format!(
        "uridecodebin name=from \
         ! videoconvert name=into ! videoscale \
         ! video/x-raw,width=[1,{size}],height=[1,{size}],pixel-aspect-ratio=1/1 \
         ! videoflip video-direction=auto ! videoconvert \
         ! appsink name=to sync=false max-buffers=1 caps=video/x-raw,format=RGB"
    ))
    .map_err(|e| bad(&e))?
    .downcast::<gst::Pipeline>()
    .map_err(|_| "no pipeline")?;
    let _end = End(line.clone());
    let part = |name| line.by_name(name).ok_or("a part of GStreamer is missing");
    let (from, into) = (part("from")?, part("into")?);
    let sink = part("to")?.downcast::<gst_app::AppSink>().map_err(|_| "no way out")?;
    let path = path.canonicalize().map_err(|e| bad(&e))?;
    from.set_property("uri", gst::glib::filename_to_uri(path, None).map_err(|e| bad(&e))?.as_str());
    // A video with nothing to see would keep it waiting.
    let blind = Arc::new(AtomicBool::new(false));
    let (is, pad) = (blind.clone(), into.static_pad("sink").ok_or("no way in")?);
    let seen = pad.clone();
    from.connect_no_more_pads(move |_| is.store(!seen.is_linked(), Ordering::Relaxed));

    let bus = line.bus().ok_or("no bus")?;
    let wait = || {
        while Instant::now() < until {
            use gst::MessageView::{AsyncDone, Error};
            if blind.load(Ordering::Relaxed) {
                return Err("there is no picture in it".to_owned());
            }
            let Some(m) = bus.timed_pop(gst::ClockTime::from_mseconds(50)) else { continue };
            match m.view() {
                AsyncDone(_) => return Ok(()),
                Error(e) => return Err(e.error().to_string()),
                _ => {}
            }
        }
        Err("it takes too long".to_owned())
    };
    line.set_state(gst::State::Paused).map_err(|e| bad(&e)).or_else(|e| wait().and(Err(e)))?;
    wait()?;
    let long = line.query_duration::<gst::ClockTime>();
    let mut picture = shot(&sink)?;
    if let Some(at) = at {
        // The very end has no picture.
        let last = long.map_or(at, |l| l.mseconds() as f64 / 1000.0 - 0.1);
        let to = gst::ClockTime::from_mseconds((at.clamp(0.0, last.max(0.0)) * 1000.0) as u64);
        if line.seek_simple(gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, to).is_ok() && wait().is_ok() {
            picture = shot(&sink)?;
        }
    } else if dark(&picture.2)
        && let Some(long) = long
    {
        let flags = gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT | gst::SeekFlags::SNAP_AFTER;
        if line.seek_simple(flags, long / 3).is_ok()
            && wait().is_ok()
            && let Ok(later) = shot(&sink)
            && !dark(&later.2)
        {
            picture = later;
        }
    }
    let caps = pad.current_caps().ok_or("it has no size")?;
    let caps = caps.structure(0).ok_or("it has no size")?;
    let side = |name| caps.get::<i32>(name).ok().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0).ok_or("it has no size");
    let (mut width, mut height) = (side("width")?, side("height")?);
    if let Ok(p) = caps.get::<gst::Fraction>("pixel-aspect-ratio") {
        width = (f64::from(width) * f64::from(p.numer()) / f64::from(p.denom().max(1))).round() as u32;
    }
    if (width > height) != (picture.0 > picture.1) && picture.0 != picture.1 {
        std::mem::swap(&mut width, &mut height);
    }
    Ok(Look { width, height, seconds: long.map_or(0.0, |l| l.mseconds() as f64 / 1000.0), picture })
}

struct End(gst::Pipeline);

impl Drop for End {
    fn drop(&mut self) {
        let _ = self.0.set_state(gst::State::Null);
    }
}

fn shot(to: &gst_app::AppSink) -> Result<(u32, u32, Vec<u8>), String> {
    let s = to.try_pull_preroll(gst::ClockTime::from_seconds(5)).ok_or("there is no picture in it")?;
    let caps = s.caps().and_then(|c| c.structure(0)).ok_or("no size")?;
    let side = |name| caps.get::<i32>(name).ok().and_then(|n| usize::try_from(n).ok()).ok_or("no size");
    let (w, h) = (side("width")?, side("height")?);
    let map = s.buffer().and_then(|b| b.map_readable().ok()).ok_or("no picture")?;
    // GStreamer fills each line up to a multiple of four.
    let line = (w * 3).next_multiple_of(4);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        rgb.extend(map.get(y * line..y * line + w * 3).ok_or("too few pixels")?);
    }
    Ok((w as u32, h as u32, rgb))
}

/// Nearly black, as many films begin.
fn dark(rgb: &[u8]) -> bool {
    rgb.iter().map(|b| u64::from(*b)).sum::<u64>() < 24 * rgb.len() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two seconds of black, then two of green, 300 pixels wide.
    fn film(at: &Path) -> bool {
        ready().unwrap();
        let line = gst::parse::launch(&format!(
            "concat name=c ! videoconvert ! jpegenc ! avimux ! filesink location={} \
             videotestsrc pattern=black num-buffers=20 ! video/x-raw,width=300,height=200,framerate=10/1 ! c. \
             videotestsrc pattern=green num-buffers=20 ! video/x-raw,width=300,height=200,framerate=10/1 ! c.",
            at.display()
        ));
        // Not every computer has the parts to make one.
        let Ok(line) = line else { return false };
        line.set_state(gst::State::Playing).unwrap();
        let end = line.bus().unwrap().timed_pop_filtered(
            gst::ClockTime::from_seconds(20),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        line.set_state(gst::State::Null).unwrap();
        end.is_some_and(|m| m.type_() == gst::MessageType::Eos)
    }

    #[test]
    fn takes_a_picture_that_shows_something() {
        let dir = std::env::temp_dir().join(format!("yaad-film-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (good, junk) = (dir.join("a film.avi"), dir.join("junk.mp4"));
        std::fs::write(&junk, b"hello").unwrap();
        if film(&good) {
            let l = look(&good, 90, Duration::from_secs(10)).unwrap();
            assert_eq!((l.width, l.height), (300, 200));
            assert!((l.seconds - 4.0).abs() < 0.2, "{}", l.seconds);
            let (w, h, rgb) = l.picture;
            assert_eq!((w, h, rgb.len()), (90, 60, 90 * 60 * 3));
            assert!(rgb[1] > 200 && rgb[0] < 60, "green, not black: {:?}", &rgb[..3]);
            let at = |s| still(&good, 90, s, Duration::from_secs(10)).unwrap().picture.2[1];
            assert!(at(0.5) < 30 && at(3.0) > 200 && at(99.0) > 200);

            // Half a second of black, half of green, with the pictures changed.
            let new = dir.join("new");
            let (steps, stop) = (std::cell::Cell::new(0), AtomicBool::new(false));
            let turn = |w: u32, h: u32, _: &[u8]| (h, w, vec![255; (w * h * 3) as usize]);
            let plan = Plan { from: 1.5, to: 2.5, paint: Some(&turn), taken: Some(1_700_000_000) };
            let made = cut(&good, &new, &plan, &stop, |_| steps.set(steps.get() + 1)).unwrap();
            let l = look(&made, 90, Duration::from_secs(10)).unwrap();
            assert_eq!((l.width, l.height), (200, 300));
            assert!((l.seconds - 1.0).abs() < 0.2 && steps.get() > 0 && l.picture.2[0] > 240, "{}", l.seconds);
            let plan = Plan { from: 1.0, to: 1.5, paint: None, taken: None };
            let made = cut(&good, &new, &plan, &stop, |_| ()).unwrap();
            assert!(dark(&look(&made, 90, Duration::from_secs(10)).unwrap().picture.2));
            stop.store(true, Ordering::Relaxed);
            assert!(cut(&good, &dir.join("stopped"), &plan, &stop, |_| ()).is_err());
            assert_eq!(std::fs::read_dir(&dir).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().starts_with("stopped")).count(), 0);
        }
        assert!(look(&junk, 90, Duration::from_secs(10)).is_err());
        assert!(look(&dir.join("none.mp4"), 90, Duration::from_secs(10)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_list_of_addresses_is_no_video() {
        let web = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        web.set_nonblocking(true).unwrap();
        let at = format!("http://{}", web.local_addr().unwrap());
        let d = std::env::temp_dir().join(format!("yaad-film-list-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let hls = format!("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n{at}/a.ts\n#EXT-X-ENDLIST\n");
        let dash = format!("<?xml version=\"1.0\"?><MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" mediaPresentationDuration=\"PT4S\"><BaseURL>{at}/</BaseURL><Period><AdaptationSet mimeType=\"video/mp4\"><Representation id=\"1\" bandwidth=\"1000\" codecs=\"avc1.4d401e\"><BaseURL>a.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>");
        for (name, text) in [("a.mp4", &hls), ("b.mov", &hls), ("c.mkv", &dash), ("d.webm", &dash)] {
            let file = d.join(name);
            std::fs::write(&file, text).unwrap();
            assert!(look(&file, 64, Duration::from_secs(4)).is_err());
        }
        std::fs::remove_dir_all(&d).unwrap();
        assert!(web.accept().is_err(), "nobody was asked");
        assert!(gst::ElementFactory::find("souphttpsrc").is_none() && gst::ElementFactory::find("filesrc").is_some());
    }
}
