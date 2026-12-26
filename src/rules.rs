//! Rules: how well a scene fits the live signals. Speaker, shot and priority add to a weighted
//! mean; occlusion and face are penalties that multiply it.

use std::collections::BTreeSet;

use crate::config::{Config, MAX_WEIGHT, Tool};
use crate::protocol::{Contribution, Score};
use crate::signal::SignalBoard;
use crate::stage::{Scene, Shot, Stage};

pub const SPEAKER: &str = "speaker";
pub const SHOT: &str = "shot";
pub const PRIORITY: &str = "priority";
pub const OCCLUSION: &str = "occlusion";
pub const FACE: &str = "face";

/// The scene shows the people who speak. 0.5 in silence.
#[expect(clippy::cast_precision_loss, reason = "a handful of people")]
pub fn speaker(scene: &Scene, speakers: &BTreeSet<String>) -> f64 {
    if speakers.is_empty() || scene.people.is_empty() {
        return 0.5;
    }
    let shown = speakers.intersection(&scene.people).count();
    if shown == 0 {
        return 0.0;
    }
    0.5 + 0.5 * shown as f64 / speakers.len() as f64
}

/// The kind of shot fits the number of speakers: a close-up of one, a wide shot otherwise.
#[expect(clippy::cast_precision_loss, reason = "a handful of cameras")]
pub fn shot(scene: &Scene, speakers: &BTreeSet<String>) -> f64 {
    let one = speakers.len() == 1;
    let total: f64 = scene
        .cameras
        .iter()
        .map(|camera| match camera.shot {
            Shot::Unknown | Shot::Medium => 0.5,
            // A close-up helps only when it shows the one who speaks.
            Shot::Close => f64::from(u8::from(one && camera.people.iter().any(|p| speakers.contains(p)))),
            Shot::Wide => f64::from(u8::from(!one)),
        })
        .sum();
    total / scene.cameras.len().max(1) as f64
}

/// The mean priority of the cameras: 1 is 0, 5 is 1.
#[expect(clippy::cast_precision_loss, reason = "a handful of cameras")]
pub fn priority(scene: &Scene) -> f64 {
    let total: f64 = scene
        .cameras
        .iter()
        .map(|camera| f64::from(camera.priority.clamp(1, 5) - 1) / 4.0)
        .sum();
    total / scene.cameras.len().max(1) as f64
}

/// 0 when a camera of the scene is covered.
pub fn occlusion(scene: &Scene, covered: &BTreeSet<String>) -> f64 {
    f64::from(u8::from(
        !scene.cameras.iter().any(|camera| covered.contains(&camera.id)),
    ))
}

/// 0 when a close or medium camera of the scene that targets someone sees no face.
pub fn face(scene: &Scene, faceless: &BTreeSet<String>) -> f64 {
    let missing = |camera: &crate::stage::Camera| camera.wants_face() && faceless.contains(&camera.id);
    f64::from(u8::from(!scene.cameras.iter().any(missing)))
}

/// Scores of every available scene, in document order. The adding rules make the base score, a
/// weighted mean. A penalty then multiplies it by `1 - weight / 5 * (1 - value)`; it is listed
/// among the contributions, negative, only when it lowers the score.
pub fn score_scenes(stage: &Stage, config: &Config, board: &SignalBoard, now_ms: u64) -> Vec<Score> {
    let speakers = board.speakers(now_ms);
    let covered = board.occluded_cameras(now_ms);
    let faceless = board.faceless_cameras(now_ms);
    let weighted = |tool: Tool, name: &'static str| tool.active_weight().map(|weight| (name, weight));
    let additive: Vec<(&str, f64)> = [
        weighted(config.speaker, SPEAKER),
        weighted(config.shot, SHOT),
        weighted(config.priority, PRIORITY),
    ]
    .into_iter()
    .flatten()
    .collect();
    let penalties: Vec<(&str, f64)> = [weighted(config.occlusion, OCCLUSION), weighted(config.face, FACE)]
        .into_iter()
        .flatten()
        .collect();
    let total: f64 = additive.iter().map(|&(_, weight)| weight).sum();
    stage
        .scenes
        .iter()
        .map(|scene| {
            let mut contributions = Vec::new();
            let mut score = 0.0;
            if total > 0.0 {
                for &(tool, weight) in &additive {
                    let value = match tool {
                        SPEAKER => speaker(scene, &speakers),
                        SHOT => shot(scene, &speakers),
                        _ => priority(scene),
                    };
                    let value = weight * value / total;
                    score += value;
                    contributions.push(Contribution { tool, value });
                }
                for &(tool, weight) in &penalties {
                    let value = if tool == OCCLUSION {
                        occlusion(scene, &covered)
                    } else {
                        face(scene, &faceless)
                    };
                    let next = score * (1.0 - weight / MAX_WEIGHT * (1.0 - value));
                    if next < score {
                        let value = next - score;
                        contributions.push(Contribution { tool, value });
                    }
                    score = next;
                }
            }
            Score {
                scene_id: scene.id.clone(),
                score: f64::clamp(score, 0.0, 1.0),
                contributions,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal::{FACE_VISIBLE, OCCLUDED, Observation, SPEAKING};
    use crate::testing::{camera, scene, set, stage_two_people};

    fn set_of(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|&item| item.to_owned()).collect()
    }

    fn board(speaking: &[&str]) -> SignalBoard {
        let mut board = SignalBoard::default();
        for &person in speaking {
            board.put(Observation::person(SPEAKING, person, 1.0, 0, 500));
        }
        board
    }

    fn with_camera(kind: &'static str, camera: &str, value: f64) -> SignalBoard {
        let mut board = board(&["anna"]);
        board.put(Observation::camera(kind, camera, value, 0, 1500));
        board
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn penalties_off() -> Config {
        set(&[("occlusion.enabled", false.into()), ("face.enabled", false.into())])
    }

    #[test]
    fn speaker_rewards_coverage_and_punishes_silent_only() {
        let stage = stage_two_people();
        let (anna, marek, wide) = (&stage.scenes[0], &stage.scenes[1], &stage.scenes[2]);
        for scene in &stage.scenes {
            assert!(near(speaker(scene, &set_of(&[])), 0.5));
        }
        let one = set_of(&["anna"]);
        assert!(near(speaker(anna, &one), 1.0));
        assert!(near(speaker(wide, &one), 1.0));
        assert!(near(speaker(marek, &one), 0.0));
        let both = set_of(&["anna", "marek"]);
        assert!(near(speaker(anna, &both), 0.75));
        assert!(near(speaker(wide, &both), 1.0));
    }

    #[test]
    fn shot_prefers_close_for_one_speaker_and_wide_otherwise() {
        let stage = stage_two_people();
        let (anna, marek, wide) = (&stage.scenes[0], &stage.scenes[1], &stage.scenes[2]);
        let one = set_of(&["anna"]);
        assert!(near(shot(anna, &one), 1.0));
        assert!(near(shot(marek, &one), 0.0));
        assert!(near(shot(wide, &one), 0.0));
        for none_or_many in [set_of(&[]), set_of(&["anna", "marek"])] {
            assert!(near(shot(wide, &none_or_many), 1.0));
            assert!(near(shot(anna, &none_or_many), 0.0));
        }
        let mixed = scene(
            "mixed",
            vec![
                camera("a", Shot::Close, 3, &["anna"]),
                camera("b", Shot::Wide, 3, &["anna", "marek"]),
                camera("c", Shot::Unknown, 3, &[]),
            ],
        );
        assert!(near(shot(&mixed, &one), 0.5));
    }

    #[test]
    fn priority_maps_one_to_zero_and_five_to_one() {
        let low = scene("low", vec![camera("a", Shot::Wide, 1, &[])]);
        let high = scene("high", vec![camera("a", Shot::Wide, 5, &[])]);
        let cameras = vec![camera("a", Shot::Wide, 1, &[]), camera("b", Shot::Wide, 5, &[])];
        assert!(near(priority(&low), 0.0));
        assert!(near(priority(&high), 1.0));
        assert!(near(priority(&scene("both", cameras)), 0.5));
    }

    #[test]
    fn contributions_add_up_to_the_score() {
        let stage = stage_two_people();
        let scores = score_scenes(&stage, &penalties_off(), &board(&["anna"]), 0);
        // Anna: (5*1 + 3*1 + 1*0.75) / 9.
        assert!(near(scores[0].score, 8.75 / 9.0));
        assert!(near(scores[1].score, 0.75 / 9.0));
        assert!(near(scores[2].score, 5.5 / 9.0));
        for score in &scores {
            assert!(near(score.contributions.iter().map(|c| c.value).sum(), score.score));
        }
    }

    #[test]
    fn zero_weights_score_zero() {
        let config = set(&[
            ("speaker.weight", 0.into()),
            ("shot.enabled", false.into()),
            ("priority.weight", 0.into()),
        ]);
        let scores = score_scenes(&stage_two_people(), &config, &board(&["anna"]), 0);
        assert!(scores.iter().all(|s| s.score == 0.0 && s.contributions.is_empty()));
    }

    #[test]
    fn a_penalty_multiplies_and_is_listed_only_when_it_lowers() {
        let stage = stage_two_people();
        let scores = score_scenes(&stage, &Config::default(), &with_camera(OCCLUDED, "camera-1", 1.0), 0);
        assert!(near(scores[0].score, 0.0));
        let last = scores[0].contributions.last().expect("contribution");
        assert_eq!(last.tool, "occlusion");
        assert!(near(last.value, -8.75 / 9.0));
        assert!(near(scores[2].score, 5.5 / 9.0));
        assert!(scores[2].contributions.iter().all(|c| c.tool != "occlusion"));
    }

    #[test]
    fn the_penalties_follow_the_weight() {
        let stage = stage_two_people();
        for (kind, key, value) in [(OCCLUDED, "occlusion.weight", 1.0), (FACE_VISIBLE, "face.weight", 0.0)] {
            let board = with_camera(kind, "camera-1", value);
            let score = |weight: u32| score_scenes(&stage, &set(&[(key, weight.into())]), &board, 0)[0].score;
            assert!((score(1) - 8.75 / 9.0 * 0.8).abs() < 1e-9);
            assert!((score(2) - 0.583).abs() < 0.001);
            assert!((score(3) - 0.389).abs() < 0.001);
            assert!(near(score(5), 0.0));
            assert!(near(score(0), 8.75 / 9.0));
        }
    }

    #[test]
    fn a_wide_camera_without_a_face_costs_nothing() {
        let stage = stage_two_people();
        let board = with_camera(FACE_VISIBLE, "camera-3", 0.0);
        let scores = score_scenes(&stage, &Config::default(), &board, 0);
        assert!(near(scores[2].score, 5.5 / 9.0));
        let nobody = scene("nobody", vec![camera("n", Shot::Close, 3, &[])]);
        assert!(near(face(&nobody, &set_of(&["n"])), 1.0));
    }
}
