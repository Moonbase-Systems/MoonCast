//! The plugin's view of the studio, read from a `stage` message.

use std::collections::BTreeSet;

use crate::protocol::StageMessage;

/// Kind of shot of a camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shot {
    Close,
    Medium,
    Wide,
    Unknown,
}

/// A studio camera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Camera {
    pub id: String,
    pub shot: Shot,
    /// 1..=5.
    pub priority: u8,
    /// People the camera shows (only people that exist).
    pub people: Vec<String>,
    /// Where its pictures are, `None` when Bridge does not serve them.
    pub frame_url: Option<String>,
}

impl Camera {
    /// A close-up or medium shot of at least one person: a face should be in the picture.
    pub fn wants_face(&self) -> bool {
        matches!(self.shot, Shot::Close | Shot::Medium) && !self.people.is_empty()
    }
}

/// An available scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    pub id: String,
    pub people: BTreeSet<String>,
    /// The studio cameras the scene shows, in studio order.
    pub cameras: Vec<Camera>,
}

/// A microphone with a person and a channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Microphone {
    pub channel_id: String,
    pub person_id: String,
}

/// What the director sees of the document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stage {
    pub project_id: Option<String>,
    pub people: BTreeSet<String>,
    pub microphones: Vec<Microphone>,
    pub scenes: Vec<Scene>,
}

impl Stage {
    pub fn from_message(message: &StageMessage) -> Self {
        let people: BTreeSet<String> = message.people.iter().map(|person| person.id.clone()).collect();
        let known = |ids: &[String]| -> Vec<String> { ids.iter().filter(|id| people.contains(*id)).cloned().collect() };
        let cameras: Vec<Camera> = message
            .cameras
            .iter()
            .map(|camera| Camera {
                id: camera.id.clone(),
                shot: match camera.shot.as_str() {
                    "close" => Shot::Close,
                    "medium" => Shot::Medium,
                    "wide" => Shot::Wide,
                    _ => Shot::Unknown,
                },
                priority: priority(camera.priority),
                people: known(&camera.person_ids),
                frame_url: camera.frame_url.clone(),
            })
            .collect();
        let microphones = message
            .microphones
            .iter()
            .filter_map(|microphone| {
                let person_id = microphone.person_id.clone().filter(|id| people.contains(id))?;
                Some(Microphone {
                    channel_id: microphone.channel_id.clone()?,
                    person_id,
                })
            })
            .collect();
        let scenes = message
            .scenes
            .iter()
            .map(|scene| Scene {
                id: scene.id.clone(),
                people: known(&scene.person_ids).into_iter().collect(),
                cameras: cameras
                    .iter()
                    .filter(|camera| scene.camera_ids.contains(&camera.id))
                    .cloned()
                    .collect(),
            })
            .collect();
        Self {
            project_id: message.project.as_ref().map(|project| project.id.clone()),
            people,
            microphones,
            scenes,
        }
    }

    pub fn scene(&self, id: &str) -> Option<&Scene> {
        self.scenes.iter().find(|scene| scene.id == id)
    }

    /// Every camera of an available scene that has pictures, once each.
    pub fn watched_cameras(&self) -> Vec<&Camera> {
        let mut seen = BTreeSet::new();
        self.scenes
            .iter()
            .flat_map(|scene| &scene.cameras)
            .filter(|camera| camera.frame_url.is_some() && seen.insert(camera.id.as_str()))
            .collect()
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 1..=5 first"
)]
fn priority(value: Option<f64>) -> u8 {
    value
        .filter(|value| value.is_finite())
        .map_or(3, |value| value.clamp(1.0, 5.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_stage_message_is_read() {
        let message: StageMessage = serde_json::from_value(json!({
            "project": { "id": "p", "name": "Podcast" },
            "people": [{ "id": "anna", "name": "Anna" }],
            "cameras": [
                { "id": "c1", "shot": "close", "priority": 9, "personIds": ["anna", "gone"], "frameUrl": null },
                { "id": "c2", "shot": "drone", "priority": 2, "personIds": [], "frameUrl": "http://127.0.0.1:1/c2.rgba" }
            ],
            "microphones": [
                { "channelId": "ch", "personId": "anna" },
                { "channelId": "other", "personId": null }
            ],
            "scenes": [{ "id": "s", "cameraIds": ["c2", "c1"], "personIds": ["anna"] }]
        }))
        .expect("stage");
        let stage = Stage::from_message(&message);
        assert_eq!(stage.microphones.len(), 1);
        let cameras = &stage.scenes[0].cameras;
        assert_eq!(
            (cameras[0].id.as_str(), cameras[0].priority, cameras[0].shot),
            ("c1", 5, Shot::Close)
        );
        assert_eq!(cameras[0].people, ["anna"]);
        assert_eq!(cameras[1].shot, Shot::Unknown);
        assert_eq!(stage.watched_cameras().len(), 1);
    }
}
