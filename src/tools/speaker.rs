//! Who speaks, read from the channel meters.
//!
//! Each reading goes through three steps. A microphone hears voice when it reaches the threshold and
//! is at most `crosstalkDb` below the loudest microphone. A person talks once they have had
//! `attackMs` of voice without a long pause. The one who has the floor keeps it: somebody else is added only after talking over them for
//! `overlapMs`, and takes the floor at once when they pause.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::config::Config;
use crate::protocol::Levels;
use crate::signal::{AUDIO_LEVEL, Observation, SPEAKING};
use crate::stage::Stage;

/// How long a signal of this tool counts.
pub const TTL_MS: u64 = 500;
/// A pause up to this long is part of talking: the breath between two words or sentences.
pub const PAUSE_MS: u64 = 300;
/// What a level without a number counts as.
const SILENCE_DB: f64 = -120.0;
/// The most voice one reading stands for, when readings were lost.
const MAX_STEP_MS: u64 = 100;
/// The voice the first reading stands for: one of 15 a second.
const FIRST_STEP_MS: u64 = 67;

/// The voice of one person.
#[derive(Debug, Clone, Copy, Default)]
struct Voice {
    /// The last reading with voice.
    heard_at: u64,
    /// Since when they talk without a long pause.
    since: u64,
    /// How much voice there was since then.
    voiced: u64,
    /// The last time they talked, once past the attack time.
    last_talk: Option<u64>,
}

/// Marks a person as speaking from what their microphones hear.
#[derive(Debug, Default)]
pub struct Speaker {
    voices: HashMap<String, Voice>,
    /// Who counts as speaking.
    speaking: BTreeSet<String>,
    last_reading_ms: Option<u64>,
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
            self.reset();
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
        let step = self
            .last_reading_ms
            .replace(now_ms)
            .map_or(FIRST_STEP_MS, |last| now_ms.saturating_sub(last).min(MAX_STEP_MS));
        // Loudest microphone of each person, and whether one of them hears their voice.
        let mut per_person: BTreeMap<&str, (f64, bool)> = BTreeMap::new();
        for &(person, rms) in &readings {
            let voice = rms >= config.speech_threshold_db && rms >= loudest - config.crosstalk_db;
            let entry = per_person.entry(person).or_insert((rms, voice));
            entry.0 = entry.0.max(rms);
            entry.1 |= voice;
        }
        let talking = self.talking(&per_person, config, step, now_ms);
        self.floor(&talking, config, now_ms);
        for (person, (rms, _)) in per_person {
            let value = if self.speaking.contains(person) { 1.0 } else { 0.0 };
            out.push(Observation::person(SPEAKING, person, value, now_ms, TTL_MS));
            let level = ((rms + 60.0) / 60.0).clamp(0.0, 1.0);
            out.push(Observation::person(AUDIO_LEVEL, person, level, now_ms, TTL_MS));
        }
    }

    /// Who talks now: past the attack time and not in a long pause.
    fn talking(
        &mut self,
        per_person: &BTreeMap<&str, (f64, bool)>,
        config: &Config,
        step: u64,
        now_ms: u64,
    ) -> BTreeSet<String> {
        let mut talking = BTreeSet::new();
        for (&person, &(_, voice)) in per_person {
            let state = self.voices.entry(person.to_owned()).or_default();
            if voice {
                if state.voiced == 0 || now_ms.saturating_sub(state.heard_at) > PAUSE_MS {
                    state.since = now_ms;
                    state.voiced = 0;
                }
                state.voiced += step.max(1);
                state.heard_at = now_ms;
            }
            let fresh = state.voiced > 0 && now_ms.saturating_sub(state.heard_at) <= PAUSE_MS;
            if fresh && state.voiced >= config.speaker_attack_ms {
                state.last_talk = Some(state.heard_at);
                talking.insert(person.to_owned());
            }
        }
        talking
    }

    /// Updates who counts as speaking.
    fn floor(&mut self, talking: &BTreeSet<String>, config: &Config, now_ms: u64) {
        let voices = &self.voices;
        let held = |person: &String| {
            voices
                .get(person)
                .and_then(|voice| voice.last_talk)
                .is_some_and(|at| now_ms.saturating_sub(at) <= config.speaker_hold_ms)
        };
        if config.overlap_ms == 0 {
            self.speaking = voices.keys().filter(|person| held(person)).cloned().collect();
            return;
        }
        self.speaking.retain(held);
        if talking.is_subset(&self.speaking) {
            return;
        }
        let since = |person: &String| voices.get(person).map_or(now_ms, |voice| voice.since);
        // Since when somebody who has the floor talks.
        let floor = self
            .speaking
            .iter()
            .filter(|person| talking.contains(*person))
            .map(since)
            .min();
        match floor {
            // Nobody has the floor, or they pause: it goes over to who talks.
            None => self.speaking.clone_from(talking),
            Some(floor) => {
                for person in talking {
                    if now_ms.saturating_sub(since(person).max(floor)) >= config.overlap_ms {
                        self.speaking.insert(person.clone());
                    }
                }
            }
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn retain_people(&mut self, people: &BTreeSet<String>) {
        self.voices.retain(|person, _| people.contains(person));
        self.speaking.retain(|person| people.contains(person));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stage::Microphone;
    use crate::testing::{immediate, levels, set, stage_two_people};

    fn run(speaker: &mut Speaker, stage: &Stage, channels: &[(&str, f64)], now: u64) -> Vec<Observation> {
        let mut out = Vec::new();
        speaker.on_levels(&levels(channels), stage, &immediate_config(), now, &mut out);
        out
    }

    /// A single reading counts at once, with the bleed margin of 12 dB.
    fn immediate_config() -> Config {
        set(&immediate(&[]))
    }

    /// Feeds readings 15 times a second and says who counts as speaking after the last one.
    fn feed(speaker: &mut Speaker, config: &Config, clock: &mut u64, ms: u64, anna: f64, marek: f64) -> (bool, bool) {
        let stage = stage_two_people();
        let end = *clock + ms;
        let mut out = Vec::new();
        while *clock < end {
            out.clear();
            let channels = [("ch-anna", anna), ("ch-marek", marek)];
            speaker.on_levels(&levels(&channels), &stage, config, *clock, &mut out);
            *clock += 67;
        }
        (
            speaking(&out, "anna") == Some(1.0),
            speaking(&out, "marek") == Some(1.0),
        )
    }

    #[test]
    fn a_sound_shorter_than_the_attack_time_is_not_speech() {
        let (mut speaker, config, mut t) = (Speaker::default(), Config::default(), 0);
        assert_eq!(feed(&mut speaker, &config, &mut t, 134, -20.0, -60.0), (false, false));
        assert_eq!(feed(&mut speaker, &config, &mut t, 1000, -60.0, -60.0), (false, false));
        assert_eq!(feed(&mut speaker, &config, &mut t, 402, -20.0, -60.0), (true, false));
    }

    #[test]
    fn a_short_pause_does_not_restart_the_attack_time() {
        let (mut speaker, config, mut t) = (Speaker::default(), Config::default(), 0);
        feed(&mut speaker, &config, &mut t, 200, -20.0, -60.0);
        feed(&mut speaker, &config, &mut t, 200, -60.0, -60.0);
        assert!(feed(&mut speaker, &config, &mut t, 134, -20.0, -60.0).0);
    }

    #[test]
    fn a_voice_within_the_bleed_margin_counts_and_a_quieter_one_does_not() {
        let (mut t, mut config) = (0, set(&[("speaker.crosstalkDb", 6.into())]));
        assert_eq!(
            feed(&mut Speaker::default(), &config, &mut t, 1000, -20.0, -28.0),
            (true, false)
        );
        config = set(&[("speaker.crosstalkDb", 10.into())]);
        assert_eq!(
            feed(&mut Speaker::default(), &config, &mut t, 1000, -20.0, -28.0),
            (true, true)
        );
    }

    #[test]
    fn talking_over_briefly_does_not_add_a_speaker() {
        let (mut speaker, config, mut t) = (Speaker::default(), Config::default(), 0);
        feed(&mut speaker, &config, &mut t, 2000, -20.0, -60.0);
        assert_eq!(feed(&mut speaker, &config, &mut t, 1000, -20.0, -22.0), (true, false));
        assert_eq!(feed(&mut speaker, &config, &mut t, 2000, -20.0, -60.0), (true, false));
    }

    #[test]
    fn talking_together_for_the_overlap_time_makes_a_conversation() {
        let (mut speaker, config, mut t) = (Speaker::default(), Config::default(), 0);
        feed(&mut speaker, &config, &mut t, 2000, -20.0, -60.0);
        assert_eq!(feed(&mut speaker, &config, &mut t, 2200, -20.0, -22.0), (true, true));
        // One stops: they still count for the hold time, then the other has the floor alone.
        assert_eq!(feed(&mut speaker, &config, &mut t, 700, -20.0, -60.0), (true, true));
        assert_eq!(feed(&mut speaker, &config, &mut t, 700, -20.0, -60.0), (true, false));
    }

    #[test]
    fn who_takes_over_after_a_pause_gets_the_floor_at_once() {
        let (mut speaker, config, mut t) = (Speaker::default(), Config::default(), 0);
        feed(&mut speaker, &config, &mut t, 2000, -20.0, -60.0);
        // Anna stops and Marek starts: no conversation, no wait for her hold time.
        assert_eq!(feed(&mut speaker, &config, &mut t, 536, -60.0, -20.0), (false, true));
    }

    #[test]
    fn two_who_start_together_both_count() {
        let (mut t, config) = (0, Config::default());
        assert_eq!(
            feed(&mut Speaker::default(), &config, &mut t, 600, -20.0, -22.0),
            (true, true)
        );
    }

    #[test]
    fn silence_after_the_hold_time_leaves_nobody() {
        let (mut speaker, config, mut t) = (Speaker::default(), Config::default(), 0);
        feed(&mut speaker, &config, &mut t, 2000, -20.0, -60.0);
        assert!(feed(&mut speaker, &config, &mut t, 900, -60.0, -60.0).0);
        assert_eq!(feed(&mut speaker, &config, &mut t, 300, -60.0, -60.0), (false, false));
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
    fn crosstalk_beyond_the_margin_does_not_speak() {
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
