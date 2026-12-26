//! Which scene should be on Program, if not the current one.

use std::cmp::Ordering;

use crate::protocol::Score;
use crate::rules;
use crate::stage::Stage;

/// Scores closer than this are equal.
const EQUAL: f64 = 1e-9;

/// The best scene. Of equal scores the one that shows more people wins, then the one with the
/// higher mean camera priority, then the earlier one: in silence the wide shot of everybody beats a
/// wide shot of some.
pub fn best<'a>(scores: impl IntoIterator<Item = &'a Score>, stage: &Stage) -> Option<&'a Score> {
    scores.into_iter().reduce(|best, next| {
        let ahead = if next.score > best.score + EQUAL {
            true
        } else if next.score < best.score - EQUAL {
            false
        } else {
            preference(&next.scene_id, &best.scene_id, stage) == Ordering::Greater
        };
        if ahead { next } else { best }
    })
}

/// Which of two scenes with equal scores is the better picture.
fn preference(a: &str, b: &str, stage: &Stage) -> Ordering {
    let (Some(a), Some(b)) = (stage.scene(a), stage.scene(b)) else {
        return Ordering::Equal;
    };
    let priority = rules::priority(a).total_cmp(&rules::priority(b));
    a.people.len().cmp(&b.people.len()).then(priority)
}

/// `scene` is at least `margin` better than `current`.
pub fn leads(scene: &Score, current: &Score, margin: f64) -> bool {
    scene.scene_id != current.scene_id && scene.score - current.score >= margin - 1e-9
}

/// The scene to go to from `current`: the best of `scores` when it leads by `margin`. `announced`
/// is the scene already announced: it stays the target while nothing scores higher than it.
/// How long a shot has to last is the caller's business.
pub fn target<'a>(
    scores: &[&'a Score],
    current: &Score,
    announced: Option<&str>,
    margin: f64,
    stage: &Stage,
) -> Option<&'a Score> {
    let best = best(scores.iter().copied(), stage)?;
    let kept = announced
        .and_then(|id| scores.iter().copied().find(|score| score.scene_id == id))
        .filter(|score| {
            score.score >= best.score - EQUAL && preference(&best.scene_id, &score.scene_id, stage) != Ordering::Greater
        });
    let candidate = kept.unwrap_or(best);
    leads(candidate, current, margin).then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::Shot;
    use crate::testing::{camera, scene};

    fn score(id: &str, value: f64) -> Score {
        Score {
            scene_id: id.to_owned(),
            score: value,
            contributions: Vec::new(),
        }
    }

    fn run(scores: &[Score], current: &str, announced: Option<&str>) -> Option<String> {
        let refs: Vec<&Score> = scores.iter().collect();
        let current = scores.iter().find(|s| s.scene_id == current).expect("current");
        target(&refs, current, announced, 0.15, &Stage::default()).map(|s| s.scene_id.clone())
    }

    #[test]
    fn a_lead_below_the_margin_does_not_switch() {
        assert_eq!(run(&[score("a", 0.3), score("b", 0.44)], "a", None), None);
        let ahead = [score("a", 0.3), score("b", 0.45)];
        assert_eq!(run(&ahead, "a", None).as_deref(), Some("b"));
    }

    #[test]
    fn a_tie_goes_to_the_earlier_scene_and_the_best_scene_stays() {
        let tie = [score("x", 0.1), score("a", 0.5), score("b", 0.5)];
        assert_eq!(run(&tie, "x", None).as_deref(), Some("a"));
        assert_eq!(run(&tie, "a", None), None);
        assert_eq!(run(&tie, "b", None), None);
    }

    #[test]
    fn the_announced_scene_stays_until_another_is_better() {
        let tie = [score("x", 0.1), score("a", 0.5), score("b", 0.5)];
        assert_eq!(run(&tie, "x", Some("b")).as_deref(), Some("b"));
        let better = [score("x", 0.1), score("a", 0.6), score("b", 0.5)];
        assert_eq!(run(&better, "x", Some("b")).as_deref(), Some("a"));
    }

    /// Two wide shots of some, one of everybody and one of everybody with a higher priority.
    fn wides() -> Stage {
        let wide = |id: &str, priority: u8, people: &[&str]| scene(id, vec![camera(id, Shot::Wide, priority, people)]);
        Stage {
            scenes: vec![
                wide("some", 3, &["anna", "marek"]),
                wide("more-priority", 5, &["ola", "jan"]),
                wide("all", 1, &["anna", "marek", "ola", "jan"]),
                wide("all-preferred", 4, &["anna", "marek", "ola", "jan"]),
                wide("all-preferred-too", 4, &["anna", "marek", "ola", "jan"]),
            ],
            ..Stage::default()
        }
    }

    fn winner(ids: &[&str], value: f64) -> String {
        let scores: Vec<Score> = ids.iter().map(|id| score(id, value)).collect();
        best(&scores, &wides()).expect("a best scene").scene_id.clone()
    }

    #[test]
    fn of_equal_scores_more_people_then_priority_then_order_win() {
        assert_eq!(winner(&["some", "all"], 0.5), "all");
        assert_eq!(winner(&["some", "more-priority"], 0.5), "more-priority");
        assert_eq!(winner(&["more-priority", "all"], 0.5), "all");
        assert_eq!(winner(&["all", "all-preferred"], 0.5), "all-preferred");
        assert_eq!(winner(&["all-preferred", "all-preferred-too"], 0.5), "all-preferred");
    }

    #[test]
    fn a_higher_score_beats_any_preference() {
        let scores = [score("some", 0.6), score("all-preferred", 0.5)];
        assert_eq!(best(&scores, &wides()).expect("best").scene_id, "some");
    }

    #[test]
    fn an_announced_scene_gives_way_to_a_preferred_one_of_the_same_score() {
        let scores = [score("x", 0.1), score("some", 0.5), score("all", 0.5)];
        let refs: Vec<&Score> = scores.iter().collect();
        let found = target(&refs, &scores[0], Some("some"), 0.15, &wides()).expect("target");
        assert_eq!(found.scene_id, "all");
    }
}
