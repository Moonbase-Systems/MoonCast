//! Who speaks, read from the channel meters.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::config::Config;
use crate::protocol::Levels;
use crate::signal::{AUDIO_LEVEL, Observation, SPEAKING};
use crate::stage::Stage;

/// A channel this much quieter than the loudest microphone is crosstalk, not speech.
pub const CROSSTALK_DB: f64 = 12.0;
/// How long a signal of this tool counts.
pub const TTL_MS: u64 = 500;
/// What a level without a number counts as.
const SILENCE_DB: f64 = -120.0;

/// Marks a person as speaking while a microphone of theirs is loud enough.
#[derive(Debug, Default)]
pub struct Speaker {
    last_over_ms: HashMap<String, u64>,
}

impl Speaker {
    pub fn on_levels(
        &mut self,
        levels: &Levels,
        stage: &Stage,
        config: &Config,
        now_ms: u64,
        out: &mut Vec<Observation>,
    ) {
        if config.speaker.active_weight().is_none() {
            self.last_over_ms.clear();
            return;
        }
        // Each microphone with a reading.
        let readings: Vec<(&str, f64)> = stage
            .microphones
            .iter()
            .filter_map(|microphone| {
                levels
                    .channels
                    .iter()
                    .find(|channel| channel.channel_id == microphone.channel_id)
                    .map(|channel| (microphone.person_id.as_str(), channel.rms_db.unwrap_or(SILENCE_DB)))
            })
            .collect();
        let Some(loudest) = readings.iter().map(|&(_, rms)| rms).reduce(f64::max) else {
            return;
        };
        // Loudest microphone of each person.
        let mut per_person: BTreeMap<&str, f64> = BTreeMap::new();
        for &(person, rms) in &readings {
            if rms >= config.speech_threshold_db && rms >= loudest - CROSSTALK_DB {
                self.last_over_ms.insert(person.to_owned(), now_ms);
            }
            per_person
                .entry(person)
                .and_modify(|best| *best = best.max(rms))
                .or_insert(rms);
        }
        for (person, rms) in per_person {
            let speaking = self
                .last_over_ms
                .get(person)
                .is_some_and(|&last| now_ms.saturating_sub(last) <= config.speaker_hold_ms);
            let value = if speaking { 1.0 } else { 0.0 };
            out.push(Observation::person(SPEAKING, person, value, now_ms, TTL_MS));
            let level = ((rms + 60.0) / 60.0).clamp(0.0, 1.0);
            out.push(Observation::person(AUDIO_LEVEL, person, level, now_ms, TTL_MS));
        }
    }

    pub fn reset(&mut self) {
        self.last_over_ms.clear();
    }

    pub fn retain_people(&mut self, people: &BTreeSet<String>) {
        self.last_over_ms.retain(|person, _| people.contains(person));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::Microphone;
    use crate::testing::{levels, stage_two_people};

    fn run(speaker: &mut Speaker, stage: &Stage, channels: &[(&str, f64)], now: u64) -> Vec<Observation> {
        let mut out = Vec::new();
        speaker.on_levels(&levels(channels), stage, &Config::default(), now, &mut out);
        out
    }

    fn value(out: &[Observation], kind: &str, person: &str) -> Option<f64> {
        out.iter()
            .find(|o| o.kind == kind && o.subject.id == person)
            .map(|o| o.value)
    }

    fn speaking(out: &[Observation], person: &str) -> Option<f64> {
        value(out, SPEAKING, person)
    }

    #[test]
    fn the_threshold_decides() {
        let stage = stage_two_people();
        let out = run(&mut Speaker::default(), &stage, &[("ch-anna", -20.0)], 0);
        assert_eq!(speaking(&out, "anna"), Some(1.0));
        let out = run(&mut Speaker::default(), &stage, &[("ch-anna", -45.0)], 0);
        assert_eq!(speaking(&out, "anna"), Some(0.0));
    }

    #[test]
    fn hold_keeps_the_speaker() {
        let stage = stage_two_people();
        let mut speaker = Speaker::default();
        run(&mut speaker, &stage, &[("ch-anna", -20.0)], 1000);
        let mut at = |now| speaking(&run(&mut speaker, &stage, &[("ch-anna", -60.0)], now), "anna");
        assert_eq!(at(1100), Some(1.0));
        assert_eq!(at(2000), Some(1.0));
        assert_eq!(at(2001), Some(0.0));
    }

    #[test]
    fn crosstalk_more_than_12_db_below_the_loudest_does_not_speak() {
        let stage = stage_two_people();
        let loud_and_leak = [("ch-anna", -20.0), ("ch-marek", -35.0)];
        let out = run(&mut Speaker::default(), &stage, &loud_and_leak, 0);
        assert_eq!(speaking(&out, "anna"), Some(1.0));
        assert_eq!(speaking(&out, "marek"), Some(0.0));
        let both = [("ch-anna", -22.0), ("ch-marek", -25.0)];
        let out = run(&mut Speaker::default(), &stage, &both, 0);
        assert_eq!(speaking(&out, "marek"), Some(1.0));
    }

    #[test]
    fn a_missing_reading_makes_no_signal() {
        let stage = stage_two_people();
        let channels = [("ch-anna", -20.0), ("ch-other", -10.0)];
        let out = run(&mut Speaker::default(), &stage, &channels, 0);
        assert_eq!(speaking(&out, "marek"), None);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn two_microphones_of_one_person_speak_as_one() {
        let mut stage = stage_two_people();
        stage.microphones.push(Microphone {
            channel_id: "ch-anna-2".to_owned(),
            person_id: "anna".to_owned(),
        });
        let channels = [("ch-anna", -50.0), ("ch-anna-2", -20.0)];
        let out = run(&mut Speaker::default(), &stage, &channels, 0);
        assert_eq!(out.len(), 2);
        assert_eq!(speaking(&out, "anna"), Some(1.0));
        assert!((value(&out, AUDIO_LEVEL, "anna").expect("level") - 40.0 / 60.0).abs() < 1e-9);
    }

    #[test]
    fn a_disabled_tool_makes_no_signal() {
        let mut config = Config::default();
        config.speaker.enabled = false;
        let mut out = Vec::new();
        Speaker::default().on_levels(
            &levels(&[("ch-anna", -20.0)]),
            &stage_two_people(),
            &config,
            0,
            &mut out,
        );
        assert!(out.is_empty());
    }
}
