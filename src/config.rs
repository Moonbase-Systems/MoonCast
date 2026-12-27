//! The settings of the plugin: one field here per field of `manifest.json`.

use std::collections::BTreeMap;

use serde_json::Value;

/// The heaviest weight of a tool.
pub const MAX_WEIGHT: f64 = 5.0;

/// The settings of one tool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tool {
    pub enabled: bool,
    /// 0..=`MAX_WEIGHT`.
    pub weight: f64,
}

impl Tool {
    /// The weight in the score, `None` when the tool is off or weighs nothing.
    pub fn active_weight(self) -> Option<f64> {
        (self.enabled && self.weight > 0.0).then_some(self.weight)
    }
}

/// All settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub min_shot_ms: u64,
    /// 0: no limit.
    pub max_shot_ms: u64,
    pub switch_margin: f64,
    pub cut_delay_ms: u64,
    /// A scene leads this long before it is announced; counts at most `cut_delay_ms`.
    pub announce_after_ms: u64,
    pub operator_hold_ms: u64,
    pub speaker: Tool,
    pub speech_threshold_db: f64,
    pub speaker_hold_ms: u64,
    pub crosstalk_db: f64,
    pub speaker_attack_ms: u64,
    pub overlap_ms: u64,
    pub shot: Tool,
    pub priority: Tool,
    pub occlusion: Tool,
    pub dark_level: f64,
    pub occlusion_delay_ms: u64,
    pub face: Tool,
    pub face_delay_ms: u64,
    pub face_min_score: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self::read(|_| None)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "only called with values clamped to 0..=hi"
)]
fn millis(value: f64) -> u64 {
    value.round() as u64
}

impl Config {
    /// From the `values` of a `settings` message.
    pub fn from_values(values: &BTreeMap<String, Value>) -> Self {
        Self::read(|key| values.get(key).cloned())
    }

    /// Reads every key through `get`. Bridge already sends clean values; a missing or wrong one
    /// takes the default and a number outside its range is clamped all the same.
    pub fn read(mut get: impl FnMut(&str) -> Option<Value>) -> Self {
        let mut number = |key: &str, default: f64, lo: f64, hi: f64| {
            get(key)
                .and_then(|value| value.as_f64())
                .filter(|value| value.is_finite())
                .map_or(default, |value| value.clamp(lo, hi))
        };
        let min_shot_ms = millis(number("minShotMs", 3000.0, 500.0, 20_000.0));
        let max_shot_ms = millis(number("maxShotMs", 0.0, 0.0, 120_000.0));
        let switch_margin = number("switchMargin", 0.15, 0.0, 0.5);
        let cut_delay_ms = millis(number("cutDelayMs", 1000.0, 0.0, 5000.0));
        let announce_after_ms = millis(number("announceAfterMs", 500.0, 0.0, 5000.0));
        let operator_hold_ms = millis(number("operatorHoldMs", 8000.0, 1000.0, 60_000.0));
        let speech_threshold_db = number("speaker.thresholdDb", -40.0, -60.0, 0.0);
        let speaker_hold_ms = millis(number("speaker.holdMs", 1000.0, 0.0, 5000.0));
        let crosstalk_db = number("speaker.crosstalkDb", 10.0, 3.0, 30.0);
        let speaker_attack_ms = millis(number("speaker.attackMs", 300.0, 0.0, 1000.0));
        let overlap_ms = millis(number("speaker.overlapMs", 1500.0, 0.0, 5000.0));
        let dark_level = number("occlusion.darkLevel", 20.0, 0.0, 60.0);
        let occlusion_delay_ms = millis(number("occlusion.delayMs", 1000.0, 500.0, 5000.0));
        let face_delay_ms = millis(number("face.delayMs", 2000.0, 500.0, 10_000.0));
        let face_min_score = number("face.minScore", 0.7, 0.5, 0.95);
        let weights = [
            number("speaker.weight", 5.0, 0.0, MAX_WEIGHT),
            number("shot.weight", 3.0, 0.0, MAX_WEIGHT),
            number("priority.weight", 1.0, 0.0, MAX_WEIGHT),
            number("occlusion.weight", 5.0, 0.0, MAX_WEIGHT),
            number("face.weight", 3.0, 0.0, MAX_WEIGHT),
        ];
        let mut tool = |name: &str, weight: f64| Tool {
            enabled: get(&format!("{name}.enabled"))
                .and_then(|value| value.as_bool())
                .unwrap_or(true),
            weight,
        };
        Self {
            min_shot_ms,
            max_shot_ms,
            switch_margin,
            cut_delay_ms,
            announce_after_ms,
            operator_hold_ms,
            speaker: tool("speaker", weights[0]),
            speech_threshold_db,
            speaker_hold_ms,
            crosstalk_db,
            speaker_attack_ms,
            overlap_ms,
            shot: tool("shot", weights[1]),
            priority: tool("priority", weights[2]),
            occlusion: tool("occlusion", weights[3]),
            dark_level,
            occlusion_delay_ms,
            face: tool("face", weights[4]),
            face_delay_ms,
            face_min_score,
        }
    }
}
