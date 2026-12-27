//! The director on a virtual clock. The scenarios of the old director of Bridge run with no
//! announcement time (`cutDelayMs` 0) and give the same times.

use serde_json::Value;

use super::*;
use crate::protocol::{Hello, NextCancelled};
use crate::testing::{grey, immediate, levels, set, stage_two_people};

const LOUD: f64 = -20.0;
const QUIET: f64 = -60.0;

const ANNA: &str = "scene-anna";
const MAREK: &str = "scene-marek";
const WIDE: &str = "scene-wide";

#[derive(Debug, Clone, PartialEq)]
struct Cut {
    at: u64,
    scene: String,
    next: Option<String>,
    reason: Reason,
}

struct Rig {
    director: Director,
    mode: &'static str,
    paused: bool,
    program: String,
    /// Every message but `status`, with its time.
    sent: Vec<(u64, Outgoing)>,
}

impl Rig {
    /// A speaker tool that counts a single reading at once, unless `values` say otherwise.
    fn new(mode: &'static str, program: &str, values: &[(&str, Value)]) -> Self {
        Self::with_defaults(mode, program, &immediate(values))
    }

    /// The default settings, with some keys changed.
    fn with_defaults(mode: &'static str, program: &str, values: &[(&str, Value)]) -> Self {
        let mut director = Director::new();
        director.handle(Incoming::Hello(Hello { api: 1 }), 0);
        let mut out = Vec::new();
        director.set_stage(stage_two_people(), &mut out);
        director.set_config(set(values), &mut out);
        let mut rig = Self {
            director,
            mode,
            paused: false,
            program: program.to_owned(),
            sent: Vec::new(),
        };
        rig.state(0, "start");
        rig
    }

    /// Auto, no announcement time.
    fn auto(program: &str) -> Self {
        Self::new("auto", program, &[("cutDelayMs", 0.into())])
    }

    fn state(&mut self, now: u64, cause: &str) {
        let state = State {
            mode: self.mode.to_owned(),
            paused: self.paused,
            can_cut: self.mode == "auto" && !self.paused,
            program_scene_id: Some(self.program.clone()),
            cause: cause.to_owned(),
        };
        let out = self.director.handle(Incoming::State(state), now);
        self.sent.extend(out.into_iter().map(|message| (now, message)));
    }

    fn pick(&mut self, now: u64, scene: &str) {
        scene.clone_into(&mut self.program);
        self.state(now, "operator");
    }

    fn feed(&mut self, now: u64, anna: f64, marek: f64) {
        self.director
            .on_levels(&levels(&[("ch-anna", anna), ("ch-marek", marek)]), now);
    }

    /// One tick; a cut is accepted at once, as Bridge does.
    fn tick(&mut self, now: u64) -> Option<Cut> {
        let mut cut = None;
        for message in self.director.tick(now) {
            match &message {
                Outgoing::Status { .. } => continue,
                Outgoing::Cut { scene_id, next, reason } => {
                    cut = Some(Cut {
                        at: now,
                        scene: scene_id.clone(),
                        next: next.clone(),
                        reason: reason.clone(),
                    });
                }
                _ => {}
            }
            self.sent.push((now, message));
        }
        if let Some(cut) = &cut {
            self.answer(now, &cut.scene, None);
        }
        cut
    }

    fn answer(&mut self, now: u64, scene: &str, code: Option<&str>) {
        let result = CutResult {
            scene_id: scene.to_owned(),
            ok: code.is_none(),
            code: code.map(str::to_owned),
        };
        self.director.handle(Incoming::CutResult(result), now);
        if code.is_none() {
            scene.clone_into(&mut self.program);
            self.state(now, "director");
        }
    }

    /// Steps of 50 ms from `from` to `to`, levels from `voices`.
    fn run(&mut self, from: u64, to: u64, voices: impl Fn(u64) -> (f64, f64)) -> Vec<Cut> {
        (from..=to)
            .step_by(50)
            .filter_map(|now| {
                let (anna, marek) = voices(now);
                self.feed(now, anna, marek);
                self.tick(now)
            })
            .collect()
    }

    /// (time, scene, `inMs`) of each `next`; a withdrawal has no scene.
    fn nexts(&self) -> Vec<(u64, Option<&str>, Option<u64>)> {
        self.sent
            .iter()
            .filter_map(|(at, message)| match message {
                Outgoing::Next { scene_id, in_ms, .. } => Some((*at, scene_id.as_deref(), *in_ms)),
                _ => None,
            })
            .collect()
    }

    fn score(&self, scene: &str) -> f64 {
        let score = self.director.scores.iter().find(|s| s.scene_id == scene);
        score.expect("score").score
    }
}

fn anna_speaks(_: u64) -> (f64, f64) {
    (LOUD, QUIET)
}

fn brief(cuts: &[Cut]) -> Vec<(u64, &str, &str)> {
    cuts.iter()
        .map(|cut| (cut.at, cut.scene.as_str(), cut.reason.code.as_str()))
        .collect()
}

#[test]
fn two_microphones_drive_the_program() {
    let mut rig = Rig::auto(WIDE);
    let mut cuts = Vec::new();
    for now in (0..=13_000).step_by(100) {
        let (anna, marek) = match now {
            0..=4900 => (LOUD, QUIET),
            6000..=11_900 => (QUIET, LOUD),
            _ => (QUIET, QUIET),
        };
        rig.feed(now, anna, marek);
        cuts.extend(rig.tick(now));
    }
    assert_eq!(
        brief(&cuts),
        [
            (0, ANNA, "speaker"),
            // Anna's hold keeps her on Program through the pause.
            (6000, MAREK, "speaker"),
            // Marek's hold ends at 12900: silence, wide.
            (13_000, WIDE, "silence_wide"),
        ]
    );
    assert_eq!(cuts[0].reason.person_id.as_deref(), Some("anna"));
    assert_eq!(cuts[0].reason.camera_id.as_deref(), Some("camera-1"));
    assert_eq!(cuts[1].reason.person_id.as_deref(), Some("marek"));
}

/// With `overlapMs` 0 (as before 0.2.0): Marek starts the moment Anna stops and for `holdMs` both count as speaking, so the wide shot leads
/// first and then lasts the shortest shot. An announcement longer than the hold skips it.
#[test]
fn with_the_default_settings_a_handover_goes_straight_to_the_new_speaker() {
    let voices = |now: u64| if now < 5000 { (LOUD, QUIET) } else { (QUIET, LOUD) };
    let mut rig = Rig::with_defaults("auto", WIDE, &[]);
    let cuts = rig.run(0, 12_000, voices);
    assert_eq!(
        brief(&cuts).iter().map(|cut| cut.1).collect::<Vec<_>>(),
        [ANNA, MAREK],
        "{cuts:?}"
    );
    assert!((5500..=6500).contains(&cuts[1].at), "{cuts:?}");
}

#[test]
fn with_the_default_settings_a_conversation_still_gets_the_wide_shot() {
    let mut rig = Rig::with_defaults("auto", ANNA, &[]);
    let cuts = rig.run(0, 12_000, |now| if now < 4000 { (LOUD, QUIET) } else { (LOUD, LOUD) });
    assert_eq!(
        brief(&cuts).iter().map(|cut| cut.1).collect::<Vec<_>>(),
        [WIDE],
        "{cuts:?}"
    );
    assert!((5500..=6500).contains(&cuts[0].at), "{cuts:?}");
}

#[test]
fn a_handover_without_a_pause_goes_through_the_wide_shot() {
    let voices = |now: u64| if now < 5000 { (LOUD, QUIET) } else { (QUIET, LOUD) };
    let mut rig = Rig::new("auto", WIDE, &[("cutDelayMs", 500.into())]);
    assert_eq!(
        brief(&rig.run(0, 12_000, voices)),
        [
            (500, ANNA, "speaker"),
            (5500, WIDE, "speaker"),
            (8500, MAREK, "speaker")
        ]
    );
    let mut rig = Rig::new("auto", WIDE, &[("cutDelayMs", 1200.into())]);
    let cuts = rig.run(0, 12_000, voices);
    assert_eq!(brief(&cuts)[1].1, MAREK, "{cuts:?}");
}

#[test]
fn scores_match_the_numbers_of_the_old_director() {
    let mut rig = Rig::auto(ANNA);
    rig.run(0, 100, anna_speaks);
    assert!((rig.score(ANNA) - 0.972).abs() < 0.001);
    assert!((rig.score(WIDE) - 0.611).abs() < 0.001);
    assert!((rig.score(MAREK) - 0.083).abs() < 0.001);
}

#[test]
fn alternating_speakers_switch_at_most_once_per_min_shot() {
    for turn in [1000, 2000] {
        let mut rig = Rig::auto(WIDE);
        let cuts = rig.run(0, 20_000, |now| {
            if (now / turn) % 2 == 0 {
                (LOUD, QUIET)
            } else {
                (QUIET, LOUD)
            }
        });
        assert!(!cuts.is_empty());
        assert!(
            cuts.windows(2).all(|pair| pair[1].at - pair[0].at >= 3000),
            "{turn}: {cuts:?}"
        );
    }
}

#[test]
fn a_cut_is_announced_and_then_made() {
    let mut rig = Rig::new("auto", WIDE, &[]);
    let cuts = rig.run(0, 2000, anna_speaks);
    assert_eq!(rig.nexts(), [(500, Some(ANNA), Some(500))]);
    assert_eq!(brief(&cuts), [(1000, ANNA, "speaker")]);
    assert_eq!(cuts[0].next.as_deref(), Some("n-1"));
}

#[test]
fn during_the_shortest_shot_the_announcement_counts_down_the_rest() {
    // Shorter than the voice hold, so that the wide shot is announced in between.
    let mut rig = Rig::new(
        "auto",
        WIDE,
        &[("cutDelayMs", 500.into()), ("announceAfterMs", 0.into())],
    );
    rig.run(0, 1000, anna_speaks);
    // Marek takes over right after the cut at 500; Anna's hold ends at 2000.
    let cuts = rig.run(1050, 6000, |_| (QUIET, LOUD));
    let (at, scene, in_ms) = rig.nexts()[1];
    // First both speak (the wide shot), and the shot has to last until 3500.
    assert_eq!(scene, Some(WIDE));
    assert_eq!(Some(3500 - at), in_ms);
    assert_eq!(brief(&cuts), [(3500, MAREK, "speaker")]);
}

#[test]
fn a_lead_that_is_lost_withdraws_the_announcement() {
    let mut rig = Rig::new(
        "auto",
        WIDE,
        &[
            ("cutDelayMs", 2000.into()),
            ("speaker.holdMs", 0.into()),
            ("announceAfterMs", 0.into()),
        ],
    );
    assert!(rig.run(0, 500, anna_speaks).is_empty());
    assert!(rig.run(550, 3000, |_| (QUIET, QUIET)).is_empty());
    assert_eq!(rig.nexts(), [(0, Some(ANNA), Some(2000)), (550, None, None)]);
}

#[test]
fn the_operators_pick_is_left_alone_for_the_hold_time() {
    let mut rig = Rig::new("auto", WIDE, &[("announceAfterMs", 0.into())]);
    rig.run(0, 4000, anna_speaks);
    rig.pick(5000, MAREK);
    let cuts = rig.run(5000, 15_000, anna_speaks);
    assert_eq!(brief(&cuts), [(13_000, ANNA, "speaker")]);
    // With no wait the operator sees the countdown from the start.
    assert_eq!(rig.nexts().last(), Some(&(5000, Some(ANNA), Some(8000))));
}

#[test]
fn after_a_wait_the_countdown_starts_shortly_before_a_put_off_cut() {
    let mut rig = Rig::new("auto", WIDE, &[]);
    rig.run(0, 4000, anna_speaks);
    rig.pick(5000, MAREK);
    let cuts = rig.run(5000, 15_000, anna_speaks);
    assert_eq!(brief(&cuts), [(13_000, ANNA, "speaker")]);
    assert_eq!(rig.nexts().last(), Some(&(12_500, Some(ANNA), Some(500))));
}

#[test]
fn a_lead_shorter_than_the_wait_is_never_announced() {
    let mut rig = Rig::new("auto", WIDE, &[("speaker.holdMs", 0.into())]);
    assert!(rig.run(0, 450, anna_speaks).is_empty());
    assert!(rig.run(500, 3000, |_| (QUIET, QUIET)).is_empty());
    assert!(rig.nexts().is_empty());
    // The count starts again: the next lead waits its own half second.
    rig.run(3050, 3600, anna_speaks);
    assert_eq!(rig.nexts(), [(3550, Some(ANNA), Some(500))]);
}

#[test]
fn a_wait_as_long_as_the_announcement_time_cuts_without_one() {
    let mut rig = Rig::new("auto", WIDE, &[("announceAfterMs", 5000.into())]);
    let cuts = rig.run(0, 2000, anna_speaks);
    assert_eq!(brief(&cuts), [(1000, ANNA, "speaker")]);
    assert!(rig.nexts().is_empty());
}

#[test]
fn a_cancelled_scene_is_not_proposed_again_for_the_hold_time() {
    let mut rig = Rig::new(
        "auto",
        WIDE,
        &[("operatorHoldMs", 5000.into()), ("announceAfterMs", 0.into())],
    );
    rig.run(0, 200, anna_speaks);
    let cancel = Incoming::NextCancelled(NextCancelled { id: "n-1".to_owned() });
    rig.director.handle(cancel, 200);
    let cuts = rig.run(250, 8000, anna_speaks);
    assert_eq!(brief(&cuts), [(6200, ANNA, "speaker")]);
    assert_eq!(rig.nexts()[1], (5200, Some(ANNA), Some(1000)));
}

#[test]
fn a_cut_refused_as_cancelled_blocks_the_scene() {
    let mut rig = Rig::auto(WIDE);
    rig.feed(0, LOUD, QUIET);
    assert!(rig.director.tick(0).iter().any(|m| matches!(m, Outgoing::Cut { .. })));
    rig.answer(0, ANNA, Some("cancelled"));
    assert!(rig.run(50, 7900, anna_speaks).is_empty());
    assert_eq!(brief(&rig.run(7950, 8100, anna_speaks)), [(8000, ANNA, "speaker")]);
}

#[test]
fn a_refused_cut_waits_a_second() {
    let mut rig = Rig::auto(WIDE);
    rig.feed(0, LOUD, QUIET);
    rig.director.tick(0);
    rig.answer(0, ANNA, Some("refused"));
    assert_eq!(brief(&rig.run(50, 1500, anna_speaks)), [(1000, ANNA, "speaker")]);
}

#[test]
fn a_cut_without_an_answer_is_tried_again() {
    let mut rig = Rig::auto(WIDE);
    rig.feed(0, LOUD, QUIET);
    rig.director.tick(0);
    assert_eq!(brief(&rig.run(50, 4000, anna_speaks)), [(3000, ANNA, "speaker")]);
}

#[test]
fn no_cut_and_no_announcement_without_can_cut() {
    let mut rig = Rig::new("manual", WIDE, &[("announceAfterMs", 0.into())]);
    assert!(rig.run(0, 3000, anna_speaks).is_empty());
    assert!(rig.nexts().is_empty());
    assert!(rig.score(ANNA) > 0.9, "scores go on in manual mode");
    rig.mode = "auto";
    rig.state(3000, "operator");
    assert!(rig.run(3000, 3200, anna_speaks).is_empty());
    rig.paused = true;
    rig.state(3200, "operator");
    assert!(rig.run(3250, 6000, anna_speaks).is_empty());
    assert_eq!(rig.nexts(), [(3000, Some(ANNA), Some(1000)), (3200, None, None)]);
}

#[test]
fn an_unavailable_scene_is_left_at_once_but_not_while_paused() {
    let mut rig = Rig::new("auto", "break", &[]);
    let cuts = rig.run(0, 100, |_| (QUIET, QUIET));
    assert_eq!(brief(&cuts), [(0, WIDE, "silence_wide")]);
    // The operator puts it back: Bridge pauses in the same message.
    rig.paused = true;
    rig.pick(1000, "break");
    assert!(rig.run(1000, 20_000, anna_speaks).is_empty());
    rig.paused = false;
    rig.state(20_000, "operator");
    assert_eq!(
        brief(&rig.run(20_000, 20_100, anna_speaks)),
        [(20_000, ANNA, "speaker")]
    );
}

#[test]
fn both_speaking_prefers_the_wide_scene() {
    let mut rig = Rig::auto(ANNA);
    let cuts = rig.run(0, 100, |_| (-22.0, -25.0));
    assert_eq!(brief(&cuts), [(0, WIDE, "speaker")]);
}

#[test]
fn with_every_tool_off_the_director_stays_put() {
    let off: Vec<(&str, Value)> = ["speaker.enabled", "shot.enabled", "priority.enabled"]
        .map(|key| (key, false.into()))
        .into();
    let mut rig = Rig::new("auto", "break", &off);
    assert!(rig.run(0, 2000, anna_speaks).is_empty());
}

#[test]
fn an_edit_keeps_the_timing_and_another_project_resets_it() {
    let mut rig = Rig::auto(WIDE);
    rig.pick(1000, MAREK);
    rig.feed(1100, LOUD, QUIET);
    let mut out = Vec::new();
    rig.director.set_stage(stage_two_people(), &mut out);
    assert_eq!(rig.director.hold_until_ms, 9000);
    assert!(rig.director.board.speakers(1200).contains("anna"));
    let mut other = stage_two_people();
    other.project_id = Some("project-2".to_owned());
    rig.director.set_stage(other, &mut out);
    assert!(rig.director.board.speakers(1200).is_empty());
    assert_eq!((rig.director.hold_until_ms, rig.director.last_change_ms), (0, None));
}

#[test]
fn a_long_shot_is_broken_by_the_wide_shot() {
    let values = [
        ("maxShotMs", 10_000.into()),
        ("cutDelayMs", 500.into()),
        ("announceAfterMs", 0.into()),
    ];
    let mut rig = Rig::new("auto", ANNA, &values);
    let cuts = rig.run(0, 14_000, anna_speaks);
    assert_eq!(
        brief(&cuts),
        // Then back to the one who speaks after the shortest shot.
        [(10_000, WIDE, "long_shot"), (13_000, ANNA, "speaker")]
    );
    assert_eq!(rig.nexts()[0], (9500, Some(WIDE), Some(500)));
}

#[test]
fn a_long_wide_shot_in_silence_stays() {
    let mut rig = Rig::new("auto", WIDE, &[("maxShotMs", 5000.into())]);
    assert!(rig.run(0, 20_000, |_| (QUIET, QUIET)).is_empty());
}

#[test]
fn a_new_setting_takes_effect_and_announces_again() {
    let mut rig = Rig::new(
        "auto",
        WIDE,
        &[("cutDelayMs", 5000.into()), ("announceAfterMs", 0.into())],
    );
    rig.run(0, 1000, anna_speaks);
    let mut out = Vec::new();
    rig.director.set_config(set(&[("cutDelayMs", 200.into())]), &mut out);
    assert!(matches!(out.as_slice(), [Outgoing::Next { id: None, .. }]));
    assert_eq!(brief(&rig.run(1000, 2000, anna_speaks)), [(1200, ANNA, "speaker")]);
}

#[test]
fn status_goes_five_times_a_second_also_without_a_document() {
    let mut director = Director::new();
    assert!(director.tick(0).is_empty(), "nothing before hello");
    director.handle(Incoming::Hello(Hello { api: 1 }), 0);
    let count = (0..1000).step_by(50).map(|now| director.tick(now).len()).sum::<usize>();
    assert_eq!(count, 5);
}

/// Small grey pictures of the three cameras; `camera-1` is black while `dark`.
fn pictures(rig: &mut Rig, now: u64, dark: bool) {
    let checker = grey(|x, y| if (x / 8 + y / 8) % 2 == 0 { 40 } else { 200 });
    let black = grey(|_, _| 0);
    for camera in ["camera-1", "camera-2", "camera-3"] {
        let picture = if dark && camera == "camera-1" { &black } else { &checker };
        rig.director.on_picture(camera, picture, now);
    }
}

fn face(rig: &mut Rig, now: u64, faces: u32) {
    let reading = Reading {
        camera_id: "camera-1".to_owned(),
        faces,
        best_score: if faces > 0 { 0.9 } else { 0.0 },
    };
    rig.director.on_face(&reading, now);
}

/// Anna speaks for 24 s; `camera-1` is covered while `covered` and has no face while `faceless`.
fn run_pictures(rig: &mut Rig, covered: impl Fn(u64) -> bool, faceless: impl Fn(u64) -> bool) -> Vec<Cut> {
    let mut cuts = Vec::new();
    for now in (0..=24_000).step_by(50) {
        rig.feed(now, LOUD, QUIET);
        if now % 250 == 0 {
            pictures(rig, now, covered(now));
        }
        if now % 500 == 0 {
            face(rig, now, u32::from(!faceless(now)));
        }
        cuts.extend(rig.tick(now));
    }
    cuts
}

fn ten_to_twenty(now: u64) -> bool {
    (10_000..20_000).contains(&now)
}

#[test]
fn a_covered_lens_takes_program_away_and_gives_it_back() {
    let mut rig = Rig::auto(ANNA);
    let cuts = run_pictures(&mut rig, ten_to_twenty, |_| false);
    assert_eq!(
        brief(&cuts),
        [(11_000, WIDE, "camera_occluded"), (22_000, ANNA, "speaker")]
    );
    assert_eq!(cuts[0].reason.camera_id.as_deref(), Some("camera-1"));
    assert_eq!(cuts[1].reason.person_id.as_deref(), Some("anna"));
}

#[test]
fn one_dark_picture_and_a_light_penalty_do_not_switch() {
    let mut rig = Rig::auto(ANNA);
    assert!(run_pictures(&mut rig, |now| now == 4000, |_| false).is_empty());
    let values = [("cutDelayMs", 0.into()), ("occlusion.weight", 1.into())];
    let mut rig = Rig::new("auto", ANNA, &values);
    assert!(run_pictures(&mut rig, ten_to_twenty, |_| false).is_empty());
}

#[test]
fn manual_mode_scores_the_penalty_but_never_switches() {
    let mut rig = Rig::new("manual", ANNA, &[]);
    assert!(run_pictures(&mut rig, |now| now >= 5000, |_| false).is_empty());
    assert!(rig.score(ANNA).abs() < 1e-9);
}

#[test]
fn a_lost_face_takes_program_away_and_gives_it_back() {
    let mut rig = Rig::auto(ANNA);
    let cuts = run_pictures(&mut rig, |_| false, ten_to_twenty);
    assert_eq!(
        brief(&cuts),
        [(12_000, WIDE, "face_missing"), (20_500, ANNA, "speaker")]
    );
    assert_eq!(cuts[0].reason.camera_id.as_deref(), Some("camera-1"));
}

#[test]
fn a_covered_lens_wins_over_a_lost_face() {
    let values = [("cutDelayMs", 0.into()), ("face.weight", 2.into())];
    let mut rig = Rig::new("auto", ANNA, &values);
    let cuts = run_pictures(&mut rig, ten_to_twenty, |now| (8000..20_000).contains(&now));
    assert_eq!(brief(&cuts)[0], (11_000, WIDE, "camera_occluded"));
}

#[test]
fn the_frame_plan_follows_the_tools() {
    let rig = Rig::new("auto", WIDE, &[]);
    let plan = rig.director.frame_plan();
    let wants: Vec<(&str, bool, bool)> = plan
        .cameras
        .iter()
        .map(|c| (c.id.as_str(), c.occlusion, c.face))
        .collect();
    assert_eq!(
        wants,
        [
            ("camera-1", true, true),
            ("camera-2", true, true),
            ("camera-3", true, false)
        ]
    );
    assert!(plan.auto);
    let off = [("occlusion.enabled", false.into()), ("face.enabled", false.into())];
    assert!(Rig::new("auto", WIDE, &off).director.frame_plan().cameras.is_empty());
}
