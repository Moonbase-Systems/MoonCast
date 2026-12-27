//! The director: messages and pictures in, messages out. It decides which scene goes on Program
//! and when: a scene has to lead for `cutDelayMs` before the cut. It is announced (`next`) once it
//! has led for `announceAfterMs` of that time, so that a lead that does not last is never announced.

use std::collections::{HashMap, VecDeque};

use crate::config::Config;
use crate::decide;
use crate::protocol::{API, CutResult, Incoming, Levels, Outgoing, Reason, Score, State};
use crate::rules::score_scenes;
use crate::signal::{AUDIO_LEVEL, FACE_VISIBLE, OCCLUDED, SPEAKING, SignalBoard};
use crate::stage::{Scene, Stage};
use crate::tools::face::{Face, Reading};
use crate::tools::occlusion::{Grey, Occlusion};
use crate::tools::speaker::Speaker;

/// Time between two `status` messages.
pub const STATUS_MS: u64 = 200;
/// How long to wait after Bridge refused a cut.
pub const RETRY_MS: u64 = 1000;
/// A cut without a `cut.result` for this long counts as refused.
const ANSWER_MS: u64 = 2000;
/// Limits of one `status`.
const MAX_SCORES: usize = 64;
const MAX_SIGNALS: usize = 256;
/// Announcements remembered, for a cancel that crosses a newer one.
const REMEMBERED: usize = 8;

/// The announced cut.
#[derive(Debug, Clone)]
struct Plan {
    id: String,
    scene_id: String,
    at_ms: u64,
    /// It is there because the shot got too long, not because another scene leads.
    long_shot: bool,
}

/// The scene that leads, and since when: not announced until it has led long enough.
#[derive(Debug, Clone)]
struct Leader {
    scene_id: String,
    since_ms: u64,
}

/// A cut without its answer yet.
#[derive(Debug, Clone)]
struct Pending {
    scene_id: String,
    sent_ms: u64,
    /// Program went to some other scene meanwhile: the answer does not move it back.
    overtaken: bool,
}

/// A scene that should be on Program.
#[derive(Debug)]
struct Wish {
    scene_id: String,
    /// Not before this time.
    earliest_ms: u64,
    long_shot: bool,
}

/// How the automatic runs, from `state`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Mode {
    auto: bool,
    paused: bool,
    can_cut: bool,
}

/// A camera whose pictures the tools want.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedCamera {
    pub id: String,
    pub url: String,
    pub occlusion: bool,
    pub face: bool,
}

/// What the picture thread should fetch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FramePlan {
    /// Bridge serves pictures only in `auto`.
    pub auto: bool,
    pub cameras: Vec<WatchedCamera>,
    pub face_min_score: f64,
}

#[derive(Debug, Default)]
pub struct Director {
    ready: bool,
    config: Config,
    stage: Stage,
    board: SignalBoard,
    speaker: Speaker,
    occlusion: Occlusion,
    face: Face,

    mode: Mode,
    program: Option<String>,
    seen_program: bool,
    /// When Program last changed while the plugin watched. `None` for the first scene seen.
    last_change_ms: Option<u64>,
    /// Since when the current scene counts for the longest shot.
    shot_since_ms: u64,

    scores: Vec<Score>,
    plan: Option<Plan>,
    leader: Option<Leader>,
    pending: Option<Pending>,
    /// The operator's pick is left alone until then.
    hold_until_ms: u64,
    retry_at_ms: u64,
    /// Cancelled scenes and until when they are not proposed.
    blocked: HashMap<String, u64>,
    announced: VecDeque<(String, String)>,
    announcements: u64,
    status_ms: Option<u64>,
}

impl Director {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// One message from Bridge.
    pub fn handle(&mut self, message: Incoming, now_ms: u64) -> Vec<Outgoing> {
        let mut out = Vec::new();
        match message {
            Incoming::Hello(_) => {
                self.ready = true;
                out.push(Outgoing::Ready { api: API });
            }
            Incoming::Stage(stage) => self.set_stage(Stage::from_message(&stage), &mut out),
            Incoming::Settings(settings) => self.set_config(Config::from_values(&settings.values), &mut out),
            Incoming::State(state) => self.set_state(state, now_ms, &mut out),
            Incoming::Levels(levels) => self.on_levels(&levels, now_ms),
            Incoming::CutResult(result) => self.on_cut_result(&result, now_ms),
            Incoming::NextCancelled(cancelled) => self.on_cancelled(&cancelled.id, now_ms),
        }
        out
    }

    /// Another project forgets signals, the tools' state and the timing. An edit of the same
    /// project only replaces the stage and drops what is gone.
    pub(crate) fn set_stage(&mut self, stage: Stage, out: &mut Vec<Outgoing>) {
        let new_project = stage.project_id != self.stage.project_id;
        self.stage = stage;
        if new_project {
            self.withdraw(out);
            self.board.clear();
            self.speaker.reset();
            self.occlusion.reset();
            self.face.reset();
            self.seen_program = false;
            self.program = None;
            self.last_change_ms = None;
            self.scores.clear();
            self.pending = None;
            self.hold_until_ms = 0;
            self.retry_at_ms = 0;
            self.blocked.clear();
            self.announced.clear();
        } else {
            self.board.retain_people(&self.stage.people);
            self.speaker.retain_people(&self.stage.people);
            self.occlusion.stage_changed(&self.stage);
            self.face.stage_changed(&self.stage);
        }
    }

    pub(crate) fn set_config(&mut self, config: Config, out: &mut Vec<Outgoing>) {
        if config == self.config {
            return;
        }
        self.config = config;
        // The announced time may no longer be right; the next tick announces again.
        self.withdraw(out);
        if config.speaker.active_weight().is_none() {
            self.speaker.reset();
            self.board.remove_kind(SPEAKING);
            self.board.remove_kind(AUDIO_LEVEL);
        }
        if config.occlusion.active_weight().is_none() {
            self.occlusion.reset();
            self.board.remove_kind(OCCLUDED);
        }
        if config.face.active_weight().is_none() {
            self.face.reset();
            self.board.remove_kind(FACE_VISIBLE);
        }
    }

    fn set_state(&mut self, state: State, now_ms: u64, out: &mut Vec<Outgoing>) {
        let mode = Mode {
            auto: state.mode == "auto",
            paused: state.paused,
            can_cut: state.can_cut,
        };
        if (mode.auto, mode.paused) != (self.mode.auto, self.mode.paused) {
            // The operator changed how the automatic runs: it starts afresh.
            self.hold_until_ms = 0;
            self.blocked.clear();
        }
        self.mode = mode;
        if !self.seen_program {
            self.seen_program = true;
            self.program = state.program_scene_id;
            self.shot_since_ms = now_ms;
        } else if state.program_scene_id != self.program {
            self.program = state.program_scene_id;
            self.shot_since_ms = now_ms;
            self.last_change_ms = Some(now_ms);
            if let Some(pending) = &mut self.pending
                && self.program.as_deref() != Some(pending.scene_id.as_str())
            {
                pending.overtaken = true;
            }
            if state.cause == "operator" && mode.auto && !mode.paused {
                self.hold_until_ms = now_ms.saturating_add(self.config.operator_hold_ms);
            }
            self.withdraw(out);
        }
        if !mode.can_cut {
            self.withdraw(out);
        }
    }

    pub(crate) fn on_levels(&mut self, levels: &Levels, now_ms: u64) {
        let mut seen = Vec::new();
        self.speaker
            .on_levels(levels, &self.stage, &self.config, now_ms, &mut seen);
        for observation in seen {
            self.board.put(observation);
        }
    }

    /// One grey picture of a studio camera.
    pub fn on_picture(&mut self, camera_id: &str, grey: &Grey, now_ms: u64) {
        if let Some(observation) = self
            .occlusion
            .on_picture(camera_id, grey, &self.stage, &self.config, now_ms)
        {
            self.board.put(observation);
        }
    }

    /// What the face model saw in one picture.
    pub fn on_face(&mut self, reading: &Reading, now_ms: u64) {
        if let Some(observation) = self.face.on_reading(reading, &self.stage, &self.config, now_ms) {
            self.board.put(observation);
        }
    }

    fn on_cut_result(&mut self, result: &CutResult, now_ms: u64) {
        let Some(pending) = self.pending.take_if(|pending| pending.scene_id == result.scene_id) else {
            return;
        };
        if result.ok {
            if !pending.overtaken && self.program.as_deref() != Some(pending.scene_id.as_str()) {
                self.program = Some(pending.scene_id);
                self.seen_program = true;
                self.shot_since_ms = now_ms;
                self.last_change_ms = Some(now_ms);
            }
        } else {
            self.retry_at_ms = now_ms.saturating_add(RETRY_MS);
            if result.code.as_deref() == Some("cancelled") {
                self.block(pending.scene_id, now_ms);
            }
        }
    }

    fn on_cancelled(&mut self, id: &str, now_ms: u64) {
        if let Some((_, scene_id)) = self.announced.iter().find(|(announced, _)| announced == id) {
            let scene_id = scene_id.clone();
            self.block(scene_id, now_ms);
        }
        // Bridge already took it off the board, so there is nothing to withdraw.
        self.plan.take_if(|plan| plan.id == id);
    }

    fn block(&mut self, scene_id: String, now_ms: u64) {
        let until = now_ms.saturating_add(self.config.operator_hold_ms);
        self.blocked.insert(scene_id, until);
    }

    /// Takes the announcement back and starts the count of the leading scene again.
    fn withdraw(&mut self, out: &mut Vec<Outgoing>) {
        self.leader = None;
        if self.plan.take().is_some() {
            out.push(Outgoing::Next {
                id: None,
                scene_id: None,
                in_ms: None,
                reason: None,
            });
        }
    }

    /// Scores the scenes, moves the announcement and the cut on, and says the status when due.
    pub fn tick(&mut self, now_ms: u64) -> Vec<Outgoing> {
        let mut out = Vec::new();
        if !self.ready {
            return out;
        }
        self.board.prune(now_ms);
        self.scores = score_scenes(&self.stage, &self.config, &self.board, now_ms);
        self.steer(now_ms, &mut out);
        if self
            .status_ms
            .is_none_or(|last| now_ms.saturating_sub(last) >= STATUS_MS)
        {
            self.status_ms = Some(now_ms);
            let mut signals = self.board.wire(now_ms);
            signals.truncate(MAX_SIGNALS);
            out.push(Outgoing::Status {
                scores: self.scores.iter().take(MAX_SCORES).cloned().collect(),
                signals,
            });
        }
        out
    }

    fn steer(&mut self, now_ms: u64, out: &mut Vec<Outgoing>) {
        if let Some(pending) = &self.pending {
            if now_ms.saturating_sub(pending.sent_ms) < ANSWER_MS {
                return;
            }
            self.pending = None;
            self.retry_at_ms = now_ms.saturating_add(RETRY_MS);
        }
        // Every tool off: nothing to choose by.
        let nothing = self.scores.iter().all(|score| score.contributions.is_empty());
        if !self.mode.can_cut || nothing || now_ms < self.retry_at_ms {
            self.withdraw(out);
            return;
        }
        self.blocked.retain(|_, until| *until > now_ms);
        let current = self
            .program
            .as_deref()
            .and_then(|id| self.scores.iter().find(|score| score.scene_id == id));
        let Some(current) = current else {
            // Program shows a scene that is not available: leave it at once.
            if let Some(best) = decide::best(&self.scores, &self.stage) {
                let scene_id = best.scene_id.clone();
                let reason = self.reason(&scene_id, false, now_ms);
                self.cut(scene_id, None, reason, now_ms, out);
            }
            return;
        };
        let Some(wish) = self.wish(current, now_ms) else {
            self.withdraw(out);
            return;
        };
        let planned = self
            .plan
            .as_ref()
            .filter(|plan| plan.scene_id == wish.scene_id && plan.long_shot == wish.long_shot);
        if let Some(plan) = planned {
            if now_ms >= plan.at_ms.max(wish.earliest_ms) {
                let id = plan.id.clone();
                let reason = self.reason(&wish.scene_id, wish.long_shot, now_ms);
                self.cut(wish.scene_id, Some(id), reason, now_ms, out);
            }
            return;
        }
        let since_ms = self
            .leader
            .take()
            .filter(|leader| leader.scene_id == wish.scene_id)
            .map_or(now_ms, |leader| leader.since_ms);
        let delay = self.config.cut_delay_ms;
        let at_ms = since_ms.saturating_add(delay).max(wish.earliest_ms);
        // Announced for what is left of `delay` after the wait, so also not long before a cut that
        // the shortest shot or the operator's hold puts off. No wait: announced at once.
        let wait = self.config.announce_after_ms.min(delay);
        if wait > 0 && now_ms.saturating_add(delay - wait) < at_ms {
            self.withdraw(out);
            self.leader = Some(Leader {
                scene_id: wish.scene_id,
                since_ms,
            });
            return;
        }
        let reason = self.reason(&wish.scene_id, wish.long_shot, now_ms);
        if at_ms <= now_ms {
            self.cut(wish.scene_id, None, reason, now_ms, out);
            return;
        }
        self.announcements += 1;
        let id = format!("n-{}", self.announcements);
        if self.announced.len() == REMEMBERED {
            self.announced.pop_front();
        }
        self.announced.push_back((id.clone(), wish.scene_id.clone()));
        out.push(Outgoing::Next {
            id: Some(id.clone()),
            scene_id: Some(wish.scene_id.clone()),
            in_ms: Some(at_ms - now_ms),
            reason: Some(reason),
        });
        self.plan = Some(Plan {
            id,
            scene_id: wish.scene_id,
            at_ms,
            long_shot: wish.long_shot,
        });
    }

    fn cut(&mut self, scene_id: String, next: Option<String>, reason: Reason, now_ms: u64, out: &mut Vec<Outgoing>) {
        self.plan = None;
        self.leader = None;
        self.pending = Some(Pending {
            scene_id: scene_id.clone(),
            sent_ms: now_ms,
            overtaken: false,
        });
        out.push(Outgoing::Cut { scene_id, next, reason });
    }

    /// The scene that should follow `current`, if any.
    fn wish(&self, current: &Score, now_ms: u64) -> Option<Wish> {
        let open: Vec<&Score> = self
            .scores
            .iter()
            .filter(|score| !self.blocked.contains_key(&score.scene_id))
            .collect();
        let announced = self.plan.as_ref().map(|plan| plan.scene_id.as_str());
        let min_shot = self
            .last_change_ms
            .map_or(0, |last| last.saturating_add(self.config.min_shot_ms));
        if let Some(better) = decide::target(&open, current, announced, self.config.switch_margin, &self.stage) {
            return Some(Wish {
                scene_id: better.scene_id.clone(),
                earliest_ms: min_shot.max(self.hold_until_ms),
                long_shot: false,
            });
        }
        if self.config.max_shot_ms == 0 {
            return None;
        }
        let longest = self.config.max_shot_ms.max(self.config.min_shot_ms);
        let due = self.shot_since_ms.saturating_add(longest).max(self.hold_until_ms);
        // Announced ahead, so that the cut comes when the shot is as long as it may be.
        if now_ms.saturating_add(self.config.cut_delay_ms) < due {
            return None;
        }
        let shown = self.stage.scene(&current.scene_id)?;
        let speakers = self.board.speakers(now_ms);
        let focus = if speakers.is_empty() { &shown.people } else { &speakers };
        let relief = open.into_iter().filter(|score| {
            score.scene_id != current.scene_id
                && score.score > 0.0
                && score.contributions.iter().all(|part| part.value >= 0.0)
                && self.stage.scene(&score.scene_id).is_some_and(|scene| {
                    scene
                        .cameras
                        .iter()
                        .any(|camera| camera.shot == crate::stage::Shot::Wide)
                        || (!focus.is_empty() && scene.people.is_superset(focus))
                })
        });
        decide::best(relief, &self.stage).map(|score| Wish {
            scene_id: score.scene_id.clone(),
            earliest_ms: due.max(min_shot),
            long_shot: true,
        })
    }

    /// Why Program goes from the current scene to `scene_id`.
    fn reason(&self, scene_id: &str, long_shot: bool, now_ms: u64) -> Reason {
        let plain = |code: &str| Reason {
            code: code.to_owned(),
            person_id: None,
            camera_id: None,
        };
        if long_shot {
            return plain("long_shot");
        }
        let to = self.stage.scene(scene_id);
        let from = self.program.as_deref().and_then(|id| self.stage.scene(id));
        // Leaving a scene with a covered camera for one without says so. A covered camera also
        // "sees no face", so the covered lens comes first.
        let left = |bad: &dyn Fn(&Scene) -> Option<String>| match (from.and_then(bad), to.and_then(bad)) {
            (Some(camera_id), None) => Some(camera_id),
            _ => None,
        };
        let covered = self.board.occluded_cameras(now_ms);
        if let Some(camera_id) = left(&|scene| {
            let camera = scene.cameras.iter().find(|camera| covered.contains(&camera.id));
            camera.map(|camera| camera.id.clone())
        }) {
            return Reason {
                camera_id: Some(camera_id),
                ..plain("camera_occluded")
            };
        }
        let faceless = self.board.faceless_cameras(now_ms);
        if let Some(camera_id) = left(&|scene| {
            let mut cameras = scene.cameras.iter();
            let camera = cameras.find(|camera| camera.wants_face() && faceless.contains(&camera.id));
            camera.map(|camera| camera.id.clone())
        }) {
            return Reason {
                camera_id: Some(camera_id),
                ..plain("face_missing")
            };
        }
        if self.config.speaker.active_weight().is_none() {
            return plain("score");
        }
        let speakers = self.board.speakers(now_ms);
        if speakers.is_empty() {
            return plain("silence_wide");
        }
        let Some(scene) = to else {
            return plain("score");
        };
        let shown: Vec<&String> = speakers
            .iter()
            .filter(|person| scene.people.contains(*person))
            .collect();
        match shown.as_slice() {
            [] => plain("score"),
            [person] => Reason {
                person_id: Some((*person).clone()),
                camera_id: scene
                    .cameras
                    .iter()
                    .find(|camera| camera.people.contains(*person))
                    .map(|camera| camera.id.clone()),
                ..plain("speaker")
            },
            _ => plain("speaker"),
        }
    }

    /// What the picture thread should fetch now.
    pub fn frame_plan(&self) -> FramePlan {
        let occlusion = self.config.occlusion.active_weight().is_some();
        let face = self.config.face.active_weight().is_some();
        let cameras = self
            .stage
            .watched_cameras()
            .into_iter()
            .filter_map(|camera| {
                let wants_face = face && camera.wants_face();
                (occlusion || wants_face).then(|| WatchedCamera {
                    id: camera.id.clone(),
                    url: camera.frame_url.clone().unwrap_or_default(),
                    occlusion,
                    face: wants_face,
                })
            })
            .collect();
        FramePlan {
            auto: self.mode.auto,
            cameras,
            face_min_score: self.config.face_min_score,
        }
    }
}

#[cfg(test)]
#[path = "director_tests.rs"]
mod tests;
