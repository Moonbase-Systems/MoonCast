//! The real face model and ONNX Runtime. Ignored by default: run `just test-model <picture>`.
//! `MOONBASE_FACE_DIR` is a `models` folder, `MOONBASE_FACE_IMAGE` a photo with a face.

mod support;

use std::path::PathBuf;
use std::time::Instant;

use moonbase_director_podcast::face_model::Detector;
use serde_json::json;
use support::Host;

fn variable(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set")))
}

/// A 16:9 piece from the top of the photo (5 % down), 320x180 RGBA, as a camera picture.
fn photo() -> Vec<u8> {
    let image = image::open(variable("MOONBASE_FACE_IMAGE"))
        .expect("the picture opens")
        .to_rgba8();
    let (w, h) = image.dimensions();
    let crop = (w * 9 / 16).min(h);
    let top = (h / 20).min(h - crop);
    let piece = image::imageops::crop_imm(&image, 0, top, w, crop).to_image();
    image::imageops::resize(&piece, 320, 180, image::imageops::FilterType::Triangle).into_raw()
}

#[test]
#[ignore = "needs the model and a photo"]
fn the_model_finds_the_face_and_none_in_grey() {
    let started = Instant::now();
    let mut detector = Detector::load(&variable("MOONBASE_FACE_DIR")).expect("the model loads");
    println!("load: {:?}", started.elapsed());
    let photo = photo();
    let faces = detector.detect(320, 180, &photo, 0.7).expect("a run");
    assert!(!faces.is_empty(), "no face found");
    println!("faces: {faces:?}");
    let grey = vec![128; 320 * 180 * 4];
    assert!(detector.detect(320, 180, &grey, 0.7).expect("a run").is_empty());
    let mut times: Vec<_> = (0..50)
        .map(|_| {
            let started = Instant::now();
            detector.detect(320, 180, &photo, 0.7).expect("a run");
            started.elapsed()
        })
        .collect();
    times.sort();
    println!("detect: median {:?}, slowest {:?}", times[25], times[49]);
}

/// The whole program with the model: it sees the face in the photo, loses it in a picture without
/// one and leaves the close-up.
#[test]
#[ignore = "needs the model and a photo"]
fn the_program_leaves_a_close_up_without_a_face() {
    let folder = support::folder("with-model");
    std::fs::create_dir_all(folder.join("models")).expect("folder");
    for file in std::fs::read_dir(variable("MOONBASE_FACE_DIR"))
        .expect("models")
        .flatten()
    {
        std::fs::copy(file.path(), folder.join("models").join(file.file_name())).expect("copy");
    }
    let mut host = Host::start_from(&support::program(), &folder);
    host.show(Some(photo()));
    host.open(&json!({ "minShotMs": 500 }));
    host.mode("auto");
    host.speak(support::LOUD, support::QUIET);
    host.cut_to("scene-anna", 5000);
    host.accept("scene-anna");
    let face = |value: f64| {
        move |m: &serde_json::Value| {
            m["signals"].as_array().is_some_and(|signals| {
                signals
                    .iter()
                    .any(|s| s["kind"] == "face_visible" && s["subject"]["id"] == "camera-1" && s["value"] == value)
            })
        }
    };
    host.expect("a visible face", 5000, face(1.0));
    // A checkerboard has no face, and it is not a covered lens.
    host.show(None);
    let cut = host.cut_to("scene-wide", 8000);
    assert_eq!(cut["reason"], json!({ "code": "face_missing", "cameraId": "camera-1" }));
}
