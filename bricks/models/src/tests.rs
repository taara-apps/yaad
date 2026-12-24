use std::os::unix::fs::PermissionsExt;

use super::*;

const SOON: Duration = Duration::from_secs(5);
static GO: AtomicBool = AtomicBool::new(false);

fn pack(dir: &Path, id: &str, card: &str, files: &[(&str, &str)]) -> PathBuf {
    let d = dir.join(id);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("model.json"), card).unwrap();
    for (name, text) in files {
        fs::write(d.join(name), text).unwrap();
        fs::set_permissions(d.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    d
}

const CARD: &str = r#"{"protocol": 1, "name": "Test", "does": ["tags", "caption"], "run": "run"}"#;
const ECHO: &str = r#"#!/bin/sh
n=0
while read -r line; do n=$((n+1))
echo "{\"id\": $n, \"ok\": true, \"data\": {\"tags\": [\"Dog\", \" dog \", \"\", \"Beach\"], \"caption\": \"A dog\"}}"
done
"#;

#[test]
fn installs_asks_and_removes() {
    let d = tempfile::tempdir().unwrap();
    let from = pack(d.path(), "my-model", CARD, &[("run", ECHO)]);
    let models = d.path().join("models");
    let p = install(&from, &models).unwrap();
    assert!(p.dir.starts_with(models.canonicalize().unwrap()) && p.is_program());
    let mut s = Session::open(&p, 1).unwrap();
    for _ in 0..2 {
        let a = s.look(Path::new("/x.jpg"), SOON, &GO).unwrap();
        assert_eq!((a.tags, a.caption.as_str()), (vec!["Dog".into(), "Beach".into()], "A dog"));
    }
    install(&from, &models).unwrap();
    assert_eq!(installed(&models).0.len(), 1);
    remove("my-model", &models).unwrap();
    assert!(installed(&models).0.is_empty() && from.exists());
    assert!(remove("..", &models).is_err());
}

#[test]
fn a_model_that_fails_hangs_or_stops_is_an_error() {
    let d = tempfile::tempdir().unwrap();
    let ask = |id: &str, run: &str| {
        let dir = pack(d.path(), id, CARD, &[("run", run)]);
        let mut s = Session::open(&Pack::read(&dir).unwrap(), 1).unwrap();
        s.look(Path::new("/x.jpg"), Duration::from_millis(400), &GO).unwrap_err()
    };
    assert_eq!(ask("hangs", "#!/bin/sh\nexec sleep 60\n"), "The model took too long.");
    assert_eq!(ask("stops", "#!/bin/sh\nread -r l\nexit 1\n"), "The model stopped.");
    assert!(ask("babbles", "#!/bin/sh\nread -r l\necho hello\n").contains("mistake"));
    assert_eq!(
        ask("fails", "#!/bin/sh\nread -r l\necho '{\"id\":1,\"ok\":false,\"error\":\"No memory\"}'\n"),
        "No memory"
    );
}

#[test]
fn says_what_is_wrong_with_a_folder() {
    let d = tempfile::tempdir().unwrap();
    let bad = |id: &str, card: &str| Pack::read(&pack(d.path(), id, card, &[])).unwrap_err();
    assert!(bad("no name", CARD).contains("name"));
    assert!(bad("no-run", CARD).contains("run"));
    assert!(bad("newer", &CARD.replace(": 1,", ": 9,")).contains("version 9"));
    assert!(bad("outside", &CARD.replace("\"run\": \"run\"", "\"run\": \"../../bin/sh\"")).contains("folder"));
    assert!(bad("broken", "{").contains("mistake"));
}

/// A tiny model (scripts/make-test-model.py): how much red, green and blue.
#[cfg(feature = "onnx")]
#[test]
fn runs_an_onnx_file() {
    let d = tempfile::tempdir().unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/mostly");
    let mut s = Session::open(&Pack::read(&dir).unwrap(), 1).unwrap();
    for (rgb, tag) in [([250, 10, 10], "Reddish"), ([10, 10, 250], "Bluish")] {
        let p = d.path().join("a.png");
        image::RgbImage::from_pixel(40, 20, image::Rgb(rgb)).save(&p).unwrap();
        assert_eq!(s.look(&p, SOON, &GO).unwrap().tags, [tag]);
    }
}

#[cfg(feature = "onnx")]
#[test]
fn a_network_reads_pictures_of_any_size() {
    let file = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/mostly")).unwrap();
    let file = file.map(|f| f.unwrap().path()).find(|f| f.extension().is_some_and(|e| e == "onnx")).unwrap();
    let mut n = crate::Net::any_size(&file, 1).unwrap();
    for (h, w) in [(8, 8), (24, 40)] {
        let out = n.run([1, 3, h, w], vec![0.5; 3 * h * w]).unwrap();
        assert_eq!(out[0].1.len(), 3);
    }
}
