//! Whether a close or medium camera sees a face, from the counts of the model.

use std::collections::HashMap;

use crate::config::Config;
use crate::signal::{FACE_VISIBLE, Observation};
use crate::stage::{Camera, Stage};

/// Readings with a face for this long bring it back.
const SEEN_MS: u64 = 500;
/// A longer gap between readings starts the count again.
const GAP_MS: u64 = 1500;
/// How long a `face_visible` signal counts.
pub const TTL_MS: u64 = 1500;

/// What the model saw in one picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub camera_id: String,
    pub faces: u32,
    /// Score of the best face, 0 when there is none.
    pub best_score: f32,
}

/// Hysteresis of one camera. A camera starts with a face: no reading is no alarm.
#[derive(Debug, Clone)]
struct Tracker {
    visible: bool,
    streak_since: Option<u64>,
    last_ms: Option<u64>,
}

impl Default for Tracker {
    fn default() -> Self {
        Self {
            visible: true,
            streak_since: None,
            last_ms: None,
        }
    }
}

impl Tracker {
    fn update(&mut self, seen: bool, none_ms: u64, now_ms: u64) -> bool {
        if self.last_ms.is_some_and(|last| now_ms.saturating_sub(last) > GAP_MS) {
            self.streak_since = None;
        }
        self.last_ms = Some(now_ms);
        if seen == self.visible {
            self.streak_since = None;
        } else {
            let since = *self.streak_since.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= if seen { SEEN_MS } else { none_ms } {
                self.visible = seen;
                self.streak_since = None;
            }
        }
        self.visible
    }
}

/// Cameras whose faces the model reads.
pub fn face_cameras(stage: &Stage) -> Vec<&Camera> {
    stage
        .watched_cameras()
        .into_iter()
        .filter(|camera| camera.wants_face())
        .collect()
}

/// Turns readings into `face_visible`.
#[derive(Debug, Default)]
pub struct Face {
    trackers: HashMap<String, Tracker>,
}

impl Face {
    pub fn on_reading(
        &mut self,
        reading: &Reading,
        stage: &Stage,
        config: &Config,
        now_ms: u64,
    ) -> Option<Observation> {
        if config.face.active_weight().is_none() {
            self.trackers.clear();
            return None;
        }
        if !face_cameras(stage).iter().any(|camera| camera.id == reading.camera_id) {
            return None;
        }
        let visible = self.trackers.entry(reading.camera_id.clone()).or_default().update(
            reading.faces > 0,
            config.face_delay_ms,
            now_ms,
        );
        let best = f64::from(reading.best_score);
        let best = if best.is_finite() { best.clamp(0.0, 1.0) } else { 0.0 };
        let value = if visible { 1.0 } else { 0.0 };
        Some(Observation {
            confidence: if visible { best } else { 1.0 - best },
            ..Observation::camera(FACE_VISIBLE, &reading.camera_id, value, now_ms, TTL_MS)
        })
    }

    pub fn reset(&mut self) {
        self.trackers.clear();
    }

    pub fn stage_changed(&mut self, stage: &Stage) {
        let cameras = face_cameras(stage);
        self.trackers
            .retain(|id, _| cameras.iter().any(|camera| &camera.id == id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::stage_two_people;

    /// Readings every 500 ms from `from` to `to` (inclusive).
    fn readings(tracker: &mut Tracker, from: u64, to: u64, seen: bool) -> Vec<(u64, bool)> {
        (from..=to)
            .step_by(500)
            .map(|now| (now, tracker.update(seen, 2000, now)))
            .collect()
    }

    #[test]
    fn two_seconds_without_a_face_makes_it_missing() {
        let steps = readings(&mut Tracker::default(), 0, 2000, false);
        assert_eq!(steps[3], (1500, true));
        assert_eq!(steps[4], (2000, false));
    }

    #[test]
    fn one_reading_with_a_face_is_not_enough_to_come_back() {
        let mut tracker = Tracker::default();
        readings(&mut tracker, 0, 2000, false);
        assert!(!tracker.update(true, 2000, 2500));
        assert!(tracker.update(true, 2000, 3000));
    }

    #[test]
    fn a_gap_restarts_the_count() {
        let mut tracker = Tracker::default();
        assert!(tracker.update(false, 2000, 0));
        for now in (2000..=3500).step_by(500) {
            assert!(tracker.update(false, 2000, now), "{now}");
        }
        assert!(!tracker.update(false, 2000, 4000));
    }

    fn reading(camera: &str, faces: u32) -> Reading {
        Reading {
            camera_id: camera.to_owned(),
            faces,
            best_score: if faces > 0 { 0.9 } else { 0.0 },
        }
    }

    #[test]
    fn only_close_and_medium_cameras_with_people_send() {
        let stage = stage_two_people();
        let mut tool = Face::default();
        let mut config = Config::default();
        let seen = tool
            .on_reading(&reading("camera-1", 1), &stage, &config, 100)
            .expect("observation");
        assert_eq!((seen.kind, seen.value), (FACE_VISIBLE, 1.0));
        assert!((seen.confidence - 0.9).abs() < 1e-6);
        assert_eq!(tool.on_reading(&reading("camera-3", 0), &stage, &config, 0), None);
        assert_eq!(tool.on_reading(&reading("unknown", 0), &stage, &config, 0), None);
        config.face.enabled = false;
        assert_eq!(tool.on_reading(&reading("camera-1", 1), &stage, &config, 0), None);
    }
}
