use super::*;

const POINTS: [[f32; 2]; 5] = [[40.0, 40.0], [60.0, 40.0], [50.0, 50.0], [42.0, 60.0], [58.0, 60.0]];

fn face(x: f32, sure: f32) -> Face {
    Face { x, y: 0.0, width: 10.0, height: 10.0, sure, points: POINTS }
}

#[test]
fn a_face_is_found_once() {
    let found = once(vec![face(1.0, 0.7), face(0.0, 0.9), face(50.0, 0.8), face(f32::NAN, f32::NAN), Face { width: f32::INFINITY, ..face(0.0, 1.0) }]);
    assert_eq!(found, [face(0.0, 0.9), face(50.0, 0.8)]);
}

#[test]
fn reads_what_yunet_says() {
    let rgb = [10, 20, 30].repeat(40 * 20);
    let p = Picture { rgb: &rgb, width: 40, height: 20 };
    let sheet = Sheet::of(p);
    assert_eq!((sheet.width, sheet.height), (64, 32));
    let n = sheet.numbers(p);
    assert_eq!((n.len(), n[0], n[39], n[40], n[64 * 32 * 2]), (3 * 64 * 32, 30.0, 30.0, 0.0, 10.0));
    // One face, in the second place of the largest step.
    let answer = |name: &str| {
        let (what, step) = name.split_once('_').unwrap();
        let places = 64 * 32 / step.parse::<usize>().unwrap().pow(2);
        let each = match what {
            "bbox" => 4,
            "kps" => 10,
            _ => 1,
        };
        let mut v = vec![0.0; places * each];
        if step == "32" {
            match what {
                "bbox" => v[4..8].copy_from_slice(&[0.5, 0.5, 0.0, 0.0]),
                "kps" => v[10] = 0.25,
                _ => v[1] = 1.0,
            }
        }
        v
    };
    let all: std::collections::HashMap<String, Vec<f32>> =
        ["cls", "obj", "bbox", "kps"].iter().flat_map(|w| [8, 16, 32].map(|s| format!("{w}_{s}"))).map(|n| (n.clone(), answer(&n))).collect();
    let found = sheet.faces(|n| all.get(n).map(|v| &v[..])).unwrap();
    assert_eq!(found.len(), 1);
    let f = &found[0];
    assert_eq!((f.x, f.y, f.width, f.height, f.sure, f.points[0]), (32.0, 0.0, 32.0, 32.0, 1.0, [40.0, 0.0]));
    assert!(sheet.faces(|_| Some(&[0.0])).unwrap_err().contains("cls_8"));
}

/// Paints a dot on each eye, turned and moved, and looks for them in the cut.
#[test]
fn the_eyes_are_always_in_the_same_place() {
    let (width, height) = (300, 300);
    for (turn, size) in [(0.0f32, 1.0f32), (0.6, 1.5), (-1.2, 0.8), (3.0, 2.0)] {
        let points = PLACES.map(|p| {
            let (x, y) = ((p[0] - 56.0) * size, (p[1] - 72.0) * size);
            [x * turn.cos() - y * turn.sin() + 150.0, x * turn.sin() + y * turn.cos() + 150.0]
        });
        let mut rgb = vec![0; width * height * 3];
        for (c, eye) in points[..2].iter().enumerate() {
            for i in 0..width * height {
                if ((i % width) as f32 - eye[0]).hypot((i / width) as f32 - eye[1]) < 4.0 {
                    rgb[i * 3 + c] = 255;
                }
            }
        }
        let face = cut(Picture { rgb: &rgb, width, height }, &points);
        assert_eq!(face.len(), CUT * CUT * 3);
        for (c, eye) in PLACES[..2].iter().enumerate() {
            let i = eye[1].round() as usize * CUT + eye[0].round() as usize;
            assert!(face[i * 3 + c] > 200, "turned {turn}, {size} as large");
        }
    }
}

fn near(angle: f32) -> Vec<f32> {
    unit(vec![angle.cos(), angle.sin()])
}

#[test]
fn the_same_person_is_one_group() {
    let faces = [near(0.0), near(0.1), near(1.4), near(1.5), near(0.05)];
    let known = |photos: [i64; 5], people: [Option<i64>; 5]| {
        let k: Vec<Known> = (0..5).map(|i| Known { photo: photos[i], numbers: &faces[i], person: people[i], ..Known::default() }).collect();
        group(&k, 0.9)
    };
    let g = known([1, 2, 3, 4, 5], [None; 5]);
    assert!(g[0] == g[1] && g[1] == g[4] && g[2] == g[3] && g[0] != g[2]);
    // Two faces in one photo are two people.
    let g = known([1, 1, 3, 4, 1], [None; 5]);
    assert!(g[0] != g[1] && g[1] != g[4] && g[0] != g[4]);
    // What a person said stays, and new faces join it.
    let g = known([1, 2, 3, 4, 5], [Some(7), Some(8), Some(7), None, None]);
    assert!(g[0] == g[2] && g[0] != g[1]);
    assert!(group(&[], 0.5).is_empty());
}

/// A row of faces, each like the next one, isn't one person.
#[test]
fn a_chain_is_not_a_person() {
    let faces: Vec<_> = (0..12).map(|i| near(i as f32 * 0.25)).collect();
    let k: Vec<Known> = faces.iter().enumerate().map(|(i, n)| Known { photo: i as i64, numbers: n, ..Known::default() }).collect();
    let g = group(&k, 0.9);
    assert!(g[0] != g[11] && g.iter().collect::<std::collections::HashSet<_>>().len() > 3);
}

#[test]
fn what_was_said_is_kept_in_mind() {
    let faces = [near(0.0), near(0.02), near(0.3), near(0.32)];
    let not = [7];
    let k = |i: usize, person, not| Known { photo: i as i64, numbers: &faces[i], person, said: false, not, before: None };
    // Alike, but somebody said that it isn't.
    let g = group(&[k(0, Some(7), &[]), k(1, None, &not)], 0.9);
    assert_ne!(g[0], g[1]);
    // Not alike enough: worth a question, unless it was answered.
    let some = [k(0, Some(7), &[]), k(2, None, &[]), k(3, None, &[])];
    let g = group(&some, 0.97);
    assert!(g[0] != g[1] && g[1] == g[2]);
    let ask = maybe(&some, &g, 0.9);
    assert_eq!((ask.len(), ask[0].0, ask[0].1), (1, g[1], 7));
    assert!(maybe(&some, &g, 0.96).is_empty());
    let some = [k(0, Some(7), &[]), k(2, None, &not)];
    assert!(maybe(&some, &group(&some, 0.97), 0.9).is_empty());
}

#[test]
fn new_faces_join_old_groups() {
    let faces = [near(0.0), near(0.4), near(0.2), near(1.5)];
    let k: Vec<Known> = (0..4)
        .map(|i| Known { photo: i as i64, numbers: &faces[i], before: (i < 2).then_some(5), ..Known::default() })
        .collect();
    let g = group(&k, 0.95);
    assert!(g[0] == g[1] && g[1] == g[2] && g[2] != g[3], "{g:?}");
}

#[test]
fn a_person_in_very_many_photos_is_one_group() {
    let faces: Vec<_> = (0..600).map(|i| near((i % 2) as f32 * 0.3 + i as f32 * 1e-5)).collect();
    let k: Vec<Known> = faces.iter().enumerate().map(|(i, n)| Known { photo: i as i64, numbers: n, ..Known::default() }).collect();
    let g = group(&k, 0.9);
    assert!(g.iter().all(|x| *x == g[0]));
}

#[test]
fn somebody_who_looks_different_in_each_photo_is_found() {
    // Two sides of one person, five faces each: the average is far from both.
    let faces: Vec<_> = (0..10).map(|i| near((i / 5) as f32 * 1.4 + i as f32 * 0.001)).chain([near(0.02), near(0.7)]).collect();
    let known = |said| {
        let one = |i: usize| Known { photo: i as i64, numbers: &faces[i], person: (i < 10).then_some(7), said: said && i < 10, ..Known::default() };
        group(&(0..12).map(one).collect::<Vec<_>>(), 0.9)
    };
    let g = known(true);
    assert!(g[10] == g[0] && g[11] != g[0], "like one side, and between the two");
    // Guesses bring nobody.
    assert_ne!(known(false)[10], g[0]);
}
