//! The messages of director-plugins API 1. Unknown message types and unknown keys are ignored.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The API this plugin speaks.
pub const API: u32 = 1;

/// A message from Bridge.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Hello(Hello),
    Stage(StageMessage),
    Settings(Settings),
    State(State),
    Levels(Levels),
    CutResult(CutResult),
    NextCancelled(NextCancelled),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Hello {
    pub api: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Project {
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StageMessage {
    pub project: Option<Project>,
    pub people: Vec<Person>,
    pub cameras: Vec<Camera>,
    pub microphones: Vec<Microphone>,
    pub scenes: Vec<Scene>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Person {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Camera {
    pub id: String,
    #[serde(default)]
    pub shot: String,
    pub priority: Option<f64>,
    #[serde(default)]
    pub person_ids: Vec<String>,
    pub frame_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Microphone {
    pub channel_id: Option<String>,
    pub person_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub id: String,
    #[serde(default)]
    pub camera_ids: Vec<String>,
    #[serde(default)]
    pub person_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub values: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub mode: String,
    #[serde(default)]
    pub paused: bool,
    pub can_cut: bool,
    pub program_scene_id: Option<String>,
    #[serde(default)]
    pub cause: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Levels {
    pub channels: Vec<Channel>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub channel_id: String,
    /// `null` (no number for silence) reads as silence.
    pub rms_db: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CutResult {
    pub scene_id: String,
    pub ok: bool,
    pub code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct NextCancelled {
    pub id: String,
}

fn read<T: DeserializeOwned>(value: Value, wrap: fn(T) -> Incoming) -> Result<Option<Incoming>, String> {
    serde_json::from_value(value)
        .map(|body| Some(wrap(body)))
        .map_err(|error| error.to_string())
}

/// Reads one line. `Ok(None)`: a type this plugin does not know.
pub fn parse(line: &str) -> Result<Option<Incoming>, String> {
    let value: Value = serde_json::from_str(line).map_err(|error| error.to_string())?;
    let Some(kind) = value.get("type").and_then(Value::as_str).map(str::to_owned) else {
        return Err("a message without a type".to_owned());
    };
    match kind.as_str() {
        "hello" => read(value, Incoming::Hello),
        "stage" => read(value, Incoming::Stage),
        "settings" => read(value, Incoming::Settings),
        "state" => read(value, Incoming::State),
        "levels" => read(value, Incoming::Levels),
        "cut.result" => read(value, Incoming::CutResult),
        "next.cancelled" => read(value, Incoming::NextCancelled),
        _ => Ok(None),
    }
    .map_err(|error| format!("{kind}: {error}"))
}

/// A message to Bridge.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Outgoing {
    Ready {
        api: u32,
    },
    Status {
        scores: Vec<Score>,
        signals: Vec<Signal>,
    },
    /// `id` `None` withdraws the announcement.
    Next {
        id: Option<String>,
        #[serde(rename = "sceneId", skip_serializing_if = "Option::is_none")]
        scene_id: Option<String>,
        #[serde(rename = "inMs", skip_serializing_if = "Option::is_none")]
        in_ms: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<Reason>,
    },
    Cut {
        #[serde(rename = "sceneId")]
        scene_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        next: Option<String>,
        reason: Reason,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reason {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub person_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    pub scene_id: String,
    pub score: f64,
    pub contributions: Vec<Contribution>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Contribution {
    pub tool: &'static str,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Signal {
    pub kind: &'static str,
    pub subject: Subject,
    pub value: f64,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct Subject {
    #[serde(rename = "type")]
    pub kind: SubjectKind,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SubjectKind {
    Person,
    Camera,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn unknown_types_and_keys_are_ignored() {
        assert_eq!(parse(r#"{"type":"future","x":1}"#), Ok(None));
        let state = r#"{"type":"state","mode":"auto","canCut":true,"programSceneId":null,"new":[1]}"#;
        assert!(matches!(parse(state), Ok(Some(Incoming::State(_)))));
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"x":1}"#).is_err());
        assert!(parse(r#"{"type":"state"}"#).is_err());
    }

    #[test]
    fn messages_have_the_shape_of_the_standard() {
        let cut = Outgoing::Cut {
            scene_id: "s".to_owned(),
            next: Some("n-1".to_owned()),
            reason: Reason {
                code: "speaker".to_owned(),
                person_id: Some("p".to_owned()),
                camera_id: None,
            },
        };
        assert_eq!(
            serde_json::to_value(cut).expect("json"),
            json!({ "type": "cut", "sceneId": "s", "next": "n-1", "reason": { "code": "speaker", "personId": "p" } })
        );
        let withdraw = Outgoing::Next {
            id: None,
            scene_id: None,
            in_ms: None,
            reason: None,
        };
        assert_eq!(
            serde_json::to_value(withdraw).expect("json"),
            json!({ "type": "next", "id": null })
        );
        assert_eq!(
            serde_json::to_value(Outgoing::Ready { api: API }).expect("json"),
            json!({ "type": "ready", "api": 1 })
        );
    }
}
