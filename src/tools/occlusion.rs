//! A covered lens, read from small grey pictures of the studio cameras.

use std::collections::HashMap;

use crate::config::Config;
use crate::signal::{OCCLUDED, Observation};
use crate::stage::Stage;

/// Width of the grey pictures the tool reads.
pub const PICTURE_WIDTH: u32 = 64;
/// Below this mean neighbour difference, and below `FLAT_DEVIATION`, a picture is flat.
const FLAT_EDGES: f64 = 2.0;
/// See `FLAT_EDGES`.
const FLAT_DEVIATION: f64 = 16.0;
/// Clear pictures for this long make the camera clear again.
const OFF_MS: u64 = 2000;
/// A longer gap between pictures starts the count again.
const GAP_MS: u64 = 1000;
/// How long an `occluded` signal counts.
pub const TTL_MS: u64 = 1500;

/// What one grey picture looks like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    /// Mean luma, 0..255.
    pub mean: f64,
    /// Standard deviation of the luma.
    pub deviation: f64,
    /// Mean absolute difference of neighbouring pixels, horizontal and vertical together.
    pub edges: f64,
}

/// A grey picture: `width * height` bytes, rows tight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grey {
    pub width: u32,
    pub height: u32,
    pub luma: Vec<u8>,
}

/// Grey picture of at most `target` pixels across, from tight RGBA: BT.709 weights, block
/// averages. `None` when the data is short or a side is 0.
pub fn luma_grid(width: u32, height: u32, rgba: &[u8], target: u32) -> Option<Grey> {
    let (source_width, source_height) = (width as usize, height as usize);
    let size = source_width.checked_mul(source_height)?.checked_mul(4)?;
    if size == 0 || target == 0 || rgba.len() < size {
        return None;
    }
    let out_width = (target as usize).min(source_width);
    let out_height = (source_height * out_width / source_width).max(1);
    let span = |i: usize, source: usize, out: usize| {
        let from = i * source / out;
        (from, ((i + 1) * source / out).max(from + 1))
    };
    let mut luma = Vec::with_capacity(out_width * out_height);
    for y in 0..out_height {
        let (y0, y1) = span(y, source_height, out_height);
        for x in 0..out_width {
            let (x0, x1) = span(x, source_width, out_width);
            let mut sum = 0_u64;
            for row in y0..y1 {
                let start = row * source_width * 4;
                for p in rgba[start + x0 * 4..start + x1 * 4].as_chunks::<4>().0 {
                    let weighted = 54 * u32::from(p[0]) + 183 * u32::from(p[1]) + 19 * u32::from(p[2]);
                    sum += u64::from((weighted + 128) >> 8);
                }
            }
            luma.push(u8::try_from(sum / ((y1 - y0) * (x1 - x0)) as u64).ok()?);
        }
    }
    Some(Grey {
        width: u32::try_from(out_width).ok()?,
        height: u32::try_from(out_height).ok()?,
        luma,
    })
}

/// `None` below 2x2 or when `luma` is short.
#[expect(clippy::cast_precision_loss, reason = "pixel counts of a 64 px picture")]
pub fn measure(grey: &Grey) -> Option<Stats> {
    let (w, h) = (grey.width as usize, grey.height as usize);
    if w < 2 || h < 2 || grey.luma.len() < w.checked_mul(h)? {
        return None;
    }
    let pixels = &grey.luma[..w * h];
    let count = (w * h) as f64;
    let mean = pixels.iter().map(|&value| f64::from(value)).sum::<f64>() / count;
    let variance = pixels
        .iter()
        .map(|&value| (f64::from(value) - mean).powi(2))
        .sum::<f64>()
        / count;
    let mut difference = 0_u64;
    for (y, row) in pixels.chunks_exact(w).enumerate() {
        difference += row
            .windows(2)
            .map(|pair| u64::from(pair[0].abs_diff(pair[1])))
            .sum::<u64>();
        if let Some(below) = pixels.get((y + 1) * w..(y + 2) * w) {
            difference += row
                .iter()
                .zip(below)
                .map(|(&a, &b)| u64::from(a.abs_diff(b)))
                .sum::<u64>();
        }
    }
    let pairs = ((w - 1) * h + w * (h - 1)) as f64;
    Some(Stats {
        mean,
        deviation: variance.sqrt(),
        edges: difference as f64 / pairs,
    })
}

/// The test of one picture: very dark, or flat and without edges.
pub fn looks_covered(stats: &Stats, dark_level: f64) -> bool {
    stats.mean < dark_level || (stats.edges < FLAT_EDGES && stats.deviation < FLAT_DEVIATION)
}

/// Hysteresis of one camera.
#[derive(Debug, Default, Clone)]
struct Tracker {
    occluded: bool,
    streak_since: Option<u64>,
    last_ms: Option<u64>,
}

impl Tracker {
    /// The state after a picture at `now_ms`.
    fn update(&mut self, covered: bool, on_ms: u64, now_ms: u64) -> bool {
        if self.last_ms.is_some_and(|last| now_ms.saturating_sub(last) > GAP_MS) {
            self.streak_since = None;
        }
        self.last_ms = Some(now_ms);
        if covered == self.occluded {
            self.streak_since = None;
        } else {
            let since = *self.streak_since.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= if covered { on_ms } else { OFF_MS } {
                self.occluded = covered;
                self.streak_since = None;
            }
        }
        self.occluded
    }
}

/// Marks a studio camera as covered while its pictures stay dark or flat.
#[derive(Debug, Default)]
pub struct Occlusion {
    trackers: HashMap<String, Tracker>,
}

impl Occlusion {
    /// One grey picture of a camera.
    pub fn on_picture(
        &mut self,
        camera_id: &str,
        grey: &Grey,
        stage: &Stage,
        config: &Config,
        now_ms: u64,
    ) -> Option<Observation> {
        if config.occlusion.active_weight().is_none() {
            self.trackers.clear();
            return None;
        }
        if !stage.watched_cameras().iter().any(|camera| camera.id == camera_id) {
            return None;
        }
        let covered = looks_covered(&measure(grey)?, config.dark_level);
        let occluded =
            self.trackers
                .entry(camera_id.to_owned())
                .or_default()
                .update(covered, config.occlusion_delay_ms, now_ms);
        let value = if occluded { 1.0 } else { 0.0 };
        Some(Observation::camera(OCCLUDED, camera_id, value, now_ms, TTL_MS))
    }

    pub fn reset(&mut self) {
        self.trackers.clear();
    }

    pub fn stage_changed(&mut self, stage: &Stage) {
        let watched = stage.watched_cameras();
        self.trackers
            .retain(|id, _| watched.iter().any(|camera| &camera.id == id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{grey, stage_two_people};

    const DARK: f64 = 20.0;

    fn stats(f: impl Fn(u32, u32) -> u8) -> Stats {
        measure(&grey(f)).expect("measured")
    }

    fn checkerboard(low: u8, high: u8) -> impl Fn(u32, u32) -> u8 {
        move |x, y| if (x / 8 + y / 8) % 2 == 0 { low } else { high }
    }

    #[test]
    fn black_and_flat_grey_are_covered() {
        let black = stats(|_, _| 0);
        assert!(black.mean.abs() < 1e-9 && looks_covered(&black, DARK));
        let flat = stats(|_, _| 128);
        assert!(flat.edges.abs() < 1e-9 && flat.deviation.abs() < 1e-9);
        assert!(looks_covered(&flat, DARK));
        let noise = stats(|x, y| u8::try_from(128 + (x * 7 + y * 13) % 3 - 1).expect("luma"));
        assert!(noise.edges < 2.0 && looks_covered(&noise, DARK), "{noise:?}");
    }

    #[test]
    fn a_picture_with_content_is_not_covered() {
        let ramp = stats(|x, _| u8::try_from(60 + 140 * x / 63).expect("luma"));
        assert!(ramp.edges < 2.0 && ramp.deviation > 16.0, "{ramp:?}");
        assert!(!looks_covered(&ramp, DARK));
        let board = stats(checkerboard(40, 200));
        assert!(board.edges > 10.0 && !looks_covered(&board, DARK), "{board:?}");
        let studio = stats(|x: u32, y: u32| {
            let (dx, dy) = (f64::from(x) - 32.0, f64::from(y) - 14.0);
            if (dx / 10.0).powi(2) + (dy / 8.0).powi(2) <= 1.0 {
                200
            } else if (20..44).contains(&x) && (24..36).contains(&y) {
                50
            } else {
                100
            }
        });
        assert!(!looks_covered(&studio, DARK));
        let dim = stats(checkerboard(10, 40));
        assert!((dim.mean - 25.0).abs() < 1e-9 && !looks_covered(&dim, DARK));
    }

    #[test]
    fn a_very_dark_textured_room_counts_as_covered() {
        let dark = stats(checkerboard(0, 30));
        assert!((dark.mean - 15.0).abs() < 1e-9);
        assert!(looks_covered(&dark, DARK));
        assert!(!looks_covered(&dark, 10.0), "the operator can lower the level");
    }

    #[test]
    fn measure_refuses_tiny_or_short_input() {
        let tiny = |width, height, len| Grey {
            width,
            height,
            luma: vec![0; len],
        };
        assert_eq!(measure(&tiny(1, 1, 1)), None);
        assert_eq!(measure(&tiny(4, 4, 15)), None);
        assert!(measure(&tiny(2, 2, 4)).is_some());
    }

    #[test]
    fn luma_grid_weighs_and_averages() {
        let pixels = |list: &[[u8; 3]]| list.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect::<Vec<u8>>();
        let small = |rgb: [u8; 3]| luma_grid(2, 2, &pixels(&[rgb; 4]), 2).expect("grid").luma;
        assert_eq!(small([255, 255, 255]), vec![255; 4]);
        assert_eq!(small([255, 0, 0]), vec![54; 4]);
        assert_eq!(small([0, 255, 0]), vec![182; 4]);
        let (black, light) = ([0, 0, 0], [200, 200, 200]);
        let data = pixels(&[black, light, black, light, light, black, light, black]);
        assert_eq!(luma_grid(4, 2, &data, 2).expect("grid").luma, vec![100, 100]);
        let large = vec![0; 320 * 180 * 4];
        let grid = luma_grid(320, 180, &large, PICTURE_WIDTH).expect("grid");
        assert_eq!((grid.width, grid.height), (64, 36));
        assert_eq!(luma_grid(4, 2, &[0; 10], 2), None);
        assert_eq!(luma_grid(0, 0, &[], 2), None);
    }

    /// Pictures every 250 ms from `from` to `to` (inclusive); returns the state after each.
    fn run(tracker: &mut Tracker, covered: bool, from: u64, to: u64) -> Vec<(u64, bool)> {
        (from..=to)
            .step_by(250)
            .map(|at| (at, tracker.update(covered, 1000, at)))
            .collect()
    }

    fn state_at(states: &[(u64, bool)], at: u64) -> bool {
        states.iter().find(|&&(time, _)| time == at).expect("picture").1
    }

    #[test]
    fn a_second_of_covered_pictures_raises_it() {
        let states = run(&mut Tracker::default(), true, 0, 1000);
        assert!(!state_at(&states, 750));
        assert!(state_at(&states, 1000));
    }

    #[test]
    fn a_clear_picture_or_a_gap_restarts_the_count() {
        let mut tracker = Tracker::default();
        run(&mut tracker, true, 0, 500);
        assert!(!tracker.update(false, 1000, 750));
        let states = run(&mut tracker, true, 1000, 2000);
        assert!(!state_at(&states, 1750));
        assert!(state_at(&states, 2000));
        let mut tracker = Tracker::default();
        assert!(!tracker.update(true, 1000, 0));
        let states = run(&mut tracker, true, 1500, 2500);
        assert!(!state_at(&states, 2250));
        assert!(state_at(&states, 2500));
    }

    #[test]
    fn it_clears_after_two_seconds() {
        let mut tracker = Tracker {
            occluded: true,
            ..Tracker::default()
        };
        let states = run(&mut tracker, false, 0, 2000);
        assert!(state_at(&states, 1750));
        assert!(!state_at(&states, 2000));
    }

    #[test]
    fn only_a_watched_camera_of_an_enabled_tool_sends() {
        let stage = stage_two_people();
        let black = grey(|_, _| 0);
        let mut tool = Occlusion::default();
        let mut config = Config::default();
        let last = (0..=1000)
            .step_by(250)
            .filter_map(|at| tool.on_picture("camera-1", &black, &stage, &config, at))
            .last()
            .expect("observation");
        assert_eq!((last.kind, last.value, last.ttl_ms), (OCCLUDED, 1.0, 1500));
        assert_eq!(tool.on_picture("camera-9", &black, &stage, &config, 0), None);
        config.occlusion.enabled = false;
        assert_eq!(tool.on_picture("camera-1", &black, &stage, &config, 0), None);
    }
}
