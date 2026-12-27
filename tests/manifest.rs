//! `manifest.json` follows the standard, and it and the code name the same fields with the same
//! defaults.

use std::collections::{BTreeMap, BTreeSet};

use moonbase_director_podcast::config::Config;
use serde_json::Value;

fn manifest() -> Value {
    serde_json::from_str(include_str!("../manifest.json")).expect("manifest.json is JSON")
}

fn is_id(id: &str) -> bool {
    id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_alphabetic())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A text in Polish and English, of at most `max` characters each.
fn text(value: &Value, max: usize) {
    for language in ["pl", "en"] {
        let text = value[language]
            .as_str()
            .unwrap_or_else(|| panic!("no {language}: {value}"));
        assert!((1..=max).contains(&text.chars().count()), "{text}");
    }
}

/// Checks one list of fields and returns `(key, default)` of each.
fn fields(list: &Value, prefix: &str) -> Vec<(String, Value)> {
    let list = list.as_array().expect("fields");
    assert!(list.len() <= 32);
    let mut seen = BTreeSet::new();
    list.iter()
        .map(|field| {
            let id = field["id"].as_str().expect("id");
            assert!(is_id(id) && seen.insert(id), "{id}");
            text(&field["name"], 80);
            if let Some(description) = field.get("description") {
                text(description, 400);
            }
            if let Some(unit) = field.get("unit") {
                assert!(unit.as_str().expect("unit").chars().count() <= 8);
            }
            let default = field["default"].clone();
            match field["type"].as_str().expect("type") {
                "toggle" => assert!(default.is_boolean(), "{id}"),
                "slider" => {
                    let number = |key: &str| field[key].as_f64().unwrap_or_else(|| panic!("{id}.{key}"));
                    let (min, max, step, value) = (number("min"), number("max"), number("step"), number("default"));
                    assert!(min < max && step > 0.0 && (min..=max).contains(&value), "{id}");
                    let steps = (value - min) / step;
                    assert!((steps - steps.round()).abs() < 1e-9, "{id} is off its grid");
                }
                other => panic!("{id}: this test does not know the type {other}"),
            }
            (format!("{prefix}{id}"), default)
        })
        .collect()
}

fn all_fields(manifest: &Value) -> BTreeMap<String, Value> {
    let mut all = fields(&manifest["fields"], "");
    let tools = manifest["tools"].as_array().expect("tools");
    assert!(tools.len() <= 32);
    let mut seen = BTreeSet::new();
    for tool in tools {
        let id = tool["id"].as_str().expect("id");
        assert!(is_id(id) && seen.insert(id), "{id}");
        text(&tool["name"], 80);
        text(&tool["description"], 400);
        all.extend(fields(&tool["fields"], &format!("{id}.")));
    }
    all.into_iter().collect()
}

#[test]
fn the_manifest_follows_the_standard() {
    let manifest = manifest();
    assert_eq!(manifest["api"], 1);
    assert_eq!(manifest["id"], "moonbase.podcast");
    assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
    text(&manifest["name"], 80);
    text(&manifest["description"], 400);
    assert!(manifest.to_string().len() < 256 * 1024);
    assert_eq!(manifest["inputs"]["levels"], true);
    let width = manifest["inputs"]["frames"]["width"].as_u64().expect("width");
    assert!((64..=640).contains(&width));
    for (machine, program) in [
        ("windows-x86_64", "moonbase-director-podcast.exe"),
        ("linux-x86_64", "moonbase-director-podcast"),
    ] {
        assert_eq!(manifest["run"][machine]["program"], program);
    }
    let general: Vec<&str> = manifest["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .filter_map(|field| field["id"].as_str())
        .collect();
    assert_eq!(
        general,
        [
            "minShotMs",
            "maxShotMs",
            "switchMargin",
            "cutDelayMs",
            "announceAfterMs",
            "operatorHoldMs"
        ]
    );
    let tools: Vec<&str> = manifest["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|tool| tool["id"].as_str())
        .collect();
    assert_eq!(tools, ["speaker", "shot", "priority", "occlusion", "face"]);
    for code in [
        "speaker",
        "silence_wide",
        "score",
        "camera_occluded",
        "face_missing",
        "long_shot",
    ] {
        text(&manifest["reasons"][code], 80);
    }
    for kind in ["speaking", "audio_level", "occluded", "face_visible"] {
        text(&manifest["signals"][kind]["name"], 80);
    }
}

#[test]
fn the_code_reads_exactly_the_fields_of_the_manifest_with_the_same_defaults() {
    let declared = all_fields(&manifest());
    let mut read = BTreeSet::new();
    let from_manifest = Config::read(|key| {
        read.insert(key.to_owned());
        Some(
            declared
                .get(key)
                .unwrap_or_else(|| panic!("{key} is not in the manifest"))
                .clone(),
        )
    });
    assert_eq!(read, declared.keys().cloned().collect());
    assert_eq!(from_manifest, Config::default());
}

#[test]
fn the_code_clamps_to_the_range_of_the_manifest() {
    let manifest = manifest();
    let mut ranges: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let range = |field: &Value| Some((field["min"].as_f64()?, field["max"].as_f64()?));
    for field in manifest["fields"].as_array().expect("fields") {
        ranges.extend(range(field).map(|r| (field["id"].as_str().expect("id").to_owned(), r)));
    }
    for tool in manifest["tools"].as_array().expect("tools") {
        for field in tool["fields"].as_array().expect("fields") {
            let key = format!(
                "{}.{}",
                tool["id"].as_str().expect("id"),
                field["id"].as_str().expect("id")
            );
            ranges.extend(range(field).map(|r| (key, r)));
        }
    }
    let read = |pick: fn((f64, f64)) -> f64, beyond: f64| {
        let at_end = Config::read(|key| ranges.get(key).map(|&r| pick(r).into()));
        let past_end = Config::read(|key| ranges.get(key).map(|&r| (pick(r) + beyond).into()));
        assert_eq!(at_end, past_end);
    };
    read(|r| r.0, -1000.0);
    read(|r| r.1, 1_000_000.0);
}
