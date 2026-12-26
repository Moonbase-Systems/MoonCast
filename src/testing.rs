//! Helpers of the unit tests.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::config::Config;
use crate::protocol::{Channel, Levels};
use crate::stage::{Camera, Microphone, Scene, Shot, Stage};
use crate::tools::occlusion::Grey;

pub(crate) fn levels(channels: &[(&str, f64)]) -> Levels {
    Levels {
        channels: channels
            .iter()
            .map(|&(channel_id, rms_db)| Channel {
                channel_id: channel_id.to_owned(),
                rms_db: Some(rms_db),
            })
            .collect(),
    }
}

/// The default settings with some keys changed.
pub(crate) fn set(values: &[(&str, Value)]) -> Config {
    Config::read(|key| values.iter().find(|(k, _)| *k == key).map(|(_, value)| value.clone()))
}

/// The speaker tool without attack and overlap, with the old bleed margin: a single reading counts
/// at once. For scenarios about something else than how speech is detected.
pub(crate) fn immediate<'a>(values: &[(&'a str, Value)]) -> Vec<(&'a str, Value)> {
    let fixed = [
        ("speaker.attackMs", Value::from(0)),
        ("speaker.overlapMs", Value::from(0)),
        ("speaker.crosstalkDb", Value::from(12)),
    ];
    // `set` takes the first of equal keys, so the given values win.
    values.iter().cloned().chain(fixed).collect()
}

/// A 64x36 grey picture.
pub(crate) fn grey(f: impl Fn(u32, u32) -> u8) -> Grey {
    let (width, height) = (64, 36);
    Grey {
        width,
        height,
        luma: (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| f(x, y))
            .collect(),
    }
}

pub(crate) fn camera(id: &str, shot: Shot, priority: u8, people: &[&str]) -> Camera {
    Camera {
        id: id.to_owned(),
        shot,
        priority,
        people: people.iter().map(|&person| person.to_owned()).collect(),
        frame_url: Some(format!("http://127.0.0.1:1/{id}.rgba")),
    }
}

pub(crate) fn scene(id: &str, cameras: Vec<Camera>) -> Scene {
    Scene {
        id: id.to_owned(),
        people: cameras
            .iter()
            .flat_map(|camera| camera.people.iter().cloned())
            .collect(),
        cameras,
    }
}

/// `scene-anna`, `scene-marek` and `scene-wide`, with two microphones.
pub(crate) fn stage_two_people() -> Stage {
    let wide = camera("camera-3", Shot::Wide, 3, &["anna", "marek"]);
    Stage {
        project_id: Some("project-1".to_owned()),
        scenes: vec![
            scene("scene-anna", vec![camera("camera-1", Shot::Close, 4, &["anna"])]),
            scene("scene-marek", vec![camera("camera-2", Shot::Close, 4, &["marek"])]),
            scene("scene-wide", vec![wide]),
        ],
        microphones: ["anna", "marek"]
            .into_iter()
            .map(|person| Microphone {
                channel_id: format!("ch-{person}"),
                person_id: person.to_owned(),
            })
            .collect(),
        people: BTreeSet::from(["anna".to_owned(), "marek".to_owned()]),
    }
}
