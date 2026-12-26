//! Signals: what a tool saw, for a while.

use std::collections::{BTreeSet, HashMap};

use crate::protocol::{self, Subject, SubjectKind};

pub const SPEAKING: &str = "speaking";
pub const AUDIO_LEVEL: &str = "audio_level";
pub const OCCLUDED: &str = "occluded";
pub const FACE_VISIBLE: &str = "face_visible";

/// One observation of one tool.
#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    pub kind: &'static str,
    pub subject: Subject,
    /// 0..1.
    pub value: f64,
    /// 0..1.
    pub confidence: f64,
    pub at_ms: u64,
    /// How long it counts.
    pub ttl_ms: u64,
}

impl Observation {
    pub fn person(kind: &'static str, id: &str, value: f64, at_ms: u64, ttl_ms: u64) -> Self {
        Self::new(kind, SubjectKind::Person, id, value, at_ms, ttl_ms)
    }

    pub fn camera(kind: &'static str, id: &str, value: f64, at_ms: u64, ttl_ms: u64) -> Self {
        Self::new(kind, SubjectKind::Camera, id, value, at_ms, ttl_ms)
    }

    fn new(kind: &'static str, subject: SubjectKind, id: &str, value: f64, at_ms: u64, ttl_ms: u64) -> Self {
        Self {
            kind,
            subject: Subject {
                kind: subject,
                id: id.to_owned(),
            },
            value,
            confidence: 1.0,
            at_ms,
            ttl_ms,
        }
    }

    /// Valid while `now_ms < at_ms + ttl_ms`.
    pub fn alive(&self, now_ms: u64) -> bool {
        now_ms < self.at_ms.saturating_add(self.ttl_ms)
    }
}

/// The newest observation for each kind and subject.
#[derive(Debug, Default)]
pub struct SignalBoard {
    items: HashMap<(&'static str, Subject), Observation>,
}

impl SignalBoard {
    pub fn put(&mut self, observation: Observation) {
        let key = (observation.kind, observation.subject.clone());
        self.items.insert(key, observation);
    }

    /// Drop the expired ones.
    pub fn prune(&mut self, now_ms: u64) {
        self.items.retain(|_, observation| observation.alive(now_ms));
    }

    /// Drop one kind (its tool was turned off).
    pub fn remove_kind(&mut self, kind: &str) {
        self.items.retain(|(of, _), _| *of != kind);
    }

    pub fn retain_people(&mut self, people: &BTreeSet<String>) {
        self.items
            .retain(|(_, subject), _| subject.kind != SubjectKind::Person || people.contains(&subject.id));
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    fn subjects(&self, kind: &str, now_ms: u64, matches: impl Fn(f64) -> bool) -> BTreeSet<String> {
        self.items
            .values()
            .filter(|o| o.kind == kind && o.alive(now_ms) && matches(o.value))
            .map(|o| o.subject.id.clone())
            .collect()
    }

    /// People with a live `speaking` of 0.5 or more.
    pub fn speakers(&self, now_ms: u64) -> BTreeSet<String> {
        self.subjects(SPEAKING, now_ms, |value| value >= 0.5)
    }

    /// Cameras with a live `occluded` of 0.5 or more.
    pub fn occluded_cameras(&self, now_ms: u64) -> BTreeSet<String> {
        self.subjects(OCCLUDED, now_ms, |value| value >= 0.5)
    }

    /// Cameras with a live `face_visible` below 0.5.
    pub fn faceless_cameras(&self, now_ms: u64) -> BTreeSet<String> {
        self.subjects(FACE_VISIBLE, now_ms, |value| value < 0.5)
    }

    /// The live signals as `status` carries them, sorted by subject and kind.
    pub fn wire(&self, now_ms: u64) -> Vec<protocol::Signal> {
        let mut alive: Vec<&Observation> = self.items.values().filter(|o| o.alive(now_ms)).collect();
        alive.sort_by(|a, b| (&a.subject.id, a.kind).cmp(&(&b.subject.id, b.kind)));
        alive
            .into_iter()
            .map(|o| protocol::Signal {
                kind: o.kind,
                subject: o.subject.clone(),
                value: o.value.clamp(0.0, 1.0),
                confidence: o.confidence.clamp(0.0, 1.0),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signal_lives_until_at_plus_ttl() {
        let observation = Observation::person(SPEAKING, "anna", 1.0, 1000, 500);
        assert!(observation.alive(1499));
        assert!(!observation.alive(1500));
    }

    #[test]
    fn speakers_reads_only_live_speaking_signals_of_half_or_more() {
        let mut board = SignalBoard::default();
        board.put(Observation::person(SPEAKING, "anna", 1.0, 1000, 500));
        board.put(Observation::person(SPEAKING, "marek", 0.4, 1000, 500));
        board.put(Observation::person(SPEAKING, "ola", 1.0, 0, 500));
        board.put(Observation::person(AUDIO_LEVEL, "jan", 1.0, 1000, 500));
        assert_eq!(board.speakers(1100), BTreeSet::from(["anna".to_owned()]));
        board.retain_people(&BTreeSet::new());
        assert!(board.speakers(1100).is_empty());
    }
}
