//! Which scene should be on Program, if not the current one.

use crate::protocol::Score;

/// The best scene. The earlier one wins a tie.
pub fn best<'a>(scores: impl IntoIterator<Item = &'a Score>) -> Option<&'a Score> {
    scores
        .into_iter()
        .reduce(|best, next| if next.score > best.score { next } else { best })
}

/// `scene` is at least `margin` better than `current`.
pub fn leads(scene: &Score, current: &Score, margin: f64) -> bool {
    scene.scene_id != current.scene_id && scene.score - current.score >= margin - 1e-9
}

/// The scene to go to from `current`: the best of `scores` when it leads by `margin`. `announced`
/// is the scene already announced: it stays the target while nothing scores higher than it.
/// How long a shot has to last is the caller's business.
pub fn target<'a>(scores: &[&'a Score], current: &Score, announced: Option<&str>, margin: f64) -> Option<&'a Score> {
    let best = best(scores.iter().copied())?;
    let kept = announced
        .and_then(|id| scores.iter().copied().find(|score| score.scene_id == id))
        .filter(|score| score.score >= best.score - 1e-9);
    let candidate = kept.unwrap_or(best);
    leads(candidate, current, margin).then_some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        target(&refs, current, announced, 0.15).map(|s| s.scene_id.clone())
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
}
