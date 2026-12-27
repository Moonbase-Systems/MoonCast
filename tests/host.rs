//! Starts the built program and plays Bridge: the messages of the standard on stdin and stdout, and
//! a small HTTP server with made-up camera pictures. Real time, so each test takes seconds.

mod support;

use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::{Host, LOUD, QUIET};

#[test]
fn handshake_status_unknown_messages_and_the_end_of_stdin() {
    let host = Host::start();
    host.send(&json!({ "type": "hello", "api": 1, "bridge": { "version": "0.4.0" }, "new": true }));
    let ready = host.expect("ready", 2000, |m| m["type"] == "ready");
    assert_eq!(ready, json!({ "type": "ready", "api": 1 }));
    // Status flows before there is a document.
    let status = |m: &Value| m["type"] == "status";
    host.expect("status", 1000, status);
    host.send(&json!({ "type": "something.new", "x": 1 }));
    host.send_raw("this is not JSON");
    host.send(&json!({ "type": "state" }));
    let started = Instant::now();
    let mut last = Instant::now();
    let mut count = 0;
    while started.elapsed() < Duration::from_secs(3) {
        host.expect("status", 1000, status);
        assert!(
            last.elapsed() < Duration::from_millis(1000),
            "a gap in the sign of life"
        );
        last = Instant::now();
        count += 1;
    }
    assert!((10..=17).contains(&count), "about five a second: {count}");
    let code = host.close(Duration::from_secs(1));
    assert_eq!(code, Some(0));
}

#[test]
fn two_microphones_drive_the_program() {
    // A short hold: otherwise both count as speaking when one takes over, and the wide shot comes
    // in between (see the unit test of the handover).
    let mut host = Host::studio(&json!({ "minShotMs": 1000, "speaker.holdMs": 200 }));
    host.mode("auto");
    host.speak(LOUD, QUIET);
    let next = host.expect("next to Anna", 3000, |m| m["type"] == "next");
    assert_eq!(next["sceneId"], "scene-anna");
    // 500 of the 1000 ms have passed, give or take a tick.
    let in_ms = next["inMs"].as_u64().expect("inMs");
    assert!((400..=500).contains(&in_ms), "{in_ms}");
    assert_eq!(
        next["reason"],
        json!({ "code": "speaker", "personId": "person-anna", "cameraId": "camera-1" })
    );
    let announced = Instant::now();
    let cut = host.cut(3000);
    assert_eq!((&cut["sceneId"], &cut["next"]), (&json!("scene-anna"), &next["id"]));
    assert!(
        announced.elapsed() >= Duration::from_millis(350),
        "{:?}",
        announced.elapsed()
    );
    host.accept("scene-anna");

    let status = host.expect("scores", 2000, |m| {
        m["type"] == "status" && m["scores"][0]["score"].as_f64().is_some_and(|score| score > 0.9)
    });
    assert_eq!(status["scores"].as_array().map(Vec::len), Some(3));
    assert_eq!(status["scores"][0]["contributions"][0]["tool"], "speaker");
    assert!(status["signals"].as_array().is_some_and(|signals| {
        signals
            .iter()
            .any(|s| s["kind"] == "speaking" && s["subject"] == json!({ "type": "person", "id": "person-anna" }))
    }));

    // Marek takes over, after the shortest shot.
    let changed = Instant::now();
    host.speak(QUIET, LOUD);
    let cut = host.cut_to("scene-marek", 8000);
    assert!(
        changed.elapsed() >= Duration::from_millis(900),
        "{:?}",
        changed.elapsed()
    );
    assert_eq!(cut["reason"]["personId"], "person-marek");
    host.accept("scene-marek");

    // Silence: the wide shot.
    host.speak(QUIET, QUIET);
    let cut = host.cut_to("scene-wide", 8000);
    assert_eq!(cut["reason"]["code"], "silence_wide");
    host.accept("scene-wide");
}

#[test]
fn no_cut_without_can_cut_and_the_operators_pick_is_respected() {
    let mut host = Host::studio(&json!({ "minShotMs": 500, "operatorHoldMs": 3000 }));
    host.speak(LOUD, QUIET);
    // Manual: scores, no cut, no announcement.
    host.never("a cut in manual", 1500, |m| m["type"] == "cut" || m["type"] == "next");
    host.mode("auto");
    host.cut_to("scene-anna", 3000);
    host.accept("scene-anna");
    host.pick("scene-marek");
    let picked = Instant::now();
    host.never("a cut over the operator's pick", 2500, |m| m["type"] == "cut");
    host.cut_to("scene-anna", 3000);
    assert!(
        picked.elapsed() >= Duration::from_millis(3000),
        "{:?}",
        picked.elapsed()
    );
    host.accept("scene-anna");
}

#[test]
fn a_cancelled_announcement_is_dropped() {
    let mut host = Host::studio(&json!({ "minShotMs": 500, "cutDelayMs": 2000, "operatorHoldMs": 3000 }));
    host.mode("auto");
    host.speak(LOUD, QUIET);
    let next = host.expect("next", 3000, |m| m["type"] == "next" && m["sceneId"] == "scene-anna");
    host.send(&json!({ "type": "next.cancelled", "id": next["id"] }));
    let cancelled = Instant::now();
    host.never("the cancelled scene", 2500, |m| {
        m["sceneId"] == "scene-anna" && m["type"] != "status"
    });
    host.expect("proposed again", 3000, |m| {
        m["type"] == "next" && m["sceneId"] == "scene-anna"
    });
    assert!(cancelled.elapsed() >= Duration::from_millis(2900));
}

#[test]
fn a_covered_lens_takes_the_program_away() {
    let mut host = Host::studio(&json!({ "minShotMs": 500 }));
    host.mode("auto");
    host.speak(LOUD, QUIET);
    host.cut_to("scene-anna", 3000);
    host.accept("scene-anna");
    host.expect("the pictures are read", 3000, |m| {
        m["signals"]
            .as_array()
            .is_some_and(|s| s.iter().any(|s| s["kind"] == "occluded"))
    });
    host.cover("camera-1", true);
    let cut = host.cut_to("scene-wide", 6000);
    assert_eq!(
        cut["reason"],
        json!({ "code": "camera_occluded", "cameraId": "camera-1" })
    );
    host.accept("scene-wide");
    host.cover("camera-1", false);
    host.cut_to("scene-anna", 8000);
    host.accept("scene-anna");
    assert!(host.requests() > 10);
}

#[test]
fn a_settings_change_takes_effect() {
    let mut host = Host::studio(&json!({ "speaker.thresholdDb": -10 }));
    host.mode("auto");
    // -20 dB is below the threshold: silence, and the wide shot is already on Program.
    host.speak(LOUD, QUIET);
    host.never("a cut below the threshold", 1500, |m| {
        m["type"] == "cut" || m["type"] == "next"
    });
    host.settings(&json!({ "speaker.thresholdDb": -40, "cutDelayMs": 0 }));
    host.cut_to("scene-anna", 3000);
}
